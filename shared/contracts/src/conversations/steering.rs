use serde::{Deserialize, Serialize};

/// Send a message to the current run without starting a second run.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SteerChat {
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<String>,
    pub client_id: String,
}

impl SteerChat {
    pub fn valid(&self) -> bool {
        self.text.len() <= 8192
            && (!self.text.trim().is_empty() || !self.attachments.is_empty())
            && (1..=128).contains(&self.client_id.len())
            && self
                .client_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            && self.attachments.len() <= 32
            && self
                .attachments
                .iter()
                .all(|id| !id.is_empty() && id.len() <= 80)
            && self
                .attachments
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                == self.attachments.len()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatSteerConflict {
    NoActiveRun,
}
