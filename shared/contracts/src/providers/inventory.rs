//! The static provider inventory: id, label, logo, auth style and catalog shape
//! for every built-in provider. This is shared display/capability data — it lives
//! in contracts because the browser build reads it and the runtime adapters
//! reference it; adapter behaviour (protocol lowering, auth flows, quirks) lives
//! with the adapters.
use crate::providers::catalog::ModelProtocol;
use crate::providers::metadata::{
    single_method, AuthType, ConnectionMethod, MethodSupport, ModelCatalog, OAuthFlowSupport,
    Provider, Region,
};

// A company with one way to connect: its method comes from the auth and catalog.
macro_rules! provider {
    (id: $id:expr, label: $label:expr, logo_svg: $logo:expr, auth: $auth:expr, requires_credential: $required:expr, catalog: $catalog:expr $(,)?) => {
        Provider {
            id: $id,
            label: $label,
            logo_svg: $logo,
            requires_credential: $required,
            methods: &[single_method($auth, $catalog)],
        }
    };
}

pub static COMMAND_CODE: Provider = provider! {
    id: "command_code",
    label: "Command Code",
    logo_svg: include_str!("assets/command_code.svg"),
    auth: AuthType::ApiKey {
        placeholder: "Command Code API key",
        key_url: None,
    },
    requires_credential: true,
    catalog: ModelCatalog::Routed {
        models_endpoint: "https://api.commandcode.ai/provider/v1/models",
        base_url: "https://api.commandcode.ai/provider/v1",
    },
};
pub static OPENCODE_FREE: Provider = provider! {
    id: "opencode-free",
    label: "OpenCode Free",
    logo_svg: include_str!("assets/opencode.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://opencode.ai/auth"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAiIdSuffix {
        models_endpoint: "https://opencode.ai/zen/v1/models",
        inference_endpoint: "https://opencode.ai/zen/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
        suffix: "-free",
    },
};
pub static OPENCODE_ZEN: Provider = provider! {
    id: "opencode-zen",
    label: "OpenCode Zen",
    logo_svg: include_str!("assets/opencode.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://opencode.ai/auth"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://opencode.ai/zen/v1/models",
        inference_endpoint: "https://opencode.ai/zen/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static OPENCODE_GO: Provider = provider! {
    id: "opencode-go",
    label: "OpenCode Go",
    logo_svg: include_str!("assets/opencode.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://opencode.ai/auth"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://opencode.ai/zen/go/v1/models",
        inference_endpoint: "https://opencode.ai/zen/go/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static GOOGLE: Provider = Provider {
    id: "google",
    label: "Google Gemini",
    logo_svg: include_str!("assets/google.svg"),
    requires_credential: true,
    methods: &[
        ConnectionMethod {
            id: "api_key",
            label: "API key",
            hint: "Uses your API key",
            support: MethodSupport::Official,
            auth: AuthType::ApiKey {
                placeholder: "AIza...",
                key_url: Some("https://aistudio.google.com/app/apikey"),
            },
            catalog: ModelCatalog::Google {
                models_endpoint: "https://generativelanguage.googleapis.com/v1beta/models",
            },
            regions: &[],
            adapter: "api_key",
        },
        ConnectionMethod {
            id: "vertex",
            label: "Vertex AI",
            hint: "Uses your Google Cloud project",
            support: MethodSupport::Official,
            auth: AuthType::ApiKey {
                placeholder: "Vertex JSON: {access_token, project_id, location}",
                key_url: Some("https://cloud.google.com/docs/authentication/provide-credentials-adc"),
            },
            catalog: ModelCatalog::Adapter,
            regions: &[],
            adapter: "vertex",
        },
        ConnectionMethod {
            id: "gemini_signin",
            label: "Gemini CLI sign-in",
            hint: "Uses your plan through an unofficial sign-in; the account may be blocked.",
            support: MethodSupport::Unofficial { warning: "Google's terms forbid this sign-in in other apps. Accounts have been suspended." },
            auth: AuthType::OAuth {
                provider: "google",
                flows: OAuthFlowSupport::Browser,
            },
            catalog: ModelCatalog::Adapter,
            regions: &[],
            adapter: "gemini_signin",
        },
        ConnectionMethod {
            id: "antigravity_signin",
            label: "Antigravity sign-in",
            hint: "Uses your plan through an unofficial sign-in; the account may be blocked.",
            support: MethodSupport::Unofficial { warning: "Google's terms forbid this sign-in in other apps. Accounts have been suspended." },
            auth: AuthType::OAuth {
                provider: "google",
                flows: OAuthFlowSupport::Browser,
            },
            catalog: ModelCatalog::Adapter,
            regions: &[],
            adapter: "antigravity_signin",
        },
    ],
};
pub static AMAZON_BEDROCK: Provider = provider! {
    id: "amazon_bedrock",
    label: "Amazon Bedrock",
    logo_svg: include_str!("assets/amazon_bedrock.svg"),
    auth: AuthType::ApiKey {
        placeholder: "Bedrock JSON: {api_key, region[, endpoint]}",
        key_url: Some("https://console.aws.amazon.com/bedrock/home#/api-keys"),
    },
    requires_credential: true,
    catalog: ModelCatalog::Adapter,
};
pub static AZURE_OPENAI_RESPONSES: Provider = provider! {
    id: "azure_openai_responses",
    label: "Azure OpenAI Responses",
    logo_svg: include_str!("assets/azure_openai_responses.svg"),
    auth: AuthType::ApiKey {
        placeholder: "Azure JSON: {api_key, endpoint[, models_url, inference_url]}",
        key_url: None,
    },
    requires_credential: true,
    catalog: ModelCatalog::Adapter,
};
pub static CLOUDFLARE_WORKERS_AI: Provider = provider! {
    id: "cloudflare_workers_ai",
    label: "Cloudflare Workers AI",
    logo_svg: include_str!("assets/cloudflare_workers_ai.svg"),
    auth: AuthType::ApiKey {
        placeholder: "Cloudflare JSON: {api_key, account_id}",
        key_url: None,
    },
    requires_credential: true,
    catalog: ModelCatalog::Adapter,
};
pub static GITHUB_COPILOT: Provider = Provider {
    id: "github_copilot",
    label: "GitHub Copilot",
    logo_svg: include_str!("assets/github_copilot.svg"),
    requires_credential: true,
    methods: &[ConnectionMethod {
        id: "signin",
        label: "GitHub sign-in",
        hint: "Uses your plan through an unofficial sign-in; the account may be blocked.",
        support: MethodSupport::Unofficial {
            warning:
                "GitHub has not confirmed this sign-in for other apps. The account may be blocked.",
        },
        auth: AuthType::OAuth {
            provider: "github-copilot",
            flows: OAuthFlowSupport::DeviceCode,
        },
        catalog: ModelCatalog::Adapter,
        regions: &[],
        adapter: "default",
    }],
};
pub static MINIMAX: Provider = Provider {
    id: "minimax",
    label: "MiniMax",
    logo_svg: include_str!("assets/minimax.svg"),
    requires_credential: true,
    methods: &[ConnectionMethod {
        id: "api_key",
        label: "API key",
        hint: "Choose a region.",
        support: MethodSupport::Official,
        auth: AuthType::ApiKey {
            placeholder: "API key",
            key_url: Some("https://platform.minimax.io/"),
        },
        catalog: ModelCatalog::Adapter,
        regions: &[
            Region {
                id: "global",
                label: "Global",
                catalog: ModelCatalog::OpenAi {
                    models_endpoint: "https://api.minimax.io/anthropic/v1/models",
                    inference_endpoint: "https://api.minimax.io/anthropic/v1/messages",
                    protocol: ModelProtocol::AnthropicMessages,
                },
                key_url: Some("https://platform.minimax.io/"),
                models_dev: None,
                usage_url: None,
            },
            Region {
                id: "cn",
                label: "China",
                catalog: ModelCatalog::OpenAi {
                    models_endpoint: "https://api.minimaxi.com/anthropic/v1/models",
                    inference_endpoint: "https://api.minimaxi.com/anthropic/v1/messages",
                    protocol: ModelProtocol::AnthropicMessages,
                },
                key_url: Some("https://platform.minimaxi.com/"),
                models_dev: Some("minimax-cn"),
                usage_url: Some("https://www.minimaxi.com/v1/token_plan/remains"),
            },
        ],
        adapter: "api_key",
    }],
};
pub static MOONSHOTAI: Provider = Provider {
    id: "moonshotai",
    label: "Moonshot AI",
    logo_svg: include_str!("assets/moonshotai.svg"),
    requires_credential: true,
    methods: &[
        ConnectionMethod {
            id: "api_key",
            label: "API key",
            hint: "Choose a region.",
            support: MethodSupport::Official,
            auth: AuthType::ApiKey {
                placeholder: "API key",
                key_url: Some("https://platform.moonshot.ai/console/api-keys"),
            },
            catalog: ModelCatalog::Adapter,
            regions: &[
                Region {
                    id: "global",
                    label: "Global",
                    catalog: ModelCatalog::OpenAi {
                        models_endpoint: "https://api.moonshot.ai/v1/models",
                        inference_endpoint: "https://api.moonshot.ai/v1/chat/completions",
                        protocol: ModelProtocol::OpenAiCompatible,
                    },
                    key_url: Some("https://platform.moonshot.ai/console/api-keys"),
                    models_dev: None,
                    usage_url: Some("https://api.moonshot.ai/v1/users/me/balance"),
                },
                Region {
                    id: "cn",
                    label: "China",
                    catalog: ModelCatalog::OpenAi {
                        models_endpoint: "https://api.moonshot.cn/v1/models",
                        inference_endpoint: "https://api.moonshot.cn/v1/chat/completions",
                        protocol: ModelProtocol::OpenAiCompatible,
                    },
                    key_url: Some("https://platform.moonshot.cn/console/api-keys"),
                    models_dev: Some("moonshotai-cn"),
                    usage_url: Some("https://api.moonshot.cn/v1/users/me/balance"),
                },
            ],
            adapter: "api_key",
        },
        ConnectionMethod {
            id: "kimi_coding",
            label: "Kimi Coding sign-in",
            hint: "Uses your plan through an unofficial sign-in; the account may be blocked.",
            support: MethodSupport::Unofficial { warning: "Kimi asks product integrations to use its pay-as-you-go platform. The account may be blocked." },
            auth: AuthType::OAuth {
                provider: "kimi-coding",
                flows: OAuthFlowSupport::DeviceCode,
            },
            catalog: ModelCatalog::Adapter,
            regions: &[],
            adapter: "kimi_coding",
        },
    ],
};
pub static CUSTOM: Provider = provider! {
    id: "custom",
    label: "Custom Provider",
    logo_svg: include_str!("assets/custom.svg"),
    auth: AuthType::ApiKey {
        placeholder: "Provider JSON: {api_key, models_url, inference_url[, protocol]}",
        key_url: None,
    },
    requires_credential: true,
    catalog: ModelCatalog::Adapter,
};
pub static ALIBABA: Provider = Provider {
    id: "alibaba",
    label: "Alibaba Cloud",
    logo_svg: include_str!("assets/alibaba.svg"),
    requires_credential: true,
    methods: &[
        ConnectionMethod {
            id: "api_key",
            label: "API key",
            hint: "Uses your API key",
            support: MethodSupport::Official,
            auth: AuthType::ApiKey {
                placeholder: "sk-...",
                key_url: Some("https://dashscope.console.aliyun.com/"),
            },
            catalog: ModelCatalog::OpenAi {
                models_endpoint: "https://dashscope-intl.aliyuncs.com/compatible-mode/v1/models",
                inference_endpoint:
                    "https://dashscope-intl.aliyuncs.com/compatible-mode/v1/chat/completions",
                protocol: ModelProtocol::AlibabaChatCompletions,
            },
            regions: &[],
            adapter: "api_key",
        },
        ConnectionMethod {
            id: "coding_plan",
            label: "Coding Plan",
            hint: "For interactive coding tools only.",
            support: MethodSupport::Official,
            auth: AuthType::ApiKey {
                placeholder: "sk-...",
                key_url: Some("https://dashscope.console.aliyun.com/"),
            },
            catalog: ModelCatalog::OpenAi {
                models_endpoint: "https://coding-intl.dashscope.aliyuncs.com/v1/models",
                inference_endpoint: "https://coding-intl.dashscope.aliyuncs.com/v1/chat/completions",
                protocol: ModelProtocol::AlibabaChatCompletions,
            },
            regions: &[],
            adapter: "coding_plan",
        },
        ConnectionMethod {
            id: "qwen_signin",
            label: "Qwen sign-in",
            hint: "Uses your plan through an unofficial sign-in; the account may be blocked.",
            support: MethodSupport::Unofficial { warning: "Qwen has not approved this sign-in for other apps. Its free sign-in tier ended in April 2026." },
            auth: AuthType::OAuth {
                provider: "qwen-oauth",
                flows: OAuthFlowSupport::DeviceCode,
            },
            catalog: ModelCatalog::Adapter,
            regions: &[],
            adapter: "qwen_signin",
        },
        ConnectionMethod {
            id: "token_plan",
            label: "Token Plan",
            hint: "Choose a region. Terms for other apps were not checked.",
            support: MethodSupport::Unofficial { warning: "Alibaba's token plan terms were not checked for other apps. Check them before use." },
            auth: AuthType::ApiKey {
                placeholder: "API key",
                key_url: Some("https://bailian.console.aliyun.com/"),
            },
            catalog: ModelCatalog::Adapter,
            regions: &[
                Region {
                    id: "intl",
                    label: "International",
                    catalog: ModelCatalog::OpenAi {
                        models_endpoint: "https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1/models",
                        inference_endpoint: "https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1/chat/completions",
                        protocol: ModelProtocol::OpenAiCompatible,
                    },
                    key_url: Some("https://bailian.console.aliyun.com/"),
                    models_dev: Some("alibaba-token-plan"),
                    usage_url: None,
                },
                Region {
                    id: "cn",
                    label: "China",
                    catalog: ModelCatalog::OpenAi {
                        models_endpoint:
                            "https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1/models",
                        inference_endpoint:
                            "https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1/chat/completions",
                        protocol: ModelProtocol::OpenAiCompatible,
                    },
                    key_url: Some("https://bailian.console.aliyun.com/"),
                    models_dev: Some("alibaba-token-plan-cn"),
                    usage_url: None,
                },
            ],
            adapter: "token_plan",
        },
    ],
};
pub static ARCEE: Provider = provider! {
    id: "arcee",
    label: "Arcee AI",
    logo_svg: include_str!("assets/arcee.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://arcee.ai/"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://api.arcee.ai/api/v1/models",
        inference_endpoint: "https://api.arcee.ai/api/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static CEREBRAS: Provider = provider! {
    id: "cerebras",
    label: "Cerebras",
    logo_svg: include_str!("assets/cerebras.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://cloud.cerebras.ai/"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://api.cerebras.ai/v1/models",
        inference_endpoint: "https://api.cerebras.ai/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static CLOUDFLARE_AI_GATEWAY: Provider = provider! {
    id: "cloudflare_ai_gateway",
    label: "Cloudflare AI Gateway",
    logo_svg: include_str!("assets/cloudflare_ai_gateway.svg"),
    auth: AuthType::ApiKey {
        placeholder: "Gateway JSON: {api_key, models_url, inference_url[, protocol]}",
        key_url: None,
    },
    requires_credential: true,
    catalog: ModelCatalog::Adapter,
};
pub static DEEPINFRA: Provider = provider! {
    id: "deepinfra",
    label: "DeepInfra",
    logo_svg: include_str!("assets/deepinfra.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://deepinfra.com/dash/api_keys"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://api.deepinfra.com/v1/openai/models",
        inference_endpoint: "https://api.deepinfra.com/v1/openai/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static GMI: Provider = provider! {
    id: "gmi",
    label: "GMI Cloud",
    logo_svg: include_str!("assets/gmi.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://console.gmicloud.ai/"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://api.gmi-serving.com/v1/models",
        inference_endpoint: "https://api.gmi-serving.com/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static KILOCODE: Provider = provider! {
    id: "kilocode",
    label: "Kilo Code",
    logo_svg: include_str!("assets/kilocode.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://kilo.ai/"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://api.kilo.ai/api/gateway/models",
        inference_endpoint: "https://api.kilo.ai/api/gateway/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static META_AI: Provider = provider! {
    id: "meta_ai",
    label: "Meta AI",
    logo_svg: include_str!("assets/meta_ai.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://llama.developer.meta.com/"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://api.llama.com/compat/v1/models",
        inference_endpoint: "https://api.llama.com/compat/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static MISTRAL: Provider = provider! {
    id: "mistral",
    label: "Mistral",
    logo_svg: include_str!("assets/mistral.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://console.mistral.ai/api-keys/"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://api.mistral.ai/v1/models",
        inference_endpoint: "https://api.mistral.ai/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static NOVITA: Provider = provider! {
    id: "novita",
    label: "Novita AI",
    logo_svg: include_str!("assets/novita.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://novita.ai/settings/key-management"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://api.novita.ai/openai/v1/models",
        inference_endpoint: "https://api.novita.ai/openai/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static OLLAMA_CLOUD: Provider = provider! {
    id: "ollama_cloud",
    label: "Ollama Cloud",
    logo_svg: include_str!("assets/ollama_cloud.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://ollama.com/settings/keys"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://ollama.com/v1/models",
        inference_endpoint: "https://ollama.com/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static RADIUS: Provider = provider! {
    id: "radius",
    label: "Radius",
    logo_svg: include_str!("assets/radius.svg"),
    auth: AuthType::ApiKey {
        placeholder: "Radius API key",
        key_url: Some("https://radius.pi.dev"),
    },
    requires_credential: true,
    catalog: ModelCatalog::Adapter,
};
pub static STEPFUN_PLAN: Provider = provider! {
    id: "stepfun_plan",
    label: "StepFun Plan",
    logo_svg: include_str!("assets/stepfun.svg"),
    auth: AuthType::ApiKey {
        placeholder: "Step Plan API key",
        key_url: Some("https://platform.stepfun.ai/"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://api.stepfun.ai/step_plan/v1/models",
        inference_endpoint: "https://api.stepfun.ai/step_plan/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static STEPFUN_PAYG_CN: Provider = provider! {
    id: "stepfun_payg_cn",
    label: "StepFun PAYG CN",
    logo_svg: include_str!("assets/stepfun.svg"),
    auth: AuthType::ApiKey {
        placeholder: "PAYG API key",
        key_url: Some("https://platform.stepfun.com/"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://api.stepfun.com/v1/models",
        inference_endpoint: "https://api.stepfun.com/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static UPSTAGE: Provider = provider! {
    id: "upstage",
    label: "Upstage",
    logo_svg: include_str!("assets/upstage.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://console.upstage.ai/api-keys"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://api.upstage.ai/v1/models",
        inference_endpoint: "https://api.upstage.ai/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static VERCEL_AI_GATEWAY: Provider = provider! {
    id: "vercel_ai_gateway",
    label: "Vercel AI Gateway",
    logo_svg: include_str!("assets/vercel_ai_gateway.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://vercel.com/docs/ai-gateway"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://ai-gateway.vercel.sh/v1/models",
        inference_endpoint: "https://ai-gateway.vercel.sh/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static XIAOMI: Provider = Provider {
    id: "xiaomi",
    label: "Xiaomi MiMo",
    logo_svg: include_str!("assets/xiaomi.svg"),
    requires_credential: true,
    methods: &[
        ConnectionMethod {
            id: "api_key",
            label: "API key",
            hint: "Uses your API key",
            support: MethodSupport::Official,
            auth: AuthType::ApiKey {
                placeholder: "sk-...",
                key_url: Some("https://platform.xiaomimimo.com/"),
            },
            catalog: ModelCatalog::OpenAi {
                models_endpoint: "https://api.xiaomimimo.com/v1/models",
                inference_endpoint: "https://api.xiaomimimo.com/v1/chat/completions",
                protocol: ModelProtocol::OpenAiCompatible,
            },
            regions: &[],
            adapter: "api_key",
        },
        ConnectionMethod {
            id: "token_plan",
            label: "Token Plan",
            hint: "Choose a region. Terms for other apps were not confirmed.",
            support: MethodSupport::Unofficial { warning: "Xiaomi's token plan terms were not confirmed for other apps. Check them before use." },
            auth: AuthType::ApiKey {
                placeholder: "API key",
                key_url: Some("https://platform.xiaomimimo.com/"),
            },
            catalog: ModelCatalog::Adapter,
            regions: &[
                Region {
                    id: "ams",
                    label: "Amsterdam",
                    catalog: ModelCatalog::OpenAi {
                        models_endpoint: "https://token-plan-ams.xiaomimimo.com/v1/models",
                        inference_endpoint: "https://token-plan-ams.xiaomimimo.com/v1/chat/completions",
                        protocol: ModelProtocol::OpenAiCompatible,
                    },
                    key_url: Some("https://platform.xiaomimimo.com/"),
                    models_dev: Some("xiaomi-token-plan-ams"),
                    usage_url: None,
                },
                Region {
                    id: "cn",
                    label: "China",
                    catalog: ModelCatalog::OpenAi {
                        models_endpoint: "https://token-plan-cn.xiaomimimo.com/v1/models",
                        inference_endpoint: "https://token-plan-cn.xiaomimimo.com/v1/chat/completions",
                        protocol: ModelProtocol::OpenAiCompatible,
                    },
                    key_url: Some("https://platform.xiaomimimo.com/"),
                    models_dev: Some("xiaomi-token-plan-cn"),
                    usage_url: None,
                },
                Region {
                    id: "sgp",
                    label: "Singapore",
                    catalog: ModelCatalog::OpenAi {
                        models_endpoint: "https://token-plan-sgp.xiaomimimo.com/v1/models",
                        inference_endpoint: "https://token-plan-sgp.xiaomimimo.com/v1/chat/completions",
                        protocol: ModelProtocol::OpenAiCompatible,
                    },
                    key_url: Some("https://platform.xiaomimimo.com/"),
                    models_dev: Some("xiaomi-token-plan-sgp"),
                    usage_url: None,
                },
            ],
            adapter: "token_plan",
        },
    ],
};
pub static ZAI: Provider = Provider {
    id: "zai",
    label: "Z.AI",
    logo_svg: include_str!("assets/zai.svg"),
    requires_credential: true,
    methods: &[
        ConnectionMethod {
            id: "api_key",
            label: "API key",
            hint: "Uses your API key",
            support: MethodSupport::Official,
            auth: AuthType::ApiKey {
                placeholder: "sk-...",
                key_url: Some("https://open.bigmodel.cn/usercenter/proj-mgmt/apikeys"),
            },
            catalog: ModelCatalog::OpenAi {
                models_endpoint: "https://api.z.ai/api/paas/v4/models",
                inference_endpoint: "https://api.z.ai/api/paas/v4/chat/completions",
                protocol: ModelProtocol::OpenAiCompatible,
            },
            regions: &[],
            adapter: "api_key",
        },
        ConnectionMethod {
            id: "coding_plan",
            label: "Coding Plan",
            hint: "Works only in Z.ai's supported tools.",
            support: MethodSupport::Unofficial { warning: "Z.ai's coding plan works only in its supported tools. Kanto is not one of them." },
            auth: AuthType::ApiKey {
                placeholder: "API key",
                key_url: Some("https://z.ai/manage-apikey/apikey-list"),
            },
            catalog: ModelCatalog::Adapter,
            regions: &[
                Region {
                    id: "global",
                    label: "Global",
                    catalog: ModelCatalog::OpenAi {
                        models_endpoint: "https://api.z.ai/api/coding/paas/v4/models",
                        inference_endpoint: "https://api.z.ai/api/coding/paas/v4/chat/completions",
                        protocol: ModelProtocol::OpenAiCompatible,
                    },
                    key_url: Some("https://z.ai/manage-apikey/apikey-list"),
                    models_dev: Some("zai-coding-plan"),
                    usage_url: Some("https://api.z.ai/api/monitor/usage/quota/limit"),
                },
                Region {
                    id: "cn",
                    label: "China",
                    catalog: ModelCatalog::OpenAi {
                        models_endpoint: "https://open.bigmodel.cn/api/coding/paas/v4/models",
                        inference_endpoint: "https://open.bigmodel.cn/api/coding/paas/v4/chat/completions",
                        protocol: ModelProtocol::OpenAiCompatible,
                    },
                    key_url: Some("https://open.bigmodel.cn/usercenter/proj-mgmt/apikeys"),
                    models_dev: None,
                    usage_url: Some("https://open.bigmodel.cn/api/monitor/usage/quota/limit"),
                },
            ],
            adapter: "coding_plan",
        },
    ],
};
pub static OPENAI: Provider = Provider {
    id: "openai",
    label: "OpenAI",
    logo_svg: include_str!("assets/openai.svg"),
    requires_credential: true,
    methods: &[
        ConnectionMethod {
            id: "api_key",
            label: "API key",
            hint: "Uses your API key",
            support: MethodSupport::Official,
            auth: AuthType::ApiKey {
                placeholder: "sk-...",
                key_url: Some("https://platform.openai.com/api-keys"),
            },
            catalog: ModelCatalog::OpenAi {
                models_endpoint: "https://api.openai.com/v1/models",
                inference_endpoint: "https://api.openai.com/v1/responses",
                protocol: ModelProtocol::OpenAiResponses,
            },
            regions: &[],
            adapter: "api_key",
        },
        ConnectionMethod {
            id: "codex_signin",
            label: "Codex sign-in",
            hint: "Uses your plan through an unofficial sign-in; the account may be blocked.",
            support: MethodSupport::Unofficial { warning: "Codex's own sign-in is not approved for other apps. The account may be blocked." },
            auth: AuthType::OAuth {
                provider: "openai-codex",
                flows: OAuthFlowSupport::BrowserAndDeviceCode,
            },
            catalog: ModelCatalog::Adapter,
            regions: &[],
            adapter: "codex_signin",
        },
    ],
};
pub static CLAUDE: Provider = Provider {
    id: "claude",
    label: "Claude",
    logo_svg: include_str!("assets/anthropic_subscription.svg"),
    requires_credential: true,
    methods: &[
        ConnectionMethod {
            id: "claude_code",
            label: "Claude Code (default)",
            hint: "Uses your Claude sign-in",
            support: MethodSupport::Official,
            auth: AuthType::OAuth {
                provider: "anthropic",
                flows: OAuthFlowSupport::Browser,
            },
            catalog: ModelCatalog::Adapter,
            regions: &[],
            adapter: "claude_code",
        },
        ConnectionMethod {
            id: "agent_sdk",
            label: "Claude Agent SDK",
            hint: "Uses your Claude sign-in",
            support: MethodSupport::Official,
            auth: AuthType::OAuth {
                provider: "anthropic",
                flows: OAuthFlowSupport::Browser,
            },
            catalog: ModelCatalog::Adapter,
            regions: &[],
            adapter: "agent_sdk",
        },
        ConnectionMethod {
            id: "direct",
            label: "Direct",
            hint: "Faster, but may break Anthropic's terms",
            support: MethodSupport::Unofficial {
                warning: "This uses your Claude sign-in directly. Anthropic has not approved it for other apps, and the account may be blocked.",
            },
            auth: AuthType::OAuth {
                provider: "anthropic",
                flows: OAuthFlowSupport::Browser,
            },
            catalog: ModelCatalog::Adapter,
            regions: &[],
            adapter: "direct",
        },
        ConnectionMethod {
            id: "api_key",
            label: "API key",
            hint: "Uses the Anthropic Messages API",
            support: MethodSupport::Official,
            auth: AuthType::ApiKey {
                placeholder: "sk-ant-...",
                key_url: Some("https://console.anthropic.com/settings/keys"),
            },
            catalog: ModelCatalog::OpenAi {
                models_endpoint: "https://api.anthropic.com/v1/models",
                inference_endpoint: "https://api.anthropic.com/v1/messages",
                protocol: ModelProtocol::AnthropicMessages,
            },
            regions: &[],
            adapter: "api_key",
        },
    ],
};
pub static DEEPSEEK: Provider = provider! {
    id: "deepseek",
    label: "DeepSeek",
    logo_svg: include_str!("assets/deepseek.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://platform.deepseek.com/api_keys"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://api.deepseek.com/v1/models",
        inference_endpoint: "https://api.deepseek.com/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static OPENROUTER: Provider = provider! {
    id: "openrouter",
    label: "OpenRouter",
    logo_svg: include_str!("assets/openrouter.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://openrouter.ai/keys"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://openrouter.ai/api/v1/models/user",
        inference_endpoint: "https://openrouter.ai/api/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static FIREWORKS: Provider = provider! {
    id: "fireworks",
    label: "Fireworks AI",
    logo_svg: include_str!("assets/fireworks.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://fireworks.ai/account/api-keys"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://api.fireworks.ai/inference/v1/models",
        inference_endpoint: "https://api.fireworks.ai/inference/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static GROQ: Provider = provider! {
    id: "groq",
    label: "Groq",
    logo_svg: include_str!("assets/groq.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://console.groq.com/keys"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://api.groq.com/openai/v1/models",
        inference_endpoint: "https://api.groq.com/openai/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static TOGETHER: Provider = provider! {
    id: "together",
    label: "Together AI",
    logo_svg: include_str!("assets/together.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://api.together.ai/settings/api-keys"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://api.together.xyz/v1/models",
        inference_endpoint: "https://api.together.xyz/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static HUGGINGFACE: Provider = provider! {
    id: "huggingface",
    label: "Hugging Face",
    logo_svg: include_str!("assets/huggingface.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://huggingface.co/settings/tokens"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://router.huggingface.co/v1/models",
        inference_endpoint: "https://router.huggingface.co/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static NVIDIA: Provider = provider! {
    id: "nvidia",
    label: "NVIDIA",
    logo_svg: include_str!("assets/nvidia.svg"),
    auth: AuthType::ApiKey {
        placeholder: "sk-...",
        key_url: Some("https://build.nvidia.com/"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://integrate.api.nvidia.com/v1/models",
        inference_endpoint: "https://integrate.api.nvidia.com/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
pub static XAI: Provider = Provider {
    id: "xai",
    label: "xAI",
    logo_svg: include_str!("assets/xai.svg"),
    requires_credential: true,
    methods: &[
        ConnectionMethod {
            id: "api_key",
            label: "API key",
            hint: "Uses your API key",
            support: MethodSupport::Official,
            auth: AuthType::ApiKey {
                placeholder: "sk-...",
                key_url: Some("https://console.x.ai/"),
            },
            catalog: ModelCatalog::OpenAi {
                models_endpoint: "https://api.x.ai/v1/models",
                inference_endpoint: "https://api.x.ai/v1/responses",
                protocol: ModelProtocol::OpenAiResponses,
            },
            regions: &[],
            adapter: "api_key",
        },
        ConnectionMethod {
            id: "subscription",
            label: "Grok subscription",
            hint: "Uses your plan through an unofficial sign-in; the account may be blocked.",
            support: MethodSupport::Unofficial {
                warning:
                    "xAI approves plan use only in the tools it names. Kanto is not one of them.",
            },
            auth: AuthType::OAuth {
                provider: "xai",
                flows: OAuthFlowSupport::DeviceCode,
            },
            catalog: ModelCatalog::Adapter,
            regions: &[],
            adapter: "subscription",
        },
    ],
};
/// Every built-in provider in registry order.
pub static PROVIDERS: &[&Provider] = &[
    &COMMAND_CODE,
    &OPENCODE_FREE,
    &OPENCODE_ZEN,
    &OPENCODE_GO,
    &GOOGLE,
    &AMAZON_BEDROCK,
    &AZURE_OPENAI_RESPONSES,
    &CLOUDFLARE_WORKERS_AI,
    &GITHUB_COPILOT,
    &MINIMAX,
    &MOONSHOTAI,
    &CUSTOM,
    &ALIBABA,
    &ARCEE,
    &CEREBRAS,
    &CLOUDFLARE_AI_GATEWAY,
    &DEEPINFRA,
    &GMI,
    &KILOCODE,
    &META_AI,
    &MISTRAL,
    &NOVITA,
    &OLLAMA_CLOUD,
    &RADIUS,
    &STEPFUN_PLAN,
    &STEPFUN_PAYG_CN,
    &UPSTAGE,
    &VERCEL_AI_GATEWAY,
    &XIAOMI,
    &ZAI,
    &OPENAI,
    &CLAUDE,
    &DEEPSEEK,
    &OPENROUTER,
    &FIREWORKS,
    &GROQ,
    &TOGETHER,
    &HUGGINGFACE,
    &NVIDIA,
    &XAI,
];

pub fn all_providers() -> Vec<&'static Provider> {
    PROVIDERS.to_vec()
}

pub fn find_provider(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().copied().find(|provider| provider.id == id)
}

pub fn default_provider() -> &'static Provider {
    find_provider("opencode-zen").expect("OpenCode Zen provider must be registered")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::accounts::OAuthFlow;
    use crate::providers::metadata::{MethodSupport, UNKNOWN_PROVIDER_LOGO_SVG};

    /// Ids merged into a company or removed. They must not resolve: no aliases.
    const REMOVED_IDS: &[&str] = &[
        "openai_codex",
        "gemini_subscription",
        "google_vertex",
        "antigravity_subscription",
        "xai_subscription",
        "qwen_subscription",
        "qwen_token_plan",
        "qwen_token_plan_cn",
        "alibaba_coding_plan",
        "xiaomi_token_plan_ams",
        "xiaomi_token_plan_cn",
        "xiaomi_token_plan_sgp",
        "zai_coding",
        "zai_coding_cn",
        "moonshotai_cn",
        "kimi_coding",
        "minimax_cn",
        "copilot_acp",
    ];

    /// Companies whose default method cannot be Official yet. GitHub's Copilot
    /// terms could not be read, so its only method stays Unofficial. Remove the
    /// entry once the terms are checked.
    const UNVERIFIED_DEFAULT: &[&str] = &["github_copilot"];

    fn assert_safe_provider_svg(label: &str, svg: &str) {
        let svg = svg.trim();
        let lower = svg.to_ascii_lowercase();
        assert!(svg.starts_with("<svg"), "{label} has no SVG root");
        assert!(svg.ends_with("</svg>"), "{label} has no closing SVG root");
        assert!(svg.contains("currentColor"), "{label} is not themeable");

        let view_box = svg
            .split_once("viewBox=\"")
            .and_then(|(_, value)| value.split_once('"'))
            .map(|(value, _)| value)
            .unwrap_or_else(|| panic!("{label} has no viewBox"));
        let values = view_box
            .split_ascii_whitespace()
            .map(str::parse::<f64>)
            .collect::<Result<Vec<_>, _>>()
            .unwrap_or_else(|_| panic!("{label} has an invalid viewBox"));
        assert_eq!(values.len(), 4, "{label} has an invalid viewBox");
        assert!(
            values[2] > 0.0 && values[3] > 0.0,
            "{label} has an empty viewBox"
        );

        for forbidden in ["<script", "<text", "<foreignobject", "href=", "url("] {
            assert!(!lower.contains(forbidden), "{label} contains {forbidden}");
        }
        for tag in lower
            .split('<')
            .skip(1)
            .filter_map(|value| value.split_once('>').map(|v| v.0))
        {
            for attribute in tag.split_ascii_whitespace().skip(1) {
                let name = attribute.split('=').next().unwrap_or_default();
                assert!(!name.starts_with("on"), "{label} contains an event handler");
            }
        }
    }

    #[test]
    fn removed_provider_ids_do_not_resolve() {
        for id in REMOVED_IDS {
            assert!(find_provider(id).is_none(), "{id} must not resolve");
        }
        assert_eq!(
            all_providers()
                .iter()
                .filter(|provider| provider.id == "github_copilot")
                .count(),
            1
        );
    }

    #[test]
    fn default_method_is_official_except_documented_exceptions() {
        for provider in PROVIDERS {
            let default = provider.default_method();
            if UNVERIFIED_DEFAULT.contains(&provider.id) {
                assert!(!default.is_official(), "{} exception is stale", provider.id);
            } else {
                assert!(
                    default.is_official(),
                    "{} default method must be Official",
                    provider.id
                );
            }
        }
    }

    #[test]
    fn method_ids_are_unique_and_unofficial_methods_warn() {
        for provider in PROVIDERS {
            let mut ids = std::collections::BTreeSet::new();
            for method in provider.methods {
                assert!(
                    ids.insert(method.id),
                    "{} repeats {}",
                    provider.id,
                    method.id
                );
                if let MethodSupport::Unofficial { warning } = method.support {
                    assert!(
                        !warning.trim().is_empty(),
                        "{}/{} needs a warning",
                        provider.id,
                        method.id
                    );
                }
            }
        }
    }

    #[test]
    fn every_provider_owns_a_safe_themeable_logo() {
        let providers = PROVIDERS;
        assert_eq!(providers.len(), 40);
        let mut ids = std::collections::BTreeSet::new();

        for provider in providers {
            assert!(
                ids.insert(provider.id),
                "duplicate provider id {}",
                provider.id
            );
            assert_safe_provider_svg(provider.id, provider.logo_svg);
            let root = provider.logo_svg.split_once('>').unwrap().0;
            if provider.id == "custom" {
                assert!(root.contains("fill=\"none\""));
                assert!(provider.logo_svg.contains("stroke=\"currentColor\""));
                assert_eq!(provider.logo_svg, include_str!("assets/custom.svg"));
            } else {
                assert!(
                    root.contains("fill=\"currentColor\""),
                    "{} must use the filled provider-mark CSS path",
                    provider.id
                );
            }
        }

        assert_safe_provider_svg("unknown provider fallback", UNKNOWN_PROVIDER_LOGO_SVG);
        assert!(UNKNOWN_PROVIDER_LOGO_SVG
            .split_once('>')
            .unwrap()
            .0
            .contains("fill=\"none\""));
    }

    #[test]
    fn commonly_confused_provider_logos_remain_distinct() {
        for (left, right) in [
            ("openai", "opencode-free"),
            ("google", "alibaba"),
            ("zai", "moonshotai"),
            ("gmi", "radius"),
        ] {
            assert_ne!(
                find_provider(left).unwrap().logo_svg,
                find_provider(right).unwrap().logo_svg,
                "{left} and {right} must not share a mark"
            );
        }
    }

    #[test]
    fn provider_specs_only_describe_remote_catalog_sources() {
        assert!(PROVIDERS.len() > 35);
        for provider in PROVIDERS {
            for method in provider.methods {
                let catalogs = std::iter::once(method.catalog)
                    .filter(|_| method.regions.is_empty())
                    .chain(method.regions.iter().map(|region| region.catalog));
                for catalog in catalogs {
                    match catalog {
                        ModelCatalog::OpenAi {
                            models_endpoint, ..
                        }
                        | ModelCatalog::OpenAiIdSuffix {
                            models_endpoint, ..
                        }
                        | ModelCatalog::Google { models_endpoint } => {
                            assert!(models_endpoint.starts_with("https://"));
                        }
                        ModelCatalog::Routed {
                            models_endpoint, ..
                        } => {
                            assert!(models_endpoint.starts_with("https://"));
                        }
                        ModelCatalog::Adapter => {}
                    }
                }
            }
        }
    }

    #[test]
    fn registers_zen_and_go_as_distinct_remote_catalogs() {
        let zen = find_provider("opencode-zen").expect("Zen adapter");
        let go = find_provider("opencode-go").expect("Go adapter");
        assert_ne!(zen.id, go.id);
        assert_ne!(zen.default_method().catalog, go.default_method().catalog);
    }

    #[test]
    fn regions_pick_their_own_catalog() {
        let token = find_provider("xiaomi")
            .unwrap()
            .method("token_plan")
            .unwrap();
        assert!(
            token.catalog_for("").is_none(),
            "a regional method needs a region"
        );
        assert!(token.catalog_for("missing").is_none());
        assert!(matches!(
            token.catalog_for("cn"),
            Some(ModelCatalog::OpenAi { models_endpoint, .. })
                if models_endpoint == "https://token-plan-cn.xiaomimimo.com/v1/models"
        ));
        let openai = find_provider("openai").unwrap().default_method();
        assert!(openai.catalog_for("").is_some());
        assert!(
            openai.catalog_for("cn").is_none(),
            "a single-region method has no region ids"
        );
    }

    #[test]
    fn sign_in_methods_declare_their_flows() {
        for provider in PROVIDERS {
            for method in provider.methods {
                if matches!(method.auth, AuthType::OAuth { .. }) {
                    assert!(
                        !method.auth.oauth_flows().is_empty(),
                        "{}/{}",
                        provider.id,
                        method.id
                    );
                }
            }
        }
        let codex = find_provider("openai")
            .unwrap()
            .method("codex_signin")
            .unwrap();
        assert!(codex.auth.supports_oauth_flow(OAuthFlow::Browser));
        assert!(codex.auth.supports_oauth_flow(OAuthFlow::DeviceCode));
    }

    /// No built-in provider is exempt from storing a credential. Claude signs in
    /// through Kanto for every connection method. Flipping an entry to false is a
    /// product decision: it must be deliberate, and the api-side consistency test
    /// then proves the adapter agrees.
    #[test]
    fn every_provider_stores_a_sign_in() {
        let exempt: Vec<&str> = PROVIDERS
            .iter()
            .filter(|provider| !provider.requires_credential)
            .map(|provider| provider.id)
            .collect();
        assert!(
            exempt.is_empty(),
            "{exempt:?} signs in without a stored credential"
        );
    }

    #[test]
    fn registry_lookup_returns_the_same_static_entry() {
        for provider in PROVIDERS {
            let found = find_provider(provider.id).expect("registered provider must be found");
            assert!(
                std::ptr::eq(found, *provider),
                "{} lookup diverged",
                provider.id
            );
        }
        assert!(find_provider("missing-provider").is_none());
        assert_eq!(default_provider().id, "opencode-zen");
    }

    #[test]
    fn companies_list_their_methods_in_order() {
        let ids = |id: &str| -> Vec<&'static str> {
            find_provider(id)
                .unwrap()
                .methods
                .iter()
                .map(|method| method.id)
                .collect()
        };
        assert_eq!(
            ids("google"),
            ["api_key", "vertex", "gemini_signin", "antigravity_signin"]
        );
        assert_eq!(ids("openai"), ["api_key", "codex_signin"]);
        assert_eq!(
            ids("alibaba"),
            ["api_key", "coding_plan", "qwen_signin", "token_plan"]
        );
        assert_eq!(ids("xiaomi"), ["api_key", "token_plan"]);
        assert!(find_provider("google").unwrap().method("").is_some());
        assert!(find_provider("google").unwrap().method("unknown").is_none());
    }
}
