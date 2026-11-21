//! Dashboard rows retain the connection that supplied them.
#[cfg(test)]
mod tests;
use crate::session::Session;
use futures_util::future::join_all;
use kanto_client::{
    bots::BotConnection,
    configuration::ConfigurationConnection,
    connection::{RunSubmissionConnection, RuntimeConnection},
    conversations::ConversationConnection,
    machines_client,
    runs::RunHistoryConnection,
    schedules::SchedulesConnection,
};
use kanto_contracts::{
    runs::{
        history::{RunListRequest, RunRecord},
        questions::PendingQuestion,
        workers::Worker,
    },
    schedules::ScheduleView,
};
use std::collections::{HashMap, HashSet};

pub(super) struct Running {
    pub worker: Worker,
    pub title: String,
    pub chat_title: String,
    pub project: Option<String>,
    pub questions: Vec<PendingQuestion>,
    pub session: Session,
    pub machine: String,
    pub machine_name: String,
}
pub(super) struct Scheduled {
    pub schedule: ScheduleView,
    pub project: Option<String>,
    pub session: Session,
    pub machine: String,
    pub machine_name: String,
}
pub(super) struct History {
    pub agent: String,
    pub bot: Option<(String, crate::avatar::Look)>,
    pub record: RunRecord,
    pub project: Option<String>,
    pub session: Session,
    pub machine: String,
}
pub(super) struct Machine {
    pub id: String,
    pub name: String,
}
#[derive(Default)]
pub(super) struct Listing {
    pub project_names: HashMap<(String, String), String>,
    pub bots: HashMap<String, Vec<kanto_contracts::bots::Bot>>,
    pub agents: HashMap<String, Vec<kanto_contracts::configuration::StoredAgent>>,
    pub runs: Vec<Running>,
    pub finished: Vec<Running>,
    pub projects: Vec<String>,
    pub projects_by_machine: HashMap<String, Vec<String>>,
    pub more: bool,
    pub schedules: Vec<Scheduled>,
    pub failed: HashSet<String>,
    pub machines_known: bool,
    pub machines: Vec<Machine>,
    pub history: Vec<History>,
    pub history_ready: bool,
}

impl Listing {
    pub(super) fn merge_previous(&mut self, previous: Listing) {
        let keep = |id: &str| {
            self.failed.contains(id)
                || !self.machines_known && !self.machines.iter().any(|m| m.id == id)
        };
        let retained: HashSet<_> = previous
            .machines
            .iter()
            .filter(|m| keep(&m.id))
            .map(|m| m.id.clone())
            .collect();
        self.runs.extend(
            previous
                .runs
                .into_iter()
                .filter(|r| retained.contains(&r.machine)),
        );
        self.finished.extend(
            previous
                .finished
                .into_iter()
                .filter(|r| retained.contains(&r.machine)),
        );
        self.schedules.extend(
            previous
                .schedules
                .into_iter()
                .filter(|r| retained.contains(&r.machine)),
        );
        self.history.extend(
            previous
                .history
                .into_iter()
                .filter(|r| retained.contains(&r.machine)),
        );
        self.project_names.extend(
            previous
                .project_names
                .into_iter()
                .filter(|((id, _), _)| retained.contains(id)),
        );
        self.projects_by_machine.extend(
            previous
                .projects_by_machine
                .into_iter()
                .filter(|(id, _)| retained.contains(id)),
        );
        for (runtime, bots) in previous.bots {
            self.bots.entry(runtime).or_insert(bots);
        }
        for (runtime, agents) in previous.agents {
            self.agents.entry(runtime).or_insert(agents);
        }
        for machine in previous
            .machines
            .into_iter()
            .filter(|m| retained.contains(&m.id))
        {
            self.machines.retain(|m| m.id != machine.id);
            self.machines.push(machine);
        }
        if !retained.is_empty() {
            self.more |= previous.more;
            self.history_ready = false;
        }
        self.collect_projects();
    }

    fn collect_projects(&mut self) {
        self.projects = self
            .projects_by_machine
            .values()
            .flatten()
            .cloned()
            .collect();
        self.projects.sort();
        self.projects.dedup();
    }
}

pub(super) async fn load(session: Session, from: i64, to: i64) -> Result<Listing, String> {
    let mut listing = Listing {
        history_ready: true,
        machines_known: true,
        ..Default::default()
    };
    let saved = machines_client::list_machines();
    let mut sources = vec![(session.runtime_id.clone(), "This computer".to_owned(), None)];
    match saved {
        Ok(machines) => sources.extend(
            machines
                .into_iter()
                .map(|m| (m.profile.id.clone(), m.profile.label, Some(m.profile.id))),
        ),
        Err(_) => {
            listing.machines_known = false;
            listing.history_ready = false;
        }
    }
    let results = join_all(sources.into_iter().map(|(id, name, paired)| {
        let local = session.clone();
        async move {
            let result = async {
                let session = match paired {
                    Some(id) => Session::paired(&id).await?,
                    None => local,
                };
                load_machine(session, &id, &name, from, to).await
            }
            .await;
            (id, name, result)
        }
    }))
    .await;
    // A saved pairing can point back to this computer. Do not count its runs twice.
    let mut runtimes = HashSet::new();
    for (id, _, result) in results {
        match result {
            Ok((runtime, mut rows)) => {
                if !runtimes.insert(runtime) {
                    continue;
                }
                listing.project_names.extend(rows.project_names);
                listing.bots.extend(rows.bots);
                listing.agents.extend(rows.agents);
                listing.history.append(&mut rows.history);
                listing.history_ready &= rows.history_ready;
                listing.machines.append(&mut rows.machines);
                listing.runs.append(&mut rows.runs);
                listing.finished.append(&mut rows.finished);
                listing.projects_by_machine.extend(rows.projects_by_machine);
                listing.schedules.append(&mut rows.schedules);
                listing.more |= rows.more;
            }
            Err(_) => {
                listing.history_ready = false;
                listing.failed.insert(id);
            }
        }
    }
    listing.collect_projects();
    Ok(listing)
}

