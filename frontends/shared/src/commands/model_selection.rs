//! Bind an explicit frontend selection to public intent. Backend admission still
//! rejects conflicting/unavailable selections and authorizes every concrete route.
use kanto_contracts::{providers::pools::ModelSelection, runs::AgentChatIntent};

pub fn bind(intent: &mut AgentChatIntent, selection: Option<ModelSelection>) {
    if matches!(&selection, Some(ModelSelection::PoolAlias { .. })) {
        // Old direct fields are a display preference, not an additional pin on
        // the newly chosen pool. Never encode aliases as fake provider/model IDs.
        intent.preferred_provider_id = None;
        intent.preferred_model_id = None;
        intent.preferred_account_id = None;
    }
    intent.model_selection = selection;
}

/// Inherited chat/machine choices must not override an explicitly chosen profile.
pub fn apply_defaults(
    intent: &mut AgentChatIntent,
    defaults: Option<&kanto_contracts::conversations::sessions::DefaultRuntimeSelection>,
) {
    let Some(defaults) = defaults.filter(|_| intent.agent_id.is_none()) else {
        return;
    };
    intent.agent_id = Some(defaults.agent_id.clone());
    if intent.model_selection.is_none()
        && intent.preferred_provider_id.is_none()
        && intent.preferred_model_id.is_none()
        && intent.preferred_account_id.is_none()
    {
        if let Some(selection) = &defaults.model_selection {
            bind(intent, Some(selection.clone()));
        } else {
            intent.preferred_provider_id = Some(defaults.provider_id.clone());
            intent.preferred_model_id = Some(defaults.model_id.clone());
        }
    }
    intent.thinking_variant = intent.thinking_variant.or(Some(defaults.thinking_variant));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_profiles_do_not_inherit_global_models_or_reasoning() {
        let defaults = kanto_contracts::conversations::sessions::DefaultRuntimeSelection {
            agent_id: "global".into(),
            provider_id: "global-provider".into(),
            model_id: "global-model".into(),
            thinking_variant: kanto_contracts::providers::ThinkingVariant::High,
            model_selection: Some(ModelSelection::PoolAlias {
                pool_id: "global-pool".into(),
                alias_id: "alias".into(),
                revision: 1,
            }),
        };
        let mut intent: AgentChatIntent = serde_json::from_value(serde_json::json!({
            "access_scope": "read_only", "prompt": "work", "agent_id": "profile"
        }))
        .unwrap();
        apply_defaults(&mut intent, Some(&defaults));
        assert!(intent.model_selection.is_none());
        assert!(intent.preferred_provider_id.is_none());
        assert!(intent.preferred_model_id.is_none());
        assert!(intent.thinking_variant.is_none());
        let direct = ModelSelection::Direct {
            provider_id: "profile-provider".into(),
            account_id: "account-B".into(),
            model_id: "model-B".into(),
            protocol: kanto_contracts::providers::catalog::ModelProtocol::OpenAiResponses,
        };
        bind(&mut intent, Some(direct.clone()));
        apply_defaults(&mut intent, Some(&defaults));
        assert_eq!(intent.model_selection, Some(direct));
        intent.agent_id = None;
        bind(&mut intent, None);
        apply_defaults(&mut intent, Some(&defaults));
        assert_eq!(intent.model_selection, defaults.model_selection);
    }

    #[test]
    fn alias_clears_only_old_direct_pins_without_changing_text_or_authority_choice() {
        let mut intent: AgentChatIntent = serde_json::from_value(serde_json::json!({
            "access_scope": "read_only", "prompt": " Ω\r\n你好\n\n"
        }))
        .unwrap();
        intent.preferred_provider_id = Some("old".into());
        intent.preferred_model_id = Some("old-model".into());
        intent.preferred_account_id = Some("old-account".into());
        let original = intent.clone();
        let selected = ModelSelection::PoolAlias {
            pool_id: "pool".into(),
            alias_id: "alias".into(),
            revision: 9,
        };
        bind(&mut intent, Some(selected.clone()));
        assert_eq!(intent.model_selection, Some(selected));
        assert!(
            intent.preferred_provider_id.is_none()
                && intent.preferred_model_id.is_none()
                && intent.preferred_account_id.is_none()
        );
        assert_eq!(intent.prompt.as_bytes(), original.prompt.as_bytes());
        assert_eq!(intent.access_scope, original.access_scope);
        assert_eq!(intent.attachment_ids, original.attachment_ids);
    }
}
