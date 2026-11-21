//! Allocate the exact non-destructive import in preview; recheck it in the
//! writer instead of choosing a different identity/name at apply time.
use super::Failure;
use crate::storage::db::{
    queries::{configuration, data_maintenance::transfer},
    Transaction,
};
use kanto_contracts::data_maintenance::{
    ImportCollision, ImportItemKey, ImportItemKind, PortableData,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct CopyTarget {
    pub(super) name: String,
    pub(super) agent_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(super) configuration_revision: Option<i64>,
    pub(super) copies: BTreeMap<u16, CopyTarget>,
}

fn normalized(name: &str) -> String {
    name.trim_matches(' ').to_ascii_lowercase()
}

fn copy_name(name: &str, suffix: &str, max: usize) -> String {
    let mut len = name.len().min(max - suffix.len());
    while !name.is_char_boundary(len) {
        len -= 1;
    }
    format!("{}{}", name[..len].trim_end(), suffix)
}

impl Plan {
    pub(super) async fn allocate(
        tx: &mut Transaction<'_>,
        owner: &str,
        preview_id: &str,
        data: &PortableData,
    ) -> anyhow::Result<Self> {
        let (revision, ids, names, items, limit) = match data {
            PortableData::AgentProfiles(agents) => {
                let config = configuration::load_configuration_in(tx).await?;
                (
                    Some(config.revision),
                    config.agents.iter().map(|a| a.id.clone()).collect(),
                    config.agents.iter().map(|a| normalized(&a.name)).collect(),
                    agents
                        .iter()
                        .map(|a| (a.id.clone(), a.name.as_str()))
                        .collect::<Vec<_>>(),
                    512,
                )
            }
            PortableData::Transcripts(chats) => {
                let (ids, names) = transfer::transcript_conflicts(tx, owner, chats, &[]).await?;
                (
                    None,
                    ids,
                    names,
                    chats
                        .iter()
                        .map(|c| (c.source_id.to_string(), c.title.as_str()))
                        .collect(),
                    8192,
                )
            }
        };
        let reserve_names: BTreeSet<_> = items.iter().map(|(_, n)| normalized(n)).collect();
        let reserve_ids: BTreeSet<_> = items.iter().map(|(id, _)| id.as_str()).collect();
        let mut seen = names;
        let mut copies = BTreeMap::new();
        for (position, (id, name)) in items.iter().enumerate() {
            if !ids.contains(id) && seen.insert(normalized(name)) {
                continue;
            }
            let identity = format!("import-{preview_id}-{position}");
            let suffix = format!(
                " (copy {}-{position})",
                preview_id.get(..8).unwrap_or(preview_id)
            );
            let target = copy_name(name, &suffix, limit);
            anyhow::ensure!(
                !reserve_names.contains(&normalized(&target)) && seen.insert(normalized(&target)),
                Failure::Conflict
            );
            let agent_id = if revision.is_some() {
                anyhow::ensure!(
                    !ids.contains(&identity) && !reserve_ids.contains(identity.as_str()),
                    Failure::Conflict
                );
                Some(identity)
            } else {
                None
            };
            copies.insert(
                u16::try_from(position)?,
                CopyTarget {
                    name: target,
                    agent_id,
                },
            );
        }
        if let PortableData::Transcripts(chats) = data {
            if !copies.is_empty() {
                let titles = copies.values().map(|c| c.name.clone()).collect::<Vec<_>>();
                let (_, existing) =
                    transfer::transcript_conflicts(tx, owner, chats, &titles).await?;
                anyhow::ensure!(
                    titles
                        .iter()
                        .all(|name| !existing.contains(&normalized(name))),
                    Failure::Conflict
                );
            }
        }
        Ok(Self {
            configuration_revision: revision,
            copies,
        })
    }

    pub(super) async fn recheck(
        &self,
        tx: &mut Transaction<'_>,
        owner: &str,
        preview_id: &str,
        data: &PortableData,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            *self == Self::allocate(tx, owner, preview_id, data).await?,
            Failure::Conflict
        );
        Ok(())
    }

    pub(super) fn collisions(
        &self,
        id: &str,
        revision: i64,
        data: &PortableData,
    ) -> Vec<ImportCollision> {
        self.copies
            .iter()
            .map(|(&position, copy)| {
                let (kind, name) = match data {
                    PortableData::AgentProfiles(items) => (
                        ImportItemKind::AgentProfile,
                        &items[usize::from(position)].name,
                    ),
                    PortableData::Transcripts(items) => (
                        ImportItemKind::Transcript,
                        &items[usize::from(position)].title,
                    ),
                };
                ImportCollision {
                    key: ImportItemKey {
                        preview_id: id.to_owned(),
                        revision,
                        position,
                        kind,
                    },
                    name: name.clone(),
                    copy_name: copy.name.clone(),
                }
            })
            .collect()
    }

    pub(super) fn resolve(
        &self,
        data: &PortableData,
        keep: &BTreeMap<u16, bool>,
    ) -> anyhow::Result<PortableData> {
        anyhow::ensure!(self.copies.keys().eq(keep.keys()), Failure::Conflict);
        Ok(match data {
            PortableData::AgentProfiles(agents) => PortableData::AgentProfiles(
                agents
                    .iter()
                    .cloned()
                    .enumerate()
                    .filter_map(|(i, mut a)| {
                        let Some(choice) = keep.get(&(i as u16)) else {
                            return Some(a);
                        };
                        if !choice {
                            return None;
                        }
                        let target = &self.copies[&(i as u16)];
                        a.id = target.agent_id.clone().expect("agent copy identity");
                        a.name = target.name.clone();
                        Some(a)
                    })
                    .collect(),
            ),
            PortableData::Transcripts(chats) => PortableData::Transcripts(
                chats
                    .iter()
                    .cloned()
                    .enumerate()
                    .filter_map(|(i, mut c)| {
                        let Some(choice) = keep.get(&(i as u16)) else {
                            return Some(c);
                        };
                        if !choice {
                            return None;
                        }
                        c.title = self.copies[&(i as u16)].name.clone();
                        Some(c)
                    })
                    .collect(),
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::data_maintenance::PortableChat;

    #[test]
    fn skip_omits_one_item_and_keep_both_uses_the_previewed_title() {
        let plan = Plan {
            configuration_revision: None,
            copies: BTreeMap::from([(
                0,
                CopyTarget {
                    name: "Chat (copy)".into(),
                    agent_id: None,
                },
            )]),
        };
        let data = PortableData::Transcripts(vec![
            PortableChat {
                source_id: 1,
                title: "Chat".into(),
                messages: vec![],
            },
            PortableChat {
                source_id: 2,
                title: "Other".into(),
                messages: vec![],
            },
        ]);
        let PortableData::Transcripts(skipped) =
            plan.resolve(&data, &BTreeMap::from([(0, false)])).unwrap()
        else {
            panic!("expected transcripts");
        };
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].title, "Other");
        let PortableData::Transcripts(kept) =
            plan.resolve(&data, &BTreeMap::from([(0, true)])).unwrap()
        else {
            panic!("expected transcripts");
        };
        assert_eq!(kept[0].title, "Chat (copy)");
        assert!(plan.resolve(&data, &BTreeMap::new()).is_err());
    }
}