async fn load_machine(
    session: Session,
    id: &str,
    fallback_name: &str,
    from: i64,
    to: i64,
) -> Result<(String, Listing), String> {
    let connection = &session.connection;
    let configuration = connection
        .load_configuration()
        .await
        .map_err(|e| e.to_string())?;
    let name = configuration
        .machine_name
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| fallback_name.to_owned());
    let bots = connection.bots().await.map_err(|e| e.to_string())?;
    let chats = connection.all_chats().await.map_err(|e| e.to_string())?;
    let projects = connection
        .list_projects()
        .await
        .map_err(|e| e.to_string())?;
    let mut listing = Listing::default();
    let mut seen = HashSet::new();
    for chat in chats {
        let tree = connection
            .workers(chat.id)
            .await
            .map_err(|e| e.to_string())?;
        listing.more |= tree.more;
        for worker in tree.workers {
            if !seen.insert(worker.run_id.clone()) {
                continue;
            }
            let active = worker.status.is_active();
            let questions = if active {
                connection
                    .active_run(worker.chat_id)
                    .await
                    .map_err(|e| e.to_string())?
                    .filter(|run| run.run_id == worker.run_id)
                    .map(|run| run.pending_questions)
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let title = if worker.parent_run_id.is_some() {
                worker
                    .assignment
                    .lines()
                    .next()
                    .unwrap_or(&worker.name)
                    .to_owned()
            } else {
                chat.title.clone()
            };
            let rows = if active {
                &mut listing.runs
            } else {
                &mut listing.finished
            };
            rows.push(Running {
                worker,
                title,
                questions,
                chat_title: chat.title.clone(),
                project: projects
                    .iter()
                    .find(|p| Some(p.id) == chat.project_id)
                    .map(|p| p.title.clone()),
                session: session.clone(),
                machine: id.to_owned(),
                machine_name: name.clone(),
            });
        }
    }
    let mut after = None;
    loop {
        match connection.list_schedules(after.clone()).await {
            Ok(page) => {
                listing
                    .schedules
                    .extend(page.schedules.into_iter().map(|schedule| {
                        Scheduled {
                            project: projects
                                .iter()
                                .find(|p| {
                                    p.location.as_deref()
                                        == schedule.definition.project_directory_id.as_deref()
                                        && p.location.is_some()
                                })
                                .map(|p| p.title.clone()),
                            schedule,
                            session: session.clone(),
                            machine: id.to_owned(),
                            machine_name: name.clone(),
                        }
                    }));
                match page.next_after {
                    Some(next) if after.as_ref() != Some(&next) => after = Some(next),
                    _ => break,
                }
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    // Commit a machine only after all pages load; the next list push retries failures.
    let mut before = None;
    loop {
        match connection
            .list_runs(RunListRequest {
                from,
                to,
                before,
                limit: 200,
            })
            .await
        {
            Ok(page) => {
                listing.history.extend(page.runs.into_iter().map(|record| {
                    History {
                        agent: listing
                            .runs
                            .iter()
                            .chain(&listing.finished)
                            .find(|run| run.worker.run_id == record.run_id)
                            .map(|run| run.worker.name.clone())
                            .or_else(|| {
                                configuration
                                    .agents
                                    .iter()
                                    .find(|agent| Some(&agent.id) == record.agent_id.as_ref())
                                    .map(|agent| agent.name.clone())
                            })
                            .unwrap_or_default(),
                        bot: bots
                            .iter()
                            .find(|bot| Some(&bot.id) == record.bot_id.as_ref())
                            .map(|bot| (bot.name.clone(), crate::avatar::Look::of(bot))),
                        project: projects
                            .iter()
                            .find(|p| Some(p.id.to_string()).as_ref() == record.project_id.as_ref())
                            .map(|p| p.title.clone()),
                        record,
                        session: session.clone(),
                        machine: id.to_owned(),
                    }
                }));
                match page.next_before {
                    Some(next) => before = Some(next),
                    None => {
                        listing.history_ready = true;
                        break;
                    }
                }
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    listing
        .agents
        .insert(session.runtime_id.clone(), configuration.agents);
    listing.bots.insert(session.runtime_id.clone(), bots);
    listing.project_names = projects
        .iter()
        .filter_map(|project| {
            Some((
                (id.to_owned(), project.location.clone()?),
                project.title.clone(),
            ))
        })
        .collect();
    listing.projects_by_machine.insert(
        id.to_owned(),
        projects.into_iter().map(|p| p.title).collect(),
    );
    listing.machines.push(Machine {
        id: id.to_owned(),
        name,
    });
    Ok((session.runtime_id, listing))
}
