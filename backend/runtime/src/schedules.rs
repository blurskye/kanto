//! Owns saved timed prompts, timezone handling and records of each scheduled occurrence.
//! `save`, `list`, `pause` and `run_now` manage schedules, while
//! `dispatch::Dispatcher::start` checks for due work.
//! It does not run a separate agent loop; scheduled prompts enter the normal
//! `tasks` and `runs` execution path.
pub mod admission;
pub mod calendar;
pub mod dispatch;
#[cfg(test)]
mod tests;

use crate::runs::lifecycle::TerminalStatus;
use crate::storage::db::queries::schedules as q;
use crate::{
    identity::Principal,
    storage::{db::Database, unix_timestamp},
};
#[cfg(test)]
use calendar::FixedCalendar;
use calendar::{iana::IanaCalendar, Calendar};
use kanto_contracts::{
    hooks::HookOriginalOutcome,
    runs::{AgentChatIntent, AgentRunMode},
    schedules::*,
    tasks::SubmitTask,
};

pub const POOL_UNAVAILABLE: &str = "The schedule's pool isn't available.";
pub const IANA_UNAVAILABLE: &str =
    "Unknown timezone. Use a name like Europe/London, UTC or UTC±HH:MM.";
const BOT_UNAVAILABLE: &str = "The schedule's bot isn't available to you.";

/// Argument name that an admitted project-work snapshot uses for its triggering run.
const TRIGGER_ARG: &str = "trigger";
/// Includes the generated run identity and outcome added only to an occurrence.
const TRIGGER_RESERVE_BYTES: usize = 512;
pub(crate) const MAX_SNAPSHOT_BYTES: usize = 64 * 1024;
#[derive(Debug)]
pub enum Failure {
    Conflict,
    Unavailable,
    Invalid(&'static str),
    Unsupported(&'static str),
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Conflict => "The schedule changed. Your edits were kept; compare before saving.",
            Self::Unavailable => "You can't use this schedule.",
            Self::Invalid(message) | Self::Unsupported(message) => message,
        })
    }
}
impl std::error::Error for Failure {}

