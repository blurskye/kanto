use crate::providers::catalog::ModelProtocol;
use crate::providers::metadata::{AuthType, ModelCatalog, Provider};

pub static OPENKODO: Provider = provider! {
    id: "openkodo",
    label: "OpenKodo",
    logo_svg: include_str!("../assets/openkodo.svg"),
    auth: AuthType::ApiKey {
        placeholder: "ok_live_...",
        key_url: Some("https://openkodo.ai/dashboard/keys"),
    },
    requires_credential: true,
    catalog: ModelCatalog::OpenAi {
        models_endpoint: "https://api.openkodo.ai/v1/models",
        inference_endpoint: "https://api.openkodo.ai/v1/chat/completions",
        protocol: ModelProtocol::OpenAiCompatible,
    },
};
