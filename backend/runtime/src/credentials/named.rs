//! Protected named-secret custody and exact, current-authority consumer gates.
//! Does not replace provider account refresh/token custody or execute consumers.
use crate::{
    credentials::CredentialCustody,
    identity::Principal,
    storage::db::{queries::credentials::named as queries, Database},
};
use kanto_contracts::secrets::*;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Invalid,
    Forbidden,
    Conflict,
    Unavailable,
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Invalid => "Secret definition or reference is invalid.",
            Self::Forbidden => "This secret or consumer is not authorized.",
            Self::Conflict => "The secret changed. Check your edits before saving.",
            Self::Unavailable => {
                "Couldn't confirm the secret was saved. Reload before trying again."
            }
        })
    }
}
impl std::error::Error for Failure {}
pub(crate) fn query_failure(error: anyhow::Error) -> Failure {
    match error.downcast_ref::<queries::Denied>() {
        Some(queries::Denied::Authority) => Failure::Forbidden,
        Some(queries::Denied::Conflict) => Failure::Conflict,
        None => Failure::Unavailable,
    }
}
/// A bot or project lists at most this many saved secret names.
pub const MAX_LISTED_SECRETS: usize = 32;
/// Shorter values are not redacted from output: masking them would hide ordinary words.
pub const MIN_REDACTED_VALUE_BYTES: usize = 8;
/// The consumer recorded in the audit trail for a shell command's secret.
pub const SHELL_CONSUMER_ID: &str = "command_run";

#[derive(Clone)]
pub struct NamedSecrets {
    database: Database,
    custody: CredentialCustody,
}
impl NamedSecrets {
    pub fn new(database: Database, custody: CredentialCustody) -> Self {
        Self { database, custody }
    }

