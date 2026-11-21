//! Durable immutable installations use the existing Wasmi engine, with no host imports.
use crate::{
    identity::Principal,
    storage::db::{
        queries::{credentials::named as authority, extension_settings as q},
        Database,
    },
};
use kanto_contracts::{extension_settings::*, extensions::WasmInvocationResult};
use sha2::{Digest, Sha256};
#[derive(Debug)]
pub enum Failure {
    Invalid,
    Conflict,
    Forbidden,
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Invalid => "The extension bundle is invalid or uses unsupported contributions. Check its name, version, size and tool definitions.",
            Self::Forbidden => "You cannot change this extension.",
            Self::Conflict => "The extension changed. Reload before retrying.",
        })
    }
}
impl std::error::Error for Failure {}
fn permission_error(error: anyhow::Error) -> anyhow::Error {
    if error.downcast_ref::<authority::Denied>().is_some() {
        Failure::Forbidden.into()
    } else {
        error
    }
}
#[derive(Clone)]
pub struct ExtensionSettings {
    database: Database,
}
impl ExtensionSettings {
    pub fn new(database: Database) -> Self {
        Self { database }
    }
    /// Current installation metadata, without loading executable or instruction bodies.
    pub async fn bootstrap_manifests(
        &self,
        p: &Principal,
    ) -> anyhow::Result<Vec<kanto_contracts::extensions::InstalledExtensionSummary>> {
        let mut tx = self.database.transaction().await?;
        authority::authorize(&mut tx, p.user_id(), None, false)
            .await
            .map_err(permission_error)?;
        let manifests = q::manifests(&mut tx, p.user_id()).await?;
        tx.commit().await?;
        Ok(manifests)
    }
    pub async fn list(&self, p: &Principal, after: Option<&str>) -> anyhow::Result<ExtensionPage> {
        let mut tx = self.database.transaction().await?;
        authority::authorize(&mut tx, p.user_id(), None, true)
            .await
            .map_err(permission_error)?;
        let page = q::list(&mut tx, p.user_id(), after.unwrap_or("")).await?;
        tx.commit().await?;
        Ok(page)
    }
    pub async fn install(
        &self,
        p: &Principal,
        r: InstallExtension,
    ) -> anyhow::Result<ExtensionView> {
        let bundle = validated_bundle(r.bundle).await?;
        let r = InstallExtension { bundle, ..r };
        let digest = Sha256::digest(serde_json::to_vec(&r.bundle)?)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let mut tx = self.database.write_transaction().await?;
        authority::authorize(&mut tx, p.user_id(), None, true)
            .await
            .map_err(permission_error)?;
        let view = q::install(&mut tx, p.user_id(), &r, &digest).await?;
        tx.commit().await?;
        Ok(view)
    }
    pub async fn configure(
        &self,
        p: &Principal,
        r: ConfigureExtension,
    ) -> anyhow::Result<ExtensionView> {
        let mut tx = self.database.write_transaction().await?;
        authority::authorize(&mut tx, p.user_id(), None, true)
            .await
            .map_err(permission_error)?;
        let row = q::load(&mut tx, p.user_id(), &r.reference.id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Extension missing."))?;
        anyhow::ensure!(
            r.granted_tools.len() <= 128
                && r.granted_tools
                    .iter()
                    .all(|id| row.view.available_tools.contains(id))
                && (row.view.kind == ExtensionKind::Instructions || !r.instructions_granted),
            "Undeclared extension grant."
        );
        let view = q::configure(&mut tx, p.user_id(), &r).await?;
        tx.commit().await?;
        Ok(view)
    }
    pub async fn versions(
        &self,
        p: &Principal,
        r: &ExtensionRef,
        before: Option<i64>,
    ) -> anyhow::Result<ExtensionVersionPage> {
        let mut tx = self.database.transaction().await?;
        authority::authorize(&mut tx, p.user_id(), None, true)
            .await
            .map_err(permission_error)?;
        let row = q::load(&mut tx, p.user_id(), &r.id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Extension missing."))?;
        anyhow::ensure!(
            row.view.reference == *r && before.is_none_or(|b| b > 0),
            "Extension version scope changed."
        );
        let page = q::version_page(&mut tx, p.user_id(), r, before.unwrap_or(i64::MAX)).await?;
        tx.commit().await?;
        Ok(page)
    }
    pub async fn rollback(
        &self,
        p: &Principal,
        r: RollbackExtension,
    ) -> anyhow::Result<ExtensionView> {
        let mut tx = self.database.transaction().await?;
        authority::authorize(&mut tx, p.user_id(), None, true)
            .await
            .map_err(permission_error)?;
        let (bundle, digest) =
            q::version(&mut tx, p.user_id(), &r.reference.id, r.version_revision).await?;
        tx.commit().await?;
        let bundle = validated_bundle(bundle).await?;
        let mut tx = self.database.write_transaction().await?;
        authority::authorize(&mut tx, p.user_id(), None, true)
            .await
            .map_err(permission_error)?;
        let view = q::install(
            &mut tx,
            p.user_id(),
            &InstallExtension {
                expected_revision: Some(r.reference.revision),
                bundle,
            },
            &digest,
        )
        .await?;
        tx.commit().await?;
        Ok(view) // rollback is a NEW revision and clears all grants
    }
    pub async fn uninstall(&self, p: &Principal, r: ExtensionRef) -> anyhow::Result<()> {
        let mut tx = self.database.write_transaction().await?;
        authority::authorize(&mut tx, p.user_id(), None, true)
            .await
            .map_err(permission_error)?;
        q::uninstall(&mut tx, p.user_id(), &r).await?;
        tx.commit().await
    }
    pub async fn inspect_instructions(
        &self,
        p: &Principal,
        r: &ExtensionRef,
    ) -> anyhow::Result<String> {
        let mut tx = self.database.transaction().await?;
        authority::authorize(&mut tx, p.user_id(), None, true)
            .await
            .map_err(permission_error)?;
        let row = q::load(&mut tx, p.user_id(), &r.id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Instruction bundle missing."))?;
        anyhow::ensure!(
            row.view.reference == *r,
            "Instruction bundle revision changed."
        );
        match row.bundle {
            ExtensionBundle::Instructions { text, .. } => {
                tx.commit().await?;
                Ok(text)
            }
            _ => anyhow::bail!("Not an instruction bundle."),
        }
    }
    /// Backend admitted context consumer. Text stays exact and remains untrusted instructions, not authority.
    pub async fn instructions(&self, principal: &str, r: &ExtensionRef) -> anyhow::Result<String> {
        let mut tx = self.database.transaction().await?;
        authority::authorize(&mut tx, principal, None, false).await?;
        let row = q::load(&mut tx, principal, &r.id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Instruction bundle missing."))?;
        anyhow::ensure!(
            row.view.reference == *r && row.view.enabled && row.view.instructions_granted,
            "Instruction bundle was changed, disabled or revoked."
        );
        match row.bundle {
            ExtensionBundle::Instructions { text, .. } => {
                tx.commit().await?;
                Ok(text)
            }
            _ => anyhow::bail!("Not an instruction bundle."),
        }
    }
    /// Existing dispatcher owns tool-start/settlement facts and cancellation. This is not a new agent loop.
    pub async fn invoke_tool(
        &self,
        run_id: &str,
        chat_id: i64,
        r: &ExtensionRef,
        tool: &str,
        input: serde_json::Value,
        policy_revision: i64,
    ) -> anyhow::Result<WasmInvocationResult> {
        let (_, request, _, _, _) = crate::runs::service::load_execution(&self.database, run_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Run missing."))?;
        anyhow::ensure!(
            request.mode != kanto_contracts::runs::AgentRunMode::Plan,
            "Planning mode cannot execute installed tools."
        );
        crate::policy::access::require_bound(&self.database, &request, run_id, chat_id).await?;
        crate::policy::access::require_effect(
            crate::policy::access::captured(&request)?,
            crate::policy::access::Effect::UnconfinedExternal,
        )?;
        let principal = request
            .execution_principal
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Run authority missing."))?;
        let mut tx = self.database.transaction().await?;
        authority::authorize(
            &mut tx,
            principal,
            request.project_directory_id.as_deref(),
            false,
        )
        .await?;
        let row = q::load(&mut tx, principal, &r.id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Extension missing."))?;
        anyhow::ensure!(
            row.view.reference == *r
                && row.view.enabled
                && row.view.granted_tools.iter().any(|t| t == tool),
            "Extension changed, disabled or tool not granted."
        );
        tx.commit().await?;
        let ExtensionBundle::Wasm { manifest, modules } = row.bundle else {
            anyhow::bail!("Not a Wasm tool.")
        };
        let contribution = manifest
            .contributes
            .tools
            .iter()
            .find(|t| t.id == tool)
            .ok_or_else(|| anyhow::anyhow!("Tool missing."))?;
        let module = modules
            .iter()
            .find(|m| m.id == contribution.module)
            .ok_or_else(|| anyhow::anyhow!("Module missing."))?;
        crate::policy::settings::ToolPolicies::new(self.database.clone())
            .require(
                principal,
                policy_revision,
                &format!("extension:{}:{}", r.id, tool),
                &crate::policy::settings::MeasuredEffect {
                    project: request.project_directory_id.as_deref(),
                    path: None,
                    program: None,
                    host: None,
                    path_confined: true,
                    program_confined: true,
                    network_confined: true,
                },
            )
            .await?;
        crate::policy::access::require_bound(&self.database, &request, run_id, chat_id).await?;
        let bytes = module.bytes.clone();
        let function = contribution.function.clone();
        super::blocking(move || super::wasm::invoke_json_bytes(&bytes, &function, &input)).await
    }
}
async fn validated_bundle(bundle: ExtensionBundle) -> anyhow::Result<ExtensionBundle> {
    super::blocking(move || {
        validate_bundle(&bundle).map_err(|_| Failure::Invalid)?;
        Ok(bundle)
    })
    .await
}

pub fn validate_bundle(bundle: &ExtensionBundle) -> anyhow::Result<()> {
    anyhow::ensure!(
        crate::policy::settings::safe_id(bundle.id()),
        "Invalid extension ID."
    );
    anyhow::ensure!(
        serde_json::to_vec(bundle)?.len() <= 8 * 1024 * 1024,
        "Extension bundle exceeds 8 MiB."
    );
    match bundle {
        ExtensionBundle::Instructions {
            name,
            version,
            text,
            ..
        } => anyhow::ensure!(
            !name.trim().is_empty()
                && name.len() <= 256
                && !version.is_empty()
                && version.len() <= 128
                && text.len() <= 1024 * 1024,
            "Invalid instruction bundle."
        ),
        ExtensionBundle::Wasm { manifest, modules } => {
            anyhow::ensure!(
                !manifest.name.trim().is_empty()
                    && manifest.name.len() <= 256
                    && !manifest.version.is_empty()
                    && manifest.version.len() <= 128,
                "Invalid manifest identity."
            );
            let c = &manifest.contributes;
            let caps = &manifest.capabilities;
            anyhow::ensure!(c.providers.is_empty() && c.commands.is_empty() && c.sidebar.is_empty() && c.panels.is_empty() && c.workflow_nodes.is_empty() && caps.workflow_nodes.is_empty() && caps.channels.is_empty() && caps.providers.is_empty(),"Only JSON Wasm tools are implemented; UI/scripts/providers/workflows are not installable.");
            anyhow::ensure!(
                !modules.is_empty()
                    && modules.len() <= 16
                    && modules.len() == manifest.wasm.len()
                    && c.tools.len() <= 128,
                "Invalid module/tool count."
            );
            let engine = wasmi::Engine::default();
            let mut ids = std::collections::BTreeSet::new();
            for m in modules {
                anyhow::ensure!(
                    crate::policy::settings::safe_id(&m.id)
                        && ids.insert(&m.id)
                        && m.bytes.len() <= 2 * 1024 * 1024,
                    "Invalid module identity/size."
                );
                let declared = manifest
                    .wasm
                    .iter()
                    .find(|w| w.id == m.id)
                    .ok_or_else(|| anyhow::anyhow!("Undeclared module."))?;
                let p = &declared.permissions;
                anyhow::ensure!(
                    declared.abi == "kanto:json-v0"
                        && p.filesystem.is_empty()
                        && p.network.is_empty()
                        && p.providers.is_empty()
                        && p.auth.is_empty()
                        && p.ui.is_empty(),
                    "This JSON ABI has no host file/network/auth/UI imports."
                );
                let module = wasmi::Module::new(&engine, &m.bytes[..])?;
                anyhow::ensure!(
                    module.imports().next().is_none(),
                    "Host imports are unsupported."
                );
                anyhow::ensure!(
                    module
                        .get_export("memory")
                        .is_some_and(|e| e.memory().is_some()),
                    "JSON ABI requires exported memory."
                );
                use wasmi::ValType::{I32, I64};
                function_type(&module, "kanto_alloc", &[I32], &[I32])?;
                function_type(&module, "kanto_free", &[I32, I32], &[])?;
                for tool in c.tools.iter().filter(|t| t.module == m.id) {
                    function_type(&module, &tool.function, &[I32, I32], &[I64])?;
                }
            }
            let mut names = std::collections::BTreeSet::new();
            for t in &c.tools {
                anyhow::ensure!(
                    crate::policy::settings::safe_id(&t.id)
                        && names.insert(&t.id)
                        && ids.contains(&t.module)
                        && !t.function.is_empty()
                        && t.parameters.is_object(),
                    "Invalid tool declaration."
                );
            }
        }
    }
    Ok(())
}
fn function_type(
    module: &wasmi::Module,
    name: &str,
    params: &[wasmi::ValType],
    results: &[wasmi::ValType],
) -> anyhow::Result<()> {
    let export = module
        .get_export(name)
        .ok_or_else(|| anyhow::anyhow!("JSON ABI function is missing."))?;
    anyhow::ensure!(
        export
            .func()
            .is_some_and(|f| f.params() == params && f.results() == results),
        "JSON ABI function signature is incompatible."
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn installed_instructions_require_exact_current_grants_and_rollback_is_disabled() {
        let fixture = crate::storage::db::queries::extension_settings::fixture().await;
        let owner = ExtensionSettings::new(fixture.0.clone());
        let p = Principal::verified("owner".into(), "admin".into());
        let other = Principal::verified("other".into(), "admin".into());
        let bundle = ExtensionBundle::Instructions {
            id: "rules".into(),
            name: "Rules".into(),
            version: "1".into(),
            text: "👩‍💻\r\n字\n".into(),
        };
        let installed = owner
            .install(
                &p,
                InstallExtension {
                    expected_revision: None,
                    bundle,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            owner
                .inspect_instructions(&p, &installed.reference)
                .await
                .unwrap(),
            "👩‍💻\r\n字\n"
        );
        assert!(owner
            .inspect_instructions(&other, &installed.reference)
            .await
            .is_err());
        assert!(owner
            .instructions(p.user_id(), &installed.reference)
            .await
            .is_err());
        let granted = owner
            .configure(
                &p,
                ConfigureExtension {
                    reference: installed.reference,
                    enabled: true,
                    granted_tools: vec![],
                    instructions_granted: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            owner
                .instructions(p.user_id(), &granted.reference)
                .await
                .unwrap(),
            "👩‍💻\r\n字\n"
        );
        let disabled = owner
            .configure(
                &p,
                ConfigureExtension {
                    reference: granted.reference.clone(),
                    enabled: false,
                    granted_tools: vec![],
                    instructions_granted: true,
                },
            )
            .await
            .unwrap();
        let reenabled = owner
            .configure(
                &p,
                ConfigureExtension {
                    reference: disabled.reference,
                    enabled: true,
                    granted_tools: vec![],
                    instructions_granted: true,
                },
            )
            .await
            .unwrap();
        assert!(
            owner
                .instructions(p.user_id(), &granted.reference)
                .await
                .is_err(),
            "A-B-A must not revive a captured grant"
        );
        let rolled = owner
            .rollback(
                &p,
                RollbackExtension {
                    reference: reenabled.reference,
                    version_revision: 1,
                },
            )
            .await
            .unwrap();
        assert!(!rolled.enabled);
        assert!(!rolled.instructions_granted);
        assert!(owner
            .instructions(p.user_id(), &rolled.reference)
            .await
            .is_err());
        fixture.revoke(p.user_id()).await;
        assert!(owner.list(&p, None).await.is_err());
    }
    #[tokio::test]
    async fn omitted_wasm_abi_installs_with_the_supported_default() {
        let fixture = crate::storage::db::queries::extension_settings::fixture().await;
        let bytes = wat::parse_str(
            r#"(module (memory (export "memory") 1)
            (func (export "kanto_alloc") (param i32) (result i32) i32.const 1024)
            (func (export "kanto_free") (param i32 i32)))"#,
        )
        .unwrap();
        let manifest = serde_json::from_value(serde_json::json!({
            "id": "default-abi", "name": "Default ABI", "version": "1",
            "wasm": [{"id": "main", "path": "main.wasm"}]
        }))
        .unwrap();
        let bundle = ExtensionBundle::Wasm {
            manifest,
            modules: vec![ModuleBytes {
                id: "main".into(),
                bytes,
            }],
        };
        let ExtensionBundle::Wasm { manifest, .. } = &bundle else {
            unreachable!()
        };
        assert_eq!(manifest.wasm[0].abi, "kanto:json-v0");
        ExtensionSettings::new(fixture.0.clone())
            .install(
                &Principal::verified("owner".into(), "admin".into()),
                InstallExtension {
                    expected_revision: None,
                    bundle,
                },
            )
            .await
            .unwrap();
    }

    #[test]
    fn instruction_bytes_are_not_trimmed_and_oversize_is_rejected() {
        let mut b = ExtensionBundle::Instructions {
            id: "rules".into(),
            name: "Rules".into(),
            version: "1".into(),
            text: "\r\n字\n".into(),
        };
        validate_bundle(&b).unwrap();
        if let ExtensionBundle::Instructions { text, .. } = &mut b {
            *text = "x".repeat(1024 * 1024 + 1);
        }
        assert!(validate_bundle(&b).is_err());
    }
    #[test]
    fn a_wasm_bundle_that_declares_skills_is_installable() {
        use kanto_contracts::extensions::*;
        let bytes = wat::parse_str(
            r#"(module (memory (export "memory") 1)
            (func (export "kanto_alloc") (param i32) (result i32) i32.const 1024)
            (func (export "kanto_free") (param i32 i32))
            (func (export "echo") (param i32 i32) (result i64) i64.const 0))"#,
        )
        .unwrap();
        let bundle = ExtensionBundle::Wasm {
            manifest: ExtensionManifest {
                id: "with-skills".into(),
                name: "With skills".into(),
                version: "1".into(),
                description: Some("x".repeat(5 * 1024 * 1024)),
                author: None,
                capabilities: ExtensionCapabilities {
                    skills: true,
                    ..Default::default()
                },
                wasm: vec![WasmModule {
                    id: "main".into(),
                    path: "main.wasm".into(),
                    abi: "kanto:json-v0".into(),
                    permissions: Default::default(),
                }],
                contributes: Default::default(),
            },
            modules: vec![ModuleBytes {
                id: "main".into(),
                bytes,
            }],
        };
        validate_bundle(&bundle).unwrap();
        if let ExtensionBundle::Wasm { manifest, .. } = bundle {
            let summary = InstalledExtensionSummary::from(manifest);
            assert_eq!(summary.id, "with-skills");
            assert!(serde_json::to_vec(&summary).unwrap().len() < 1024);
        }
    }
}
