//! Portable normal backup verification.
//! This is integrity checking, not crypto custody or a protected backup.
use super::Failure;
use kanto_contracts::data_maintenance::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

fn exclusions() -> Vec<String> {
    ["Credentials, passwords, session tokens, paired-device secrets and private provider replay are excluded.",
     "Drafts, Saved/blob bytes, live uploads, work/run snapshots and filesystem grants are not exported.",
     "Transcripts contain visible user/assistant text only, not tools, attachments or provider continuation.",
     "Agent exports exclude identity, avatars, tails, role enablement, defaults and execution authority."].into_iter().map(str::to_owned).collect()
}
fn bounded_json(value: &impl serde::Serialize) -> anyhow::Result<Vec<u8>> {
    struct Buffer(Vec<u8>);
    impl std::io::Write for Buffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if bytes.len() > MAX_BACKUP_BYTES.saturating_sub(self.0.len()) {
                return Err(std::io::Error::other("Backup exceeds bounds."));
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut buffer = Buffer(Vec::new());
    serde_json::to_writer(&mut buffer, value).map_err(|_| Failure::Bounds)?;
    Ok(buffer.0)
}
fn digest(value: &PortableBackup) -> anyhow::Result<String> {
    let bytes = bounded_json(&(
        value.format_version,
        value.exported_at,
        &value.data,
        &value.exclusions,
    ))?;
    Ok(data_encoding::HEXLOWER.encode(&Sha256::digest(&bytes)))
}
pub(crate) fn seal(data: PortableData, exported_at: i64) -> anyhow::Result<PortableBackup> {
    let mut result = PortableBackup {
        format_version: 1,
        exported_at,
        data,
        sha256: String::new(),
        exclusions: exclusions(),
    };
    result.sha256 = digest(&result)?;
    verify(&result)?;
    Ok(result)
}
pub(crate) fn verify(value: &PortableBackup) -> anyhow::Result<()> {
    anyhow::ensure!(
        value.format_version == 1 && value.exported_at >= 0 && value.exclusions == exclusions(),
        Failure::Invalid
    );
    anyhow::ensure!(
        bounded_json(value)?.len() <= MAX_BACKUP_BYTES,
        Failure::Bounds
    );
    anyhow::ensure!(value.sha256 == digest(value)?, Failure::Verification);
    let mut ids = BTreeSet::new();
    match &value.data {
        PortableData::AgentProfiles(agents) => {
            anyhow::ensure!(!agents.is_empty() && agents.len() <= 128, Failure::Bounds);
            for a in agents {
                anyhow::ensure!(
                    !a.id.is_empty()
                        && a.id.len() <= 256
                        && !a.id.chars().any(char::is_control)
                        && ids.insert(a.id.clone())
                        && !a.name.trim().is_empty()
                        && a.name.len() <= 512
                        && a.description.len() <= 8192
                        && a.instructions.len() <= 256 * 1024
                        && a.provider.len() <= 256
                        && a.model.len() <= 512
                        && a.thinking_variant.len() <= 64,
                    Failure::Invalid
                );
            }
        }
        PortableData::Transcripts(chats) => {
            anyhow::ensure!(
                !chats.is_empty() && chats.len() <= MAX_BACKUP_CHATS,
                Failure::Bounds
            );
            let mut total = 0;
            for c in chats {
                anyhow::ensure!(
                    c.source_id > 0
                        && ids.insert(c.source_id.to_string())
                        && !c.title.is_empty()
                        && c.title.len() <= 8192,
                    Failure::Invalid
                );
                total += c.messages.len();
                for m in &c.messages {
                    anyhow::ensure!(
                        m.text.len() <= 1024 * 1024
                            && !m.created_at.is_empty()
                            && m.created_at.len() <= 128,
                        Failure::Bounds
                    );
                }
            }
            anyhow::ensure!(total <= MAX_BACKUP_MESSAGES, Failure::Bounds);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn integrity_rejects_modified_body_and_preserves_newlines() {
        let mut bundle = seal(
            PortableData::Transcripts(vec![PortableChat {
                source_id: 1,
                title: "kept".into(),
                messages: vec![PortableMessage {
                    role: PortableRole::User,
                    text: "\r\n日本語 e\u{301}\n".into(),
                    created_at: "now".into(),
                }],
            }]),
            1,
        )
        .unwrap();
        verify(&bundle).unwrap();
        if let PortableData::Transcripts(chats) = &mut bundle.data {
            chats[0].messages[0].text.push('x');
        }
        assert!(verify(&bundle).is_err());
    }
}