    /// Every secret of the principal in any project, for the attention feed.
    pub async fn list_every(
        &self,
        principal: &Principal,
        now: i64,
    ) -> Result<Vec<SecretView>, Failure> {
        let _guard = self.custody.operations().lock().await;
        let mut tx = self.database.transaction().await.map_err(query_failure)?;
        queries::authorize(&mut tx, principal.user_id(), None, true)
            .await
            .map_err(query_failure)?;
        let records = queries::list_all(&mut tx, principal.user_id(), now)
            .await
            .map_err(query_failure)?;
        tx.commit().await.map_err(query_failure)?;
        self.with_custody_state(records).await
    }
    pub async fn list(
        &self,
        principal: &Principal,
        project: Option<&str>,
        after: Option<&str>,
        now: i64,
    ) -> Result<SecretList, Failure> {
        let _guard = self.custody.operations().lock().await;
        let mut tx = self.database.transaction().await.map_err(query_failure)?;
        queries::authorize(&mut tx, principal.user_id(), project, true)
            .await
            .map_err(query_failure)?;
        let (records, next_after) = queries::list(
            &mut tx,
            principal.user_id(),
            project,
            after.unwrap_or(""),
            now,
        )
        .await
        .map_err(query_failure)?;
        tx.commit().await.map_err(query_failure)?;
        let items = self.with_custody_state(records).await?;
        Ok(SecretList { items, next_after })
    }
    /// A configured secret whose value is gone from custody reads as unavailable.
    async fn with_custody_state(
        &self,
        records: Vec<queries::Record>,
    ) -> Result<Vec<SecretView>, Failure> {
        let custody = self.custody.clone();
        let keys: BTreeSet<_> = tokio::task::spawn_blocking(move || custody.credential_keys(""))
            .await
            .map_err(|_| Failure::Unavailable)?
            .map_err(|_| Failure::Unavailable)?
            .into_iter()
            .collect();
        let mut items = Vec::with_capacity(records.len());
        for mut record in records {
            if record.view.state == SecretState::Configured {
                let present =
                    keys.contains(record.value_key.as_deref().ok_or(Failure::Unavailable)?);
                if !present {
                    record.view.state = SecretState::Unavailable;
                }
            }
            items.push(record.view);
        }
        Ok(items)
    }
    pub async fn save(
        &self,
        principal: &Principal,
        request: SaveSecretRequest,
        now: i64,
    ) -> Result<SecretView, Failure> {
        validate_id(&request.id)?;
        validate_definition(&request.definition, now)?;
        if request
            .expected_revision
            .is_some_and(|v| v <= 0 || v == i64::MAX)
        {
            return Err(Failure::Invalid);
        }
        let plaintext = request
            .replacement
            .as_ref()
            .map(SecretInput::expose_for_write)
            .filter(|s| !s.is_empty());
        if plaintext.is_some_and(|s| s.len() > 64 * 1024 || s.contains('\0')) {
            return Err(Failure::Invalid);
        }
        let _guard = self.custody.operations().lock().await;
        let mut tx = self
            .database
            .write_transaction()
            .await
            .map_err(query_failure)?;
        queries::authorize(
            &mut tx,
            principal.user_id(),
            request.definition.project_id.as_deref(),
            true,
        )
        .await
        .map_err(query_failure)?;
        let existing = queries::record(&mut tx, principal.user_id(), &request.id, now)
            .await
            .map_err(query_failure)?;
        match (&existing, request.expected_revision) {
            (None, None) => {}
            (Some(record), Some(rev))
                if record.view.reference.revision == rev && !record.deleted =>
            {
                queries::authorize(
                    &mut tx,
                    principal.user_id(),
                    record.view.definition.project_id.as_deref(),
                    true,
                )
                .await
                .map_err(query_failure)?;
            }
            _ => return Err(Failure::Conflict),
        }
        let previous_key =
            existing
                .as_ref()
                .and_then(|r| if r.revoked { None } else { r.value_key.clone() });
        let key = if plaintext.is_some() {
            format!("named.{}", uuid::Uuid::new_v4().simple())
        } else {
            previous_key.ok_or(Failure::Invalid)?
        };
        if plaintext.is_some() {
            queries::stage_value(&mut tx, principal.user_id(), &request.id, &key, now)
                .await
                .map_err(query_failure)?;
            // Durable intent FIRST, immutable key SECOND, metadata CAS THIRD.
            tx.commit().await.map_err(query_failure)?;
            self.custody
                .set_credential(&key, plaintext.unwrap())
                .map_err(|_| Failure::Unavailable)?;
            tx = self
                .database
                .write_transaction()
                .await
                .map_err(query_failure)?;
            queries::authorize(
                &mut tx,
                principal.user_id(),
                request.definition.project_id.as_deref(),
                true,
            )
            .await
            .map_err(query_failure)?;
            if let Some(record) = &existing {
                queries::authorize(
                    &mut tx,
                    principal.user_id(),
                    record.view.definition.project_id.as_deref(),
                    true,
                )
                .await
                .map_err(query_failure)?;
            }
        }
        let action = if existing.is_none() {
            SecretAuditAction::Created
        } else if plaintext.is_some() {
            SecretAuditAction::Replaced
        } else {
            SecretAuditAction::MetadataChanged
        };
        let mut view = queries::save(
            &mut tx,
            principal.user_id(),
            &request.id,
            request.expected_revision,
            &request.definition,
            &key,
            action,
            now,
        )
        .await
        .map_err(query_failure)?;
        tx.commit().await.map_err(query_failure)?;
        if view.definition.expires_at.is_some_and(|t| t <= now) {
            view.state = SecretState::Expired;
        }
        // Collection is maintenance, not grounds to deny an already committed ACK.
        // A crash/lost ACK is reconciled by the exact saved ID/revision, not replay.
        let _ = self.collect_unused_locked().await;
        Ok(view)
    }
    pub async fn revoke(
        &self,
        principal: &Principal,
        reference: &SecretRef,
        now: i64,
    ) -> Result<SecretView, Failure> {
        self.retire(principal, reference, false, now).await
    }
    pub async fn delete(
        &self,
        principal: &Principal,
        reference: &SecretRef,
        now: i64,
    ) -> Result<SecretView, Failure> {
        self.retire(principal, reference, true, now).await
    }
    async fn retire(
        &self,
        principal: &Principal,
        reference: &SecretRef,
        delete: bool,
        now: i64,
    ) -> Result<SecretView, Failure> {
        validate_reference(reference)?;
        let _guard = self.custody.operations().lock().await;
        let mut tx = self
            .database
            .write_transaction()
            .await
            .map_err(query_failure)?;
        queries::authorize(&mut tx, principal.user_id(), None, true)
            .await
            .map_err(query_failure)?;
        let record = queries::record(&mut tx, principal.user_id(), &reference.id, now)
            .await
            .map_err(query_failure)?
            .ok_or(Failure::Forbidden)?;
        queries::authorize(
            &mut tx,
            principal.user_id(),
            record.view.definition.project_id.as_deref(),
            true,
        )
        .await
        .map_err(query_failure)?;
        let view = queries::retire(&mut tx, principal.user_id(), reference, delete, now)
            .await
            .map_err(query_failure)?;
        tx.commit().await.map_err(query_failure)?;
        let _ = self.collect_unused_locked().await;
        Ok(view)
    }
    pub async fn audit(
        &self,
        principal: &Principal,
        id: &str,
        before: Option<i64>,
    ) -> Result<SecretAuditPage, Failure> {
        validate_id(id)?;
        let mut tx = self.database.transaction().await.map_err(query_failure)?;
        queries::authorize(&mut tx, principal.user_id(), None, true)
            .await
            .map_err(query_failure)?;
        // Tombstones remain owner-only and retain their safe audit.
        let record = queries::record(&mut tx, principal.user_id(), id, 0)
            .await
            .map_err(query_failure)?
            .ok_or(Failure::Forbidden)?;
        queries::authorize(
            &mut tx,
            principal.user_id(),
            record.view.definition.project_id.as_deref(),
            true,
        )
        .await
        .map_err(query_failure)?;
        queries::audit_page(&mut tx, principal.user_id(), id, before.unwrap_or(i64::MAX))
            .await
            .map_err(query_failure)
    }
    /// Backend-only consumer boundary. The execution owner establishes the
    /// current principal/project/consumer from admitted work, not wire grants,
    /// and checks cancellation/effect permissions immediately before calling.
    pub async fn resolve_for_consumer(
        &self,
        principal: &str,
        project: Option<&str>,
        reference: &SecretRef,
        consumer: &SecretConsumer,
        now: i64,
    ) -> Result<ResolvedSecret, Failure> {
        validate_reference(reference)?;
        validate_consumer(consumer)?;
        if now < 0 {
            return Err(Failure::Invalid);
        }
        let _guard = self.custody.operations().lock().await;
        let mut tx = self
            .database
            .write_transaction()
            .await
            .map_err(query_failure)?;
        queries::authorize(&mut tx, principal, project, false)
            .await
            .map_err(query_failure)?;
        let value = self
            .resolve_in_transaction(&mut tx, principal, project, reference, consumer, now)
            .await?;
        tx.commit().await.map_err(query_failure)?;
        Ok(value)
    }
    /// MCP's metadata-only final dispatch check. Does not acquire credential
    /// custody: the caller may already hold its rotation lock.
    pub async fn authorize_environment(
        &self,
        principal: &str,
        project: Option<&str>,
        kind: SecretConsumerKind,
        id: &str,
        bindings: &[(String, SecretRef)],
        now: i64,
    ) -> Result<(), Failure> {
        if bindings.len() > 32
            || !matches!(
                kind,
                SecretConsumerKind::ToolEnvironment
                    | SecretConsumerKind::HookEnvironment
                    | SecretConsumerKind::McpEnvironment
            )
        {
            return Err(Failure::Invalid);
        }
        let mut seen = BTreeSet::new();
        let mut tx = self.database.transaction().await.map_err(query_failure)?;
        queries::authorize(&mut tx, principal, project, false)
            .await
            .map_err(query_failure)?;
        for (slot, reference) in bindings {
            let consumer = SecretConsumer {
                kind,
                id: id.into(),
                slot: slot.clone(),
            };
            validate_consumer(&consumer)?;
            validate_reference(reference)?;
            if !seen.insert(slot) || now < 0 {
                return Err(Failure::Invalid);
            }
            self.current_record(&mut tx, principal, project, reference, &consumer, now)
                .await?;
        }
        Ok(())
    }
    async fn current_record(
        &self,
        tx: &mut crate::storage::db::Transaction<'_>,
        principal: &str,
        project: Option<&str>,
        reference: &SecretRef,
        consumer: &SecretConsumer,
        now: i64,
    ) -> Result<queries::Record, Failure> {
        // Callers may have queued behind credential or database work. Entry time
        // cannot authorize disclosure after a secret's expiration.
        let now = now.max(
            i64::try_from(crate::storage::unix_timestamp().map_err(|_| Failure::Unavailable)?)
                .map_err(|_| Failure::Unavailable)?,
        );
        let record = queries::record(tx, principal, &reference.id, now)
            .await
            .map_err(query_failure)?
            .ok_or(Failure::Forbidden)?;
        if record.view.reference != *reference {
            return Err(Failure::Conflict);
        }
        if record.revoked
            || record.deleted
            || record.view.state != SecretState::Configured
            || record
                .view
                .definition
                .project_id
                .as_deref()
                .is_some_and(|p| Some(p) != project)
            || !record.view.definition.consumers.contains(consumer)
        {
            return Err(Failure::Forbidden);
        }
        queries::authorize(
            tx,
            principal,
            record.view.definition.project_id.as_deref(),
            false,
        )
        .await
        .map_err(query_failure)?;
        Ok(record)
    }
    async fn resolve_in_transaction(
        &self,
        tx: &mut crate::storage::db::Transaction<'_>,
        principal: &str,
        project: Option<&str>,
        reference: &SecretRef,
        consumer: &SecretConsumer,
        now: i64,
    ) -> Result<ResolvedSecret, Failure> {
        let record = self
            .current_record(tx, principal, project, reference, consumer, now)
            .await?;
        let value = self
            .custody
            .credential(record.value_key.as_deref().ok_or(Failure::Unavailable)?)
            .map_err(|_| Failure::Unavailable)?
            .ok_or(Failure::Unavailable)?;
        // This is a resolution audit, never a claim that a tool/send succeeded.
        queries::audit(
            tx,
            principal,
            reference,
            SecretAuditAction::Resolved,
            Some(consumer),
            now,
        )
        .await
        .map_err(query_failure)?;
        Ok(ResolvedSecret(value))
    }
    pub async fn resolve_environment(
        &self,
        principal: &str,
        project: Option<&str>,
        kind: SecretConsumerKind,
        id: &str,
        bindings: &[(String, SecretRef)],
        now: i64,
    ) -> Result<SecretEnvironment, Failure> {
        if !matches!(
            kind,
            SecretConsumerKind::ToolEnvironment
                | SecretConsumerKind::HookEnvironment
                | SecretConsumerKind::McpEnvironment
        ) || bindings.len() > 32
        {
            return Err(Failure::Invalid);
        }
        let mut names = BTreeSet::new();
        for (name, reference) in bindings {
            if !valid_environment_slot(name) || !names.insert(name) {
                return Err(Failure::Invalid);
            }
            validate_reference(reference)?;
            validate_consumer(&SecretConsumer {
                kind,
                id: id.into(),
                slot: name.clone(),
            })?;
        }
        let _guard = self.custody.operations().lock().await;
        let mut tx = self
            .database
            .write_transaction()
            .await
            .map_err(query_failure)?;
        queries::authorize(&mut tx, principal, project, false)
            .await
            .map_err(query_failure)?;
        let mut values = Vec::new();
        for (name, reference) in bindings {
            let consumer = SecretConsumer {
                kind,
                id: id.into(),
                slot: name.clone(),
            };
            values.push((
                name.clone(),
                self.resolve_in_transaction(&mut tx, principal, project, reference, &consumer, now)
                    .await?,
            ));
        }
        tx.commit().await.map_err(query_failure)?;
        Ok(SecretEnvironment(values))
    }
    /// Secret records a run may see: global ones plus those scoped to its project directory.
    async fn visible_records(
        tx: &mut crate::storage::db::Transaction<'_>,
        principal: &str,
        project: Option<&str>,
        now: i64,
    ) -> anyhow::Result<Vec<queries::Record>> {
        let scopes: Vec<Option<&str>> = match project {
            Some(_) => vec![None, project],
            None => vec![None],
        };
        let mut records = Vec::new();
        for scope in scopes {
            let mut after = String::new();
            loop {
                let (page, next) = queries::list(tx, principal, scope, &after, now).await?;
                records.extend(page);
                match next {
                    Some(next) => after = next,
                    None => break,
                }
            }
        }
        Ok(records)
    }
    /// Resolves saved secrets for one shell command. `allowed` None means an
    /// unrestricted run, which may use any saved secret. Each use is audited.
    pub async fn command_environment(
        &self,
        principal: &str,
        project: Option<&str>,
        names: &[String],
        allowed: Option<&[String]>,
    ) -> anyhow::Result<SecretEnvironment> {
        let _guard = self.custody.operations().lock().await;
        let mut tx = self.database.write_transaction().await?;
        // Read after both waits, so a secret that expired while this call was queued is refused.
        let now = crate::storage::unix_timestamp()? as i64;
        queries::authorize(&mut tx, principal, project, false).await?;
        let records = Self::visible_records(&mut tx, principal, project, now).await?;
        let mut values = Vec::with_capacity(names.len());
        for name in names {
            if let Some(allowed) = allowed {
                anyhow::ensure!(
                    allowed.contains(name),
                    "This chat can't use the secret {}. Add it in the project or bot settings.",
                    name
                );
            }
            let matching: Vec<&queries::Record> = records
                .iter()
                .filter(|record| record.view.definition.name == *name)
                .collect();
            anyhow::ensure!(
                !matching.is_empty(),
                "There's no saved secret named {}. Add it in Secrets.",
                name
            );
            anyhow::ensure!(
                matching.len() == 1,
                "More than one saved secret is named {}. Rename one in Secrets.",
                name
            );
            let record = matching[0];
            anyhow::ensure!(
                record.view.state == SecretState::Configured,
                "The saved secret {} can't be used right now. Check it in Secrets.",
                name
            );
            let unreadable = || {
                anyhow::anyhow!(
                    "The saved secret {} can't be read. Save it again in Secrets.",
                    name
                )
            };
            let key = record.value_key.as_deref().ok_or_else(unreadable)?;
            let value = self.custody.credential(key)?.ok_or_else(unreadable)?;
            let consumer = SecretConsumer {
                kind: SecretConsumerKind::ToolEnvironment,
                id: SHELL_CONSUMER_ID.into(),
                slot: name.clone(),
            };
            queries::audit(
                &mut tx,
                principal,
                &record.view.reference,
                SecretAuditAction::Resolved,
                Some(&consumer),
                now,
            )
            .await?;
            values.push((name.clone(), ResolvedSecret(value)));
        }
        tx.commit().await?;
        Ok(SecretEnvironment(values))
    }
    /// Every saved value a run could have been given, for redaction only. It writes
    /// no audit row: reading a value in order to hide it is not a use of it.
    pub async fn redaction_environment(
        &self,
        principal: &str,
        project: Option<&str>,
        allowed: Option<&[String]>,
        now: i64,
    ) -> anyhow::Result<SecretEnvironment> {
        let _guard = self.custody.operations().lock().await;
        let mut tx = self.database.transaction().await?;
        let records = Self::visible_records(&mut tx, principal, project, now).await?;
        tx.commit().await?;
        let mut values = Vec::new();
        for record in records {
            if allowed.is_some_and(|allowed| !allowed.contains(&record.view.definition.name)) {
                continue;
            }
            let Some(key) = record.value_key.as_deref() else {
                continue;
            };
            // A referenced secret without its value leaves the redaction set incomplete,
            // so callers withhold the output instead of showing it unmasked.
            let value = self.custody.credential(key)?.ok_or_else(|| {
                anyhow::anyhow!("A saved secret's value is missing, so its results are withheld.")
            })?;
            values.push((record.view.definition.name.clone(), ResolvedSecret(value)));
        }
        Ok(SecretEnvironment(values))
    }
    /// Names a run can use right now, for `secret_list`. Names only, never values.
    pub async fn usable_names(
        &self,
        principal: &str,
        project: Option<&str>,
        allowed: Option<&[String]>,
        now: i64,
    ) -> anyhow::Result<Vec<String>> {
        let mut tx = self.database.transaction().await?;
        let records = Self::visible_records(&mut tx, principal, project, now).await?;
        tx.commit().await?;
        let mut names: Vec<String> = records
            .into_iter()
            .filter(|record| record.view.state == SecretState::Configured)
            .map(|record| record.view.definition.name)
            .filter(|name| {
                valid_environment_slot(name) && allowed.is_none_or(|allowed| allowed.contains(name))
            })
            .collect();
        names.sort();
        names.dedup();
        Ok(names)
    }
    /// Daemon startup/maintenance only. The shared custody mutex serializes this
    /// with all writes and resolutions. No credential value is ever replayed.
    pub async fn reconcile(&self) -> Result<usize, Failure> {
        let _guard = self.custody.operations().lock().await;
        let mut removed = 0;
        loop {
            let batch = self.collect_unused_locked().await?;
            removed += batch;
            if batch == 0 {
                return Ok(removed);
            }
        }
    }
    async fn collect_unused_locked(&self) -> Result<usize, Failure> {
        let keys = queries::unused_value_keys(&self.database)
            .await
            .map_err(query_failure)?;
        for key in &keys {
            self.custody
                .delete_credential(key)
                .map_err(|_| Failure::Unavailable)?;
            queries::forget_unused_value(&self.database, key)
                .await
                .map_err(query_failure)?;
        }
        Ok(keys.len())
    }
}