pub fn support() -> ScheduleSupport {
    ScheduleSupport {
        timezones: vec![
            "UTC".into(),
            "UTC±HH:MM (fixed offset)".into(),
            "America/New_York".into(),
            "Europe/London".into(),
            "Asia/Tokyo".into(),
            "Australia/Lord_Howe".into(),
            "Pacific/Apia".into(),
        ],
        iana_reason: None,
        pool_reason: None,
    }
}
pub fn support_reason(
    calendar: &dyn Calendar,
    definition: &ScheduleDefinition,
) -> Option<&'static str> {
    let timezone = match &definition.timing {
        ScheduleTiming::Daily { timezone, .. } | ScheduleTiming::Once { timezone, .. } => timezone,
        // A project-work trigger has no calendar time to resolve.
        ScheduleTiming::AfterProjectWork { .. } => return None,
    };
    if !calendar.supports(timezone) {
        return Some(IANA_UNAVAILABLE);
    }
    None
}
async fn current_bot_reason(
    database: &Database,
    principal: &Principal,
    definition: &ScheduleDefinition,
) -> anyhow::Result<Option<&'static str>> {
    if let Some(id) = &definition.bot_id {
        if crate::bots::by_id(database, principal, id).await?.is_none() {
            return Ok(Some(BOT_UNAVAILABLE));
        }
    }
    Ok(None)
}
pub async fn load_support(
    database: &Database,
    principal: &Principal,
) -> anyhow::Result<ScheduleSupport> {
    authority(database, principal).await?;
    Ok(support())
}
pub async fn resolve_time(
    database: &Database,
    principal: &Principal,
    request: ResolveScheduleTime,
) -> anyhow::Result<ResolvedScheduleTime> {
    authority(database, principal).await?;
    anyhow::ensure!(
        IanaCalendar.supports(&request.timezone),
        Failure::Unsupported("Choose a recognized IANA timezone, UTC or UTC±HH:MM.")
    );
    let at = calendar::resolve_time(&IanaCalendar, &request)
        .map_err(|_| Failure::Invalid("Choose a valid local date/time and supported timezone."))?;
    Ok(ResolvedScheduleTime { request, at })
}
pub async fn allocate_id(database: &Database, principal: &Principal) -> anyhow::Result<String> {
    authority(database, principal).await?;
    Ok(uuid::Uuid::new_v4().to_string())
}
pub async fn load(
    database: &Database,
    principal: &Principal,
    id: String,
) -> anyhow::Result<ScheduleView> {
    identifier(&id)?;
    authority(database, principal).await?;
    let mut tx = database.transaction().await?;
    let row = q::load(&mut tx, principal.user_id(), &id)
        .await?
        .ok_or(Failure::Unavailable)?;
    tx.commit().await?;
    projection(database, &IanaCalendar, principal, row).await
}
pub fn validate(definition: &ScheduleDefinition) -> anyhow::Result<()> {
    let invalid = |message| anyhow::Error::new(Failure::Invalid(message));
    anyhow::ensure!(serde_json::to_vec(definition)?.len() <= MAX_SNAPSHOT_BYTES,
        Failure::Invalid("Schedule arguments are too large. Leave room for the saved settings and triggering run."));
    if definition.name.trim().is_empty()
        || definition.name.len() > 256
        || definition.prompt.trim().is_empty()
        || definition.prompt.len() > 8192
    {
        return Err(invalid(
            "Choose a name (1–256 bytes) and prompt (1–8192 bytes).",
        ));
    }
    let valid_ref = |s: &str| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control);
    if [
        &definition.project_directory_id,
        &definition.bot_id,
        &definition.agent_id,
    ]
    .into_iter()
    .flatten()
    .any(|s| !valid_ref(s))
    {
        return Err(invalid("Invalid saved resource reference."));
    }
    match &definition.selection {
        ScheduleSelection::Direct {
            provider_id,
            account_id,
            model_id,
        } if [provider_id, account_id, model_id]
            .iter()
            .all(|s| valid_ref(s)) => {}
        ScheduleSelection::Pool {
            pool_id,
            alias_id,
            revision,
        } if valid_ref(pool_id) && valid_ref(alias_id) && *revision > 0 => {}
        _ => {
            return Err(invalid(
                "Choose an exact model/account or an explicitly saved pool alias.",
            ))
        }
    }
    if let ScheduleTiming::AfterProjectWork { outcomes } = &definition.timing {
        anyhow::ensure!(
            !outcomes.is_empty()
                && definition.project_directory_id.is_some()
                && definition
                    .workflow
                    .as_ref()
                    .is_some_and(|pin| pin.args.is_object()),
            Failure::Invalid(
                "A project-work trigger needs a saved workflow with object arguments, an explicit project and at least one outcome."
            )
        );
    }
    match &definition.timing {
        ScheduleTiming::Once { at, timezone }
            if valid_ref(timezone)
                && *at >= 0
                && time::OffsetDateTime::from_unix_timestamp(*at).is_ok() => {}
        ScheduleTiming::Daily {
            timezone,
            hour,
            minute,
            ..
        } if valid_ref(timezone) && *hour < 24 && *minute < 60 => {}
        ScheduleTiming::AfterProjectWork { .. } => {}
        _ => {
            return Err(invalid(
                "Choose a valid UTC timestamp or daily timezone/time.",
            ))
        }
    }
    let tolerance = match definition.missed {
        MissedPolicy::Skip { grace_seconds } => grace_seconds,
        MissedPolicy::Latest { within_seconds } => within_seconds,
    };
    if tolerance > 7 * 86400 {
        return Err(invalid(
            "Missed-occurrence tolerance must not exceed seven days.",
        ));
    }
    if definition.limits.model_attempts == 0 || definition.limits.elapsed_seconds == 0 {
        return Err(invalid(
            "Choose positive model-attempt and elapsed-time limits explicitly.",
        ));
    }
    Ok(())
}
fn validate_saved_size(definition: &ScheduleDefinition) -> anyhow::Result<()> {
    let reserve = if matches!(definition.timing, ScheduleTiming::AfterProjectWork { .. }) {
        TRIGGER_RESERVE_BYTES
    } else {
        0
    };
    anyhow::ensure!(serde_json::to_vec(definition)?.len() <= MAX_SNAPSHOT_BYTES - reserve,
        Failure::Invalid("Schedule arguments are too large. Leave room for the saved settings and triggering run."));
    Ok(())
}
fn identifier(id: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        uuid::Uuid::parse_str(id).is_ok(),
        Failure::Invalid("Schedule IDs must be stable UUIDs.")
    );
    Ok(())
}
fn mutation(target: &ScheduleMutation) -> anyhow::Result<()> {
    identifier(&target.id)?;
    anyhow::ensure!(
        target.expected_revision > 0 && target.expected_revision < i64::MAX,
        Failure::Invalid("Invalid schedule revision.")
    );
    Ok(())
}
fn operation(id: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        !id.is_empty()
            && id.len() <= 128
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
        Failure::Invalid("Invalid stable operation identity.")
    );
    Ok(())
}
async fn authority(database: &Database, principal: &Principal) -> anyhow::Result<()> {
    let mut tx = database.transaction().await?;
    anyhow::ensure!(
        principal.is_admin() && q::enabled(&mut tx, principal.user_id()).await?,
        Failure::Unavailable
    );
    tx.commit().await?;
    Ok(())
}
async fn projection(
    database: &Database,
    calendar: &dyn Calendar,
    principal: &Principal,
    row: q::Record,
) -> anyhow::Result<ScheduleView> {
    let last = q::activity_page(database, &row.principal, &row.id, None)
        .await?
        .into_iter()
        .next()
        .map(|(_, view)| view);
    let bot = current_bot_reason(database, principal, &row.definition).await?;
    let selection = if matches!(row.definition.selection, ScheduleSelection::Pool { .. })
        && !selection_reference_current(database, principal, &row.definition.selection).await?
    {
        Some(POOL_UNAVAILABLE)
    } else {
        None
    };
    let mut view = projected(calendar, row, last);
    if view.support_reason.is_none() {
        view.support_reason = selection.or(bot).map(str::to_owned);
    }
    Ok(view)
}
fn projected(
    calendar: &dyn Calendar,
    row: q::Record,
    last: Option<OccurrenceView>,
) -> ScheduleView {
    let support_reason = support_reason(calendar, &row.definition).map(str::to_owned);
    let next_at = if row.retired || row.definition.paused {
        None
    } else {
        row.next_at
    };
    ScheduleView {
        id: row.id,
        revision: row.revision,
        definition: row.definition,
        retired: row.retired,
        next_at,
        last,
        support_reason,
    }
}
pub async fn list(
    database: &Database,
    principal: &Principal,
    after: Option<String>,
) -> anyhow::Result<SchedulePage> {
    authority(database, principal).await?;
    if let Some(id) = &after {
        identifier(id)?;
    }
    let mut rows = q::list(database, principal.user_id(), after.as_deref()).await?;
    let more = rows.len() > PAGE_SIZE;
    rows.truncate(PAGE_SIZE);
    let next_after = if more {
        rows.last().map(|r| r.id.clone())
    } else {
        None
    };
    let ids = rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
    let mut last = q::last_for_schedules(database, principal.user_id(), &ids).await?;
    let bots = if rows.iter().any(|row| row.definition.bot_id.is_some()) {
        crate::bots::list(database, principal).await?
    } else {
        Vec::new()
    };
    let pool_refs = rows
        .iter()
        .filter_map(|row| match &row.definition.selection {
            ScheduleSelection::Pool {
                pool_id,
                alias_id,
                revision,
            } => Some((row.id.clone(), pool_id.clone(), alias_id.clone(), *revision)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let current_pools =
        q::current_pool_references(database, principal.user_id(), &pool_refs).await?;
    let mut schedules = Vec::new();
    for row in rows {
        let activity = last.remove(&row.id);
        let bot = row
            .definition
            .bot_id
            .as_ref()
            .filter(|id| !bots.iter().any(|bot| &bot.id == *id))
            .map(|_| BOT_UNAVAILABLE);
        let selection = if matches!(row.definition.selection, ScheduleSelection::Pool { .. })
            && !current_pools.contains(&row.id)
        {
            Some(POOL_UNAVAILABLE)
        } else {
            None
        };
        let mut view = projected(&IanaCalendar, row, activity);
        if view.support_reason.is_none() {
            view.support_reason = selection.or(bot).map(str::to_owned);
        }
        schedules.push(view);
    }
    Ok(SchedulePage {
        schedules,
        next_after,
    })
}
pub async fn save(
    database: &Database,
    principal: &Principal,
    input: SaveSchedule,
) -> anyhow::Result<ScheduleView> {
    save_with_calendar(
        database,
        principal,
        input,
        &IanaCalendar,
        unix_timestamp()? as i64,
    )
    .await
}
pub async fn save_with_calendar(
    database: &Database,
    principal: &Principal,
    input: SaveSchedule,
    calendar: &dyn Calendar,
    now: i64,
) -> anyhow::Result<ScheduleView> {
    identifier(&input.id)?;
    validate(&input.definition)?;
    validate_saved_size(&input.definition)?;
    reserve_trigger_key(&input.definition)?;
    anyhow::ensure!(
        input.expected_revision >= 0 && input.expected_revision < i64::MAX && now >= 0,
        Failure::Invalid("Invalid schedule revision/time.")
    );
    authority(database, principal).await?;
    // Reconcile a lost configuration ACK before today's resource availability.
    // This is an owned read, never a fresh grant or another timer activation.
    let mut read = database.transaction().await?;
    let receipt = q::load(&mut read, principal.user_id(), &input.id).await?;
    read.commit().await?;
    if let Some(existing) = receipt {
        if existing.revision == input.expected_revision + 1
            && existing.definition == input.definition
            && !existing.retired
        {
            return projection(database, calendar, principal, existing).await;
        }
    }
    // Disabled definitions may retain unavailable/retired pool and timezone refs;
    // they remain inspectable and never fall back or acquire new grants.
    let unavailable_selection =
        if !selection_reference_current(database, principal, &input.definition.selection).await? {
            Some(POOL_UNAVAILABLE)
        } else {
            None
        };
    let unsupported = support_reason(calendar, &input.definition).or(unavailable_selection);
    if !input.definition.paused {
        if let Some(reason) = unsupported {
            return Err(Failure::Unsupported(reason).into());
        }
    }
    if !input.definition.paused {
        validate_selection(database, principal, &input.definition.selection).await?;
    }
    if !input.definition.paused {
        if let Some(pin) = &input.definition.workflow {
            crate::workflows::validate_pin(database, principal, pin).await?;
        }
    }
    if !input.definition.paused {
        if let Some(directory) = &input.definition.project_directory_id {
            crate::projects::Projects::new(database.clone())
                .authorize(principal, directory)
                .await?;
        }
    }
    if !input.definition.paused {
        if let Some(reason) = current_bot_reason(database, principal, &input.definition).await? {
            return Err(Failure::Unsupported(reason).into());
        }
    }
    if !input.definition.paused {
        if let Some(agent) = &input.definition.agent_id {
            let config =
                crate::storage::db::queries::configuration::load_configuration(database).await?;
            anyhow::ensure!(
                config
                    .agents
                    .iter()
                    .any(|a| &a.id == agent && a.is_main_agent),
                Failure::Invalid("Selected agent is unavailable for main work.")
            );
        }
    }
    let mut next = if unsupported.is_some() {
        None
    } else {
        calendar::first(calendar, &input.definition.timing, now)?
    };
    let mut tx = database.write_transaction().await?;
    // An identical save with a lost ACK returns the durable version; different
    // local intent at the same expected revision remains a real CAS conflict.
    if let Some(existing) = q::load(&mut tx, principal.user_id(), &input.id).await? {
        if existing.revision == input.expected_revision + 1
            && existing.definition == input.definition
            && !existing.retired
        {
            tx.commit().await?;
            return projection(database, calendar, principal, existing).await;
        }
        if unsupported.is_none() && existing.definition.timing == input.definition.timing {
            // Metadata edits and pause/resume never re-arm a consumed one-shot.
            // Changing its actual time is a new explicit scheduling decision.
            if matches!(input.definition.timing, ScheduleTiming::Once { .. })
                && existing.next_at.is_none()
                && q::timing_consumed(
                    &mut tx,
                    principal.user_id(),
                    &input.id,
                    &input.definition.timing,
                )
                .await?
            {
                next = None;
            } else if existing.next_at.is_some()
                && existing.definition.paused == input.definition.paused
            {
                next = existing.next_at;
            }
        }
    }
    anyhow::ensure!(
        q::save(&mut tx, principal.user_id(), &input, next, now).await?,
        Failure::Conflict
    );
    let row = q::load(&mut tx, principal.user_id(), &input.id)
        .await?
        .ok_or(Failure::Unavailable)?;
    tx.commit().await?;
    projection(database, calendar, principal, row).await
}
pub async fn pause(
    database: &Database,
    principal: &Principal,
    input: PauseSchedule,
) -> anyhow::Result<ScheduleView> {
    mutation(&input.target)?;
    let mut tx = database.transaction().await?;
    let row = q::load(&mut tx, principal.user_id(), &input.target.id)
        .await?
        .ok_or(Failure::Unavailable)?;
    tx.commit().await?;
    let mut definition = row.definition;
    definition.paused = input.paused;
    save(
        database,
        principal,
        SaveSchedule {
            id: input.target.id,
            expected_revision: input.target.expected_revision,
            definition,
        },
    )
    .await
}
pub async fn retire(
    database: &Database,
    principal: &Principal,
    input: ScheduleMutation,
) -> anyhow::Result<ScheduleView> {
    mutation(&input)?;
    authority(database, principal).await?;
    let mut tx = database.write_transaction().await?;
    let row = q::load(&mut tx, principal.user_id(), &input.id)
        .await?
        .ok_or(Failure::Unavailable)?;
    if !(row.retired && row.revision == input.expected_revision + 1) {
        anyhow::ensure!(
            q::retire(
                &mut tx,
                principal.user_id(),
                &input,
                unix_timestamp()? as i64
            )
            .await?,
            Failure::Conflict
        );
    }
    let row = q::load(&mut tx, principal.user_id(), &input.id)
        .await?
        .ok_or(Failure::Unavailable)?;
    tx.commit().await?;
    projection(database, &IanaCalendar, principal, row).await
}
pub async fn activity(
    database: &Database,
    principal: &Principal,
    id: String,
    before: Option<i64>,
) -> anyhow::Result<OccurrencePage> {
    identifier(&id)?;
    authority(database, principal).await?;
    anyhow::ensure!(
        before.is_none_or(|n| n > 0),
        Failure::Invalid("Invalid activity cursor.")
    );
    let mut rows = q::activity_page(database, principal.user_id(), &id, before).await?;
    let more = rows.len() > PAGE_SIZE;
    rows.truncate(PAGE_SIZE);
    let next_before = if more { rows.last().map(|r| r.0) } else { None };
    Ok(OccurrencePage {
        occurrences: rows.into_iter().map(|r| r.1).collect(),
        next_before,
    })
}
fn stable_id(schedule: &str, revision: i64, key: &str) -> String {
    uuid::Uuid::new_v5(
        &uuid::Uuid::NAMESPACE_URL,
        format!("kanto/schedule/{schedule}/{revision}/{key}").as_bytes(),
    )
    .to_string()
}
/// Run-now queues a new manual occurrence for normal admission.
pub async fn run_now(
    database: &Database,
    principal: &Principal,
    input: RunScheduleNow,
) -> anyhow::Result<OccurrenceView> {
    run_now_at(database, principal, input, unix_timestamp()? as i64).await
}
pub(crate) async fn run_now_at(
    database: &Database,
    principal: &Principal,
    input: RunScheduleNow,
    now: i64,
) -> anyhow::Result<OccurrenceView> {
    mutation(&input.target)?;
    operation(&input.operation_id)?;
    authority(database, principal).await?;
    let mut read = database.transaction().await?;
    if let Some(existing) =
        q::manual_existing(&mut read, principal.user_id(), &input.operation_id).await?
    {
        read.commit().await?;
        return manual_receipt(database, principal, &input, existing).await;
    }
    let observed = q::load(&mut read, principal.user_id(), &input.target.id)
        .await?
        .ok_or(Failure::Unavailable)?;
    read.commit().await?;
    anyhow::ensure!(
        !observed.retired && observed.revision == input.target.expected_revision,
        Failure::Conflict
    );
    if let Some(reason) = support_reason(&IanaCalendar, &observed.definition) {
        return Err(Failure::Unsupported(reason).into());
    }
    validate_selection(database, principal, &observed.definition.selection).await?;
    // Check the bot exists here; admission checks its live policy in the writer.
    if let Some(reason) = current_bot_reason(database, principal, &observed.definition).await? {
        return Err(Failure::Unsupported(reason).into());
    }
    let mut tx = database.write_transaction().await?;
    if let Some(existing) =
        q::manual_existing(&mut tx, principal.user_id(), &input.operation_id).await?
    {
        tx.commit().await?;
        return manual_receipt(database, principal, &input, existing).await;
    }
    let row = q::load(&mut tx, principal.user_id(), &input.target.id)
        .await?
        .ok_or(Failure::Unavailable)?;
    anyhow::ensure!(
        !row.retired && row.revision == observed.revision && row.definition == observed.definition,
        Failure::Conflict
    );
    anyhow::ensure!(
        !matches!(
            row.definition.timing,
            ScheduleTiming::AfterProjectWork { .. }
        ),
        Failure::Invalid("This schedule runs after project work.")
    );
    let id = stable_id(
        &row.id,
        row.revision,
        &format!("manual/{}", input.operation_id),
    );
    let operation = format!("schedule-{id}");
    let (state, reason) = overlap(&mut tx, &row).await?;
    let hash = request_hash(&row.definition)?;
    q::insert_occurrence(
        &mut tx,
        &row,
        &q::NewOccurrence {
            id: &id,
            operation: &operation,
            intent_hash: &hash,
            due: now,
            now,
            omitted: 0,
            state,
            reason,
            manual_key: Some(&input.operation_id),
            source_run: None,
        },
    )
    .await?;
    let view = q::find_occurrence(&mut tx, principal.user_id(), &id)
        .await?
        .ok_or(Failure::Unavailable)?
        .view;
    tx.commit().await?;
    Ok(view)
}
async fn manual_receipt(
    database: &Database,
    principal: &Principal,
    input: &RunScheduleNow,
    existing: q::Occurrence,
) -> anyhow::Result<OccurrenceView> {
    anyhow::ensure!(
        existing.view.schedule_id == input.target.id
            && existing.view.schedule_revision == input.target.expected_revision
            && existing.view.manual,
        Failure::Conflict
    );
    let before = existing
        .sequence
        .checked_add(1)
        .ok_or(Failure::Unavailable)?;
    q::activity_page(
        database,
        principal.user_id(),
        &input.target.id,
        Some(before),
    )
    .await?
    .into_iter()
    .map(|(_, v)| v)
    .find(|v| v.id == existing.view.id)
    .ok_or_else(|| Failure::Unavailable.into())
}
async fn overlap(
    tx: &mut crate::storage::db::Transaction<'_>,
    row: &q::Record,
) -> anyhow::Result<(OccurrenceState, Option<&'static str>)> {
    if q::waiting(tx, &row.id).await? {
        return Ok((
            OccurrenceState::Skipped,
            Some("A run is already waiting to start."),
        ));
    }
    if q::active(tx, &row.id).await? && row.definition.overlap == OverlapPolicy::SkipWhileActive {
        return Ok((
            OccurrenceState::Skipped,
            Some("Skipped: the previous run is still going."),
        ));
    }
    Ok((OccurrenceState::Queued, None))
}
/// Atomic stable occurrence claim and next cursor. Only one competing dispatcher
/// can advance the current revision/cursor and accept its occurrence.
pub(crate) async fn claim_due(
    database: &Database,
    calendar: &dyn Calendar,
    row: &q::Record,
    now: i64,
) -> anyhow::Result<bool> {
    let cursor = row.next_at.ok_or(Failure::Unavailable)?;
    let plan = calendar::due(
        calendar,
        &row.definition.timing,
        row.definition.missed,
        cursor,
        now,
    )?;
    let id = stable_id(&row.id, row.revision, &format!("timed/{cursor}"));
    let operation = format!("schedule-{id}");
    let mut tx = database.write_transaction().await?;
    if !q::advance(&mut tx, row, plan.next).await? {
        return Ok(false);
    }
    let (state, reason) = if !plan.admit {
        (
            OccurrenceState::Skipped,
            Some("Skipped by the saved missed-occurrence policy."),
        )
    } else {
        overlap(&mut tx, row).await?
    };
    let hash = request_hash(&row.definition)?;
    anyhow::ensure!(
        q::insert_occurrence(
            &mut tx,
            row,
            &q::NewOccurrence {
                id: &id,
                operation: &operation,
                intent_hash: &hash,
                due: plan.at,
                now,
                omitted: plan.omitted,
                state,
                reason,
                manual_key: None,
                source_run: None,
            }
        )
        .await?,
        "Occurrence identity already exists for the current cursor."
    );
    tx.commit().await?;
    Ok(true)
}
/// Canonical root settlement calls this in the same writer as the winning terminal
/// row, so a trigger exists only for an outcome that persisted. Children, workers
/// and hook actions never reach it. Each matching schedule records one occurrence
/// keyed by its revision and this run; a repeated or lost settlement records nothing.
pub(crate) async fn record_run_finished_in(
    tx: &mut crate::storage::db::Transaction<'_>,
    run: &str,
    status: TerminalStatus,
) -> anyhow::Result<()> {
    let Some((principal, project)) = q::root_run_scope_in(tx, run).await? else {
        return Ok(());
    };
    let outcome = event_outcome(status);
    let mut matching = Vec::new();
    for row in q::event_candidates_in(tx, &principal, &project).await? {
        let listed = match &row.definition.timing {
            ScheduleTiming::AfterProjectWork { outcomes } => outcomes.contains(&outcome),
            _ => false,
        };
        if listed {
            matching.push(row);
        }
    }
    // Work that a trigger admitted, or that started from one, never starts another.
    if matching.is_empty() || q::event_origin_in(tx, run).await? {
        return Ok(());
    }
    for row in &matching {
        record_event_occurrence(tx, row, run, outcome).await?;
    }
    Ok(())
}
async fn record_event_occurrence(
    tx: &mut crate::storage::db::Transaction<'_>,
    row: &q::Record,
    run: &str,
    outcome: HookOriginalOutcome,
) -> anyhow::Result<()> {
    if q::event_recorded_in(tx, &row.id, row.revision, run).await? {
        return Ok(());
    }
    let mut snapshot = row.clone();
    add_trigger(&mut snapshot.definition, run, outcome)?;
    let id = stable_id(&row.id, row.revision, &format!("event/run/{run}"));
    let operation = format!("schedule-{id}");
    let (state, reason) = overlap(tx, row).await?;
    let hash = request_hash(&snapshot.definition)?;
    let now = unix_timestamp()? as i64;
    anyhow::ensure!(
        q::insert_occurrence(
            tx,
            &snapshot,
            &q::NewOccurrence {
                id: &id,
                operation: &operation,
                intent_hash: &hash,
                due: now,
                now,
                omitted: 0,
                state,
                reason,
                manual_key: None,
                source_run: Some(run),
            },
        )
        .await?,
        "Project-work occurrence identity already exists."
    );
    Ok(())
}
/// The admitted snapshot names the source run and its outcome in the pinned
/// arguments. The saved definition itself never gains this key.
fn add_trigger(
    definition: &mut ScheduleDefinition,
    run: &str,
    outcome: HookOriginalOutcome,
) -> anyhow::Result<()> {
    let pin = definition.workflow.as_mut().ok_or(Failure::Invalid(
        "A project-work trigger needs a saved workflow.",
    ))?;
    let args = pin.args.as_object_mut().ok_or(Failure::Invalid(
        "Workflow arguments must be a JSON object.",
    ))?;
    args.insert(
        TRIGGER_ARG.to_owned(),
        serde_json::json!({"run_id": run, "outcome": outcome}),
    );
    Ok(())
}
/// The saved definition an occurrence snapshot was copied from. An event snapshot
/// differs only by the trigger argument, so admission compares against that form.
pub(crate) fn saved_definition(snapshot: &ScheduleDefinition, event: bool) -> ScheduleDefinition {
    let mut saved = snapshot.clone();
    if event {
        if let Some(args) = saved
            .workflow
            .as_mut()
            .and_then(|pin| pin.args.as_object_mut())
        {
            args.remove(TRIGGER_ARG);
        }
    }
    saved
}
/// Saved arguments belong to the user. The trigger name is reserved for the
/// per-occurrence snapshot, so a saved value can never pose as a run.
fn reserve_trigger_key(definition: &ScheduleDefinition) -> anyhow::Result<()> {
    if matches!(definition.timing, ScheduleTiming::AfterProjectWork { .. }) {
        let reserved = definition
            .workflow
            .as_ref()
            .is_some_and(|pin| pin.args.get(TRIGGER_ARG).is_some());
        anyhow::ensure!(
            !reserved,
            Failure::Invalid("The workflow argument name trigger is reserved for project-work triggers. Rename it before saving.")
        );
    }
    Ok(())
}
/// Settled root outcomes as the saved filter names them. Interrupted work may already
/// have produced its effect, so it reads as unknown rather than as success.
fn event_outcome(status: TerminalStatus) -> HookOriginalOutcome {
    match status {
        TerminalStatus::Completed => HookOriginalOutcome::Succeeded,
        TerminalStatus::Failed => HookOriginalOutcome::Failed,
        TerminalStatus::Cancelled => HookOriginalOutcome::Cancelled,
        TerminalStatus::Interrupted => HookOriginalOutcome::Unknown,
    }
}
fn task_intent(occurrence: &q::Occurrence) -> anyhow::Result<SubmitTask> {
    let definition = &occurrence.definition;
    validate(definition)?;
    request_from_definition(definition, &occurrence.operation)
}
async fn selection_reference_current(
    database: &Database,
    principal: &Principal,
    selection: &ScheduleSelection,
) -> anyhow::Result<bool> {
    let ScheduleSelection::Pool {
        pool_id,
        alias_id,
        revision,
    } = selection
    else {
        return Ok(true);
    };
    let mut tx = database.transaction().await?;
    let pool =
        crate::storage::db::queries::providers::pools::load(&mut tx, principal.user_id(), pool_id)
            .await?;
    tx.commit().await?;
    Ok(pool.is_some_and(|p| {
        p.revision == *revision
            && !p.retired
            && !p.configuration.paused
            && p.configuration
                .aliases
                .iter()
                .any(|a| a.id.as_ref() == Some(alias_id))
    }))
}
async fn validate_selection(
    database: &Database,
    principal: &Principal,
    selection: &ScheduleSelection,
) -> anyhow::Result<()> {
    if let ScheduleSelection::Pool {
        pool_id,
        alias_id,
        revision,
    } = selection
    {
        let accepted = crate::providers::pools::admit_selection(
            database,
            principal.user_id(),
            kanto_contracts::providers::pools::ModelSelection::PoolAlias {
                pool_id: pool_id.clone(),
                alias_id: alias_id.clone(),
                revision: *revision,
            },
            crate::providers::pools::EngineRouting::NativePerOperation,
        )
        .await?;
        anyhow::ensure!(accepted.is_pool(), Failure::Unsupported(POOL_UNAVAILABLE));
    }
    Ok(())
}
pub(crate) fn request_hash(definition: &ScheduleDefinition) -> anyhow::Result<String> {
    let request = request_from_definition(definition, "schedule-hash")?;
    crate::tasks::intent_hash_for_workflow(
        &request,
        definition
            .workflow
            .as_ref()
            .map(|pin| (&pin.reference, &pin.args)),
    )
}
fn request_from_definition(
    definition: &ScheduleDefinition,
    operation: &str,
) -> anyhow::Result<SubmitTask> {
    let (model_selection, provider, account, model) = match &definition.selection {
        ScheduleSelection::Direct {
            provider_id,
            account_id,
            model_id,
        } => (
            None,
            Some(provider_id.clone()),
            Some(account_id.clone()),
            Some(model_id.clone()),
        ),
        ScheduleSelection::Pool {
            pool_id,
            alias_id,
            revision,
        } => (
            Some(
                kanto_contracts::providers::pools::ModelSelection::PoolAlias {
                    pool_id: pool_id.clone(),
                    alias_id: alias_id.clone(),
                    revision: *revision,
                },
            ),
            None,
            None,
            None,
        ),
    };
    Ok(SubmitTask {operation_id:operation.to_owned(),request:AgentChatIntent {
        codemode: None,
        chat_id:0,model_selection,bot_id:definition.bot_id.clone(),prompt:definition.prompt.clone(),mode:AgentRunMode::Build,
        access_scope:definition.access_scope,agent_id:definition.agent_id.clone(),project_directory_id:definition.project_directory_id.clone(),
        preferred_provider_id:provider,preferred_model_id:model,preferred_account_id:account,
        thinking_variant:None,speed_variant:None,attachment_ids:Vec::new(),
        worktree: None,
    }, acceptance_criteria:vec!["Return the factual result of the scheduled prompt, including any blockers; execution completion is not proof of goal achievement.".into()],limits:definition.limits.clone()})
}
