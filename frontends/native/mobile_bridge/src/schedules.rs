//! The Schedules page's calls: the machine's scheduled runs, pausing and resuming one, and
//! removing one. Creation uses the daemon's schedule validation and time resolution.

use crate::api::ScheduleRow;
use crate::machines::{self, describe};
use kanto_client::{projects::ProjectConnection, schedules::SchedulesConnection};
use kanto_contracts::schedules::{PauseSchedule, ScheduleMutation};

pub(crate) async fn save(machine_id: String, request: String) -> Result<(), String> {
    let request = serde_json::from_str(&request).map_err(|e| e.to_string())?;
    machines::connection(&machine_id)?
        .save_schedule(request)
        .await
        .map(|_| ())
        .map_err(describe)
}

pub(crate) async fn resolve_time(machine_id: String, request: String) -> Result<String, String> {
    let request = serde_json::from_str(&request).map_err(|e| e.to_string())?;
    let resolved = machines::connection(&machine_id)?
        .resolve_schedule_time(request)
        .await
        .map_err(describe)?;
    serde_json::to_string(&resolved).map_err(|e| e.to_string())
}

pub(crate) async fn new_id(machine_id: String) -> Result<String, String> {
    machines::connection(&machine_id)?
        .schedule_operation_id()
        .await
        .map_err(describe)
}

/// The schedules that are not removed, in the order the machine lists them.
pub(crate) async fn list(machine_id: String) -> Result<Vec<ScheduleRow>, String> {
    let connection = machines::connection(&machine_id)?;
    let page = connection.list_schedules(None).await.map_err(describe)?;
    let directories = connection.projects().await.map_err(describe)?;
    Ok(page
        .schedules
        .into_iter()
        .filter(|schedule| !schedule.retired)
        .map(|schedule| ScheduleRow {
            id: schedule.id,
            revision: schedule.revision,
            name: schedule.definition.name,
            paused: schedule.definition.paused,
            project_id: schedule
                .definition
                .project_directory_id
                .as_ref()
                .and_then(|id| directories.iter().find(|directory| &directory.id == id))
                .and_then(|directory| directory.record_id),
            next_at: schedule.next_at,
            support_reason: schedule.support_reason,
            bot_id: schedule.definition.bot_id,
        })
        .collect())
}

pub(crate) async fn set_paused(
    machine_id: String,
    id: String,
    revision: i64,
    paused: bool,
) -> Result<(), String> {
    let connection = machines::connection(&machine_id)?;
    connection
        .pause_schedule(PauseSchedule {
            target: ScheduleMutation {
                id,
                expected_revision: revision,
            },
            paused,
        })
        .await
        .map(|_| ())
        .map_err(describe)
}

/// Pauses a schedule at the revision the machine has now.
pub(crate) async fn pause(machine_id: String, schedule_id: String) -> Result<(), String> {
    let connection = machines::connection(&machine_id)?;
    let schedule = connection
        .load_schedule(schedule_id)
        .await
        .map_err(describe)?;
    connection
        .pause_schedule(PauseSchedule {
            target: ScheduleMutation {
                id: schedule.id,
                expected_revision: schedule.revision,
            },
            paused: true,
        })
        .await
        .map(|_| ())
        .map_err(describe)
}

pub(crate) async fn remove(machine_id: String, id: String, revision: i64) -> Result<(), String> {
    let connection = machines::connection(&machine_id)?;
    connection
        .retire_schedule(ScheduleMutation {
            id,
            expected_revision: revision,
        })
        .await
        .map(|_| ())
        .map_err(describe)
}