pub struct ResolvedSecret(String);
impl ResolvedSecret {
    pub fn expose(&self) -> &str {
        &self.0
    }
    /// Defensive exact-value redaction. It does not prove confinement or prevent
    /// a hostile consumer from encoding/exfiltrating a credential.
    pub fn redact_output(&self, output: &str) -> String {
        redact_values([("", self.expose())], output, |_| "[REDACTED]".to_owned())
    }
}
impl std::fmt::Debug for ResolvedSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ResolvedSecret([REDACTED])")
    }
}
/// Backend-only, per-consumer allowlist. Never serialize, log or pass to models.
pub struct SecretEnvironment(Vec<(String, ResolvedSecret)>);
impl SecretEnvironment {
    /// Safe slot names only, for the execution owner's additional restrictions.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(name, _)| name.as_str())
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// The execution owner must NEVER Debug/log the populated Command or its
    /// environment. Existing process supervision/cancellation remains authoritative.
    pub fn apply_to(&self, command: &mut tokio::process::Command) {
        for (name, value) in &self.0 {
            command.env(name, value.expose());
        }
    }
    pub fn values(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(name, value)| (name.as_str(), value.expose()))
    }
    pub fn redact_output(&self, output: &str) -> String {
        redact_values(self.values(), output, |_| "[REDACTED]".to_owned())
    }
    /// Mask decoded keys too: schemas can contain credentials as property names.
    pub fn redact_json(&self, value: &mut serde_json::Value) {
        redact_json_strings(value, &|text: &str| self.redact_output(text));
    }
    /// Replaces each value of at least MIN_REDACTED_VALUE_BYTES with `[secret NAME]`.
    pub fn redact_named_output(&self, output: &str) -> String {
        redact_values(
            self.values()
                .filter(|(_, value)| value.len() >= MIN_REDACTED_VALUE_BYTES),
            output,
            |name| format!("[secret {name}]"),
        )
    }
    pub fn redact_named_json(&self, value: &mut serde_json::Value) {
        redact_json_strings(value, &|text: &str| self.redact_named_output(text));
    }
    /// No values at all: nothing a run could have been given needs redaction.
    pub(crate) fn none() -> Self {
        Self(Vec::new())
    }
    #[cfg(test)]
    pub(crate) fn for_tests(values: &[(&str, &str)]) -> Self {
        Self(
            values
                .iter()
                .map(|(name, value)| ((*name).to_owned(), ResolvedSecret((*value).to_owned())))
                .collect(),
        )
    }
}

fn redact_json_strings(value: &mut serde_json::Value, redact: &dyn Fn(&str) -> String) {
    match value {
        serde_json::Value::String(text) => *text = redact(text),
        serde_json::Value::Array(items) => {
            for item in items {
                redact_json_strings(item, redact);
            }
        }
        serde_json::Value::Object(map) => {
            *map = std::mem::take(map)
                .into_iter()
                .map(|(key, mut value)| {
                    redact_json_strings(&mut value, redact);
                    (redact(&key), value)
                })
                .collect();
        }
        _ => {}
    }
}

/// Match against the original output so overlapping credentials cannot expose each other.
/// Each match becomes `mark(label)`; overlapping matches merge into one replacement.
fn redact_values<'a>(
    values: impl IntoIterator<Item = (&'a str, &'a str)>,
    output: &str,
    mark: impl Fn(&str) -> String,
) -> String {
    let mut ranges: Vec<(usize, usize, String)> = Vec::new();
    for (label, value) in values {
        let encoded = serde_json::to_string(value).expect("string serialization");
        for needle in [value, &encoded[1..encoded.len() - 1]] {
            if needle.is_empty() {
                continue;
            }
            let mut offset = 0;
            while let Some(found) = output[offset..].find(needle) {
                let start = offset + found;
                ranges.push((start, start + needle.len(), label.to_owned()));
                offset = start + output[start..].chars().next().unwrap().len_utf8();
            }
        }
    }
    ranges.sort_unstable();
    let mut redacted = String::new();
    let mut end = 0;
    for (start, next_end, label) in ranges {
        if start >= end {
            redacted.push_str(&output[end..start]);
            redacted.push_str(&mark(&label));
        }
        end = end.max(next_end);
    }
    redacted.push_str(&output[end..]);
    redacted
}
impl std::fmt::Debug for SecretEnvironment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretEnvironment([REDACTED])")
    }
}
/// Trims and checks a bot or project list of saved secret names, dropping repeats.
/// Each name is also the environment variable a command receives.
pub fn normalize_secret_names(names: &[String]) -> anyhow::Result<Vec<String>> {
    anyhow::ensure!(
        names.len() <= MAX_LISTED_SECRETS,
        "Choose at most {} saved secrets.",
        MAX_LISTED_SECRETS
    );
    let mut normalized: Vec<String> = Vec::with_capacity(names.len());
    for name in names {
        let name = name.trim();
        anyhow::ensure!(
            valid_environment_slot(name),
            "\"{}\" isn't a valid secret name. Use capital letters, numbers and underscores, like GITHUB_TOKEN.",
            name
        );
        if !normalized.iter().any(|known| known == name) {
            normalized.push(name.to_owned());
        }
    }
    Ok(normalized)
}
pub fn validate_reference(reference: &SecretRef) -> Result<(), Failure> {
    validate_id(&reference.id)?;
    if reference.revision <= 0 || reference.revision == i64::MAX {
        Err(Failure::Invalid)
    } else {
        Ok(())
    }
}
fn validate_id(id: &str) -> Result<(), Failure> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        Err(Failure::Invalid)
    } else {
        Ok(())
    }
}
fn validate_definition(definition: &SecretDefinition, now: i64) -> Result<(), Failure> {
    if now < 0
        || definition.name.trim().is_empty()
        || definition.name.len() > 256
        || definition.name.chars().any(char::is_control)
        || definition.consumers.is_empty()
        || definition.consumers.len() > 32
        || definition.expires_at.is_some_and(|t| t <= now)
    {
        return Err(Failure::Invalid);
    }
    if let Some(id) = &definition.project_id {
        validate_id(id)?;
    }
    let mut seen = BTreeSet::new();
    for consumer in &definition.consumers {
        validate_consumer(consumer)?;
        if !seen.insert(consumer) {
            return Err(Failure::Invalid);
        }
    }
    Ok(())
}
fn validate_consumer(consumer: &SecretConsumer) -> Result<(), Failure> {
    if consumer.kind == SecretConsumerKind::McpEnvironment {
        if !crate::policy::settings::safe_id(&consumer.id) {
            return Err(Failure::Invalid);
        }
    } else {
        validate_id(&consumer.id)?;
    }
    if matches!(
        consumer.kind,
        SecretConsumerKind::ToolEnvironment
            | SecretConsumerKind::HookEnvironment
            | SecretConsumerKind::McpEnvironment
    ) {
        if !valid_environment_slot(&consumer.slot) {
            return Err(Failure::Invalid);
        }
    } else if consumer.slot.is_empty()
        || consumer.slot.len() > 64
        || !consumer
            .slot
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || (consumer.kind == SecretConsumerKind::ProxyPassword && consumer.slot != "password")
    {
        return Err(Failure::Invalid);
    }
    Ok(())
}
pub fn valid_environment_slot(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .enumerate()
            .all(|(i, b)| b == b'_' || b.is_ascii_uppercase() || (i > 0 && b.is_ascii_digit()))
        && ![
            "LD_", "DYLD_", "GIT_", "DBUS_", "XDG_", "SYSTEMD_", "CARGO_", "RUSTUP_",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        && !matches!(
            name,
            "PATH"
                | "HOME"
                | "SHELL"
                | "ENV"
                | "BASH_ENV"
                | "IFS"
                | "CDPATH"
                | "PYTHONPATH"
                | "PYTHONHOME"
                | "PERL5OPT"
                | "PERL5LIB"
                | "RUBYOPT"
                | "NODE_OPTIONS"
                | "RUSTC_WRAPPER"
                | "RUSTC"
                | "RUSTFLAGS"
                | "GLIBC_TUNABLES"
                | "TMPDIR"
                | "TMP"
                | "TEMP"
                | "SSL_CERT_FILE"
                | "SSL_CERT_DIR"
                | "REQUESTS_CA_BUNDLE"
                | "CURL_CA_BUNDLE"
                | "HTTP_PROXY"
                | "HTTPS_PROXY"
                | "ALL_PROXY"
                | "NO_PROXY"
        )
}

#[cfg(test)]
mod tests;
