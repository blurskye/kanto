//! Browser operations for one verified owner. The owner comes from the caller's
//! verified identity. An agent's rights come from the owner's saved grant, which is read
//! on every agent call and again by the session before each effect. People use the same
//! session as the agent, and their input requires that they hold input. Downloads are
//! records of the owner's profile, so they can be listed, saved and discarded while the
//! browser is closed.
use super::{
    downloads::{self, Saver, Target},
    sessions::{permits, Actor, Outcome, Person, Subscription, UploadSource},
};
use crate::{
    attachments::service as attachments,
    identity::caller::AuthenticatedCaller,
    identity::Principal,
    projects::effect::LiveAuthority,
    resources::RuntimeHandles,
    runs::context::AdmittedRunRequest,
    storage::db::{queries::browser as grants, Database},
};
use kanto_contracts::{
    attachments::{Attachment, UploadStart},
    browser::*,
};
use std::{fs::File, path::Path, sync::Arc};

pub(crate) async fn prepare_profiles(
    database: &Database,
    data_dir: &Path,
    owner: &str,
) -> BrowserResult<()> {
    grants::initialize_profiles(database, owner, || {
        super::profiles::existing(data_dir, owner)
    })
    .await
    .map_err(|_| storage_failed())
}

pub(crate) async fn require_profile(
    database: &Database,
    owner: &str,
    id: &str,
) -> BrowserResult<()> {
    if !grants::live_profile(database, owner, id)
        .await
        .map_err(|_| storage_failed())?
    {
        return Err(BrowserError::InvalidRequest);
    }
    Ok(())
}

pub async fn browser_profiles(
    database: &Database,
    data_dir: &Path,
    principal: &Principal,
    authority: LiveAuthority,
) -> BrowserResult<BrowserProfiles> {
    let owner = principal.user_id();
    check_settings_caller(principal, &authority).await?;
    prepare_profiles(database, data_dir, owner).await?;
    let mut tx = database.transaction().await.map_err(|_| storage_failed())?;
    if !grants::enabled_owner(&mut tx, owner)
        .await
        .map_err(|_| storage_failed())?
    {
        return Err(BrowserError::Unauthorized);
    }
    grants::profiles_in(&mut tx, owner)
        .await
        .map_err(|_| storage_failed())
}

async fn check_settings_caller(
    principal: &Principal,
    authority: &LiveAuthority,
) -> BrowserResult<()> {
    if !principal.is_admin() || authority().await.is_err() {
        return Err(BrowserError::Unauthorized);
    }
    Ok(())
}

pub async fn change_browser_profiles(
    database: &Database,
    handles: &RuntimeHandles,
    data_dir: &Path,
    principal: &Principal,
    authority: LiveAuthority,
    request: ChangeBrowserProfiles,
) -> BrowserResult<BrowserProfiles> {
    let owner = principal.user_id();
    check_settings_caller(principal, &authority).await?;
    prepare_profiles(database, data_dir, owner).await?;
    let _opening = handles.browsers.opening.lock().await;
    check_settings_caller(principal, &authority).await?;
    let mut tx = database
        .write_transaction()
        .await
        .map_err(|_| storage_failed())?;
    if !grants::enabled_owner(&mut tx, owner)
        .await
        .map_err(|_| storage_failed())?
    {
        return Err(BrowserError::Unauthorized);
    }
    let mut roster = grants::profiles_in(&mut tx, owner)
        .await
        .map_err(|_| storage_failed())?;
    if roster.revision != request.expected_revision {
        return Err(BrowserError::Busy);
    }
    let contains = |id: &str| roster.profiles.iter().any(|profile| profile.id == id);
    let mut deleting = None;
    match request.change {
        BrowserProfileChange::Create { name } => {
            let id = format!("p{:030x}", rand::random::<u128>() & ((1u128 << 120) - 1));
            if roster.profiles.len() >= 64
                || !grants::edit_profile(&mut tx, owner, &id, profile_name(&name)?, true)
                    .await
                    .map_err(|_| storage_failed())?
            {
                return Err(BrowserError::InvalidRequest);
            }
        }
        BrowserProfileChange::Rename { id, name } if contains(&id) => {
            if !grants::edit_profile(&mut tx, owner, &id, profile_name(&name)?, false)
                .await
                .map_err(|_| storage_failed())?
            {
                return Err(BrowserError::InvalidRequest);
            }
        }
        BrowserProfileChange::SetDefault { id } if contains(&id) => roster.default_profile = id,
        BrowserProfileChange::SetAgent { id } if id.as_deref().is_none_or(contains) => {
            roster.agent_profile = id
        }
        BrowserProfileChange::Delete { id } if contains(&id) && roster.profiles.len() > 1 => {
            if roster.default_profile == id {
                roster.default_profile = roster
                    .profiles
                    .iter()
                    .find(|profile| profile.id != id)
                    .unwrap()
                    .id
                    .clone();
            }
            if roster.agent_profile.as_deref() == Some(id.as_str()) {
                roster.agent_profile = None;
            }
            grants::mark_profile_deleting(&mut tx, owner, &id)
                .await
                .map_err(|_| storage_failed())?;
            deleting = Some(id);
        }
        _ => return Err(BrowserError::InvalidRequest),
    }
    grants::save_choices(&mut tx, owner, &roster)
        .await
        .map_err(|_| storage_failed())?;
    let saved = grants::profiles_in(&mut tx, owner)
        .await
        .map_err(|_| storage_failed())?;
    tx.commit().await.map_err(|_| storage_failed())?;
    if let Some(id) = deleting {
        check_settings_caller(principal, &authority).await?;
        handles
            .browsers
            .stop_deleted_profile(owner, &id, authority.clone())
            .await?;
        check_settings_caller(principal, &authority).await?;
        finish_delete(database, data_dir, owner, &id)
            .await
            .map_err(|_| storage_failed())?;
    }
    Ok(saved)
}

fn profile_name(name: &str) -> BrowserResult<&str> {
    let name = name.trim();
    if name.is_empty() || name.len() > 64 || name.chars().any(char::is_control) {
        return Err(BrowserError::InvalidRequest);
    }
    Ok(name)
}

async fn finish_delete(
    database: &Database,
    data_dir: &Path,
    owner: &str,
    id: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        valid_profile(id) && id != DEFAULT_PROFILE,
        "Invalid profile directory."
    );
    super::profiles::erase_storage(data_dir, owner, id)?;
    grants::finish_profile_delete(database, owner, id).await
}

pub(crate) async fn recover_profile_deletions(
    database: &Database,
    data_dir: &Path,
) -> anyhow::Result<()> {
    for (owner, id) in grants::deleting_profiles(database).await? {
        finish_delete(database, data_dir, &owner, &id).await?;
    }
    Ok(())
}

pub(super) async fn resolve_profile(
    database: &Database,
    data_dir: &Path,
    owner: &str,
    explicit: Option<&str>,
    agent: bool,
) -> BrowserResult<String> {
    if let Some(id) = explicit {
        checked_profile(id)?;
    }
    prepare_profiles(database, data_dir, owner).await?;
    let id = if let Some(id) = explicit {
        id.to_owned()
    } else {
        let mut tx = database.transaction().await.map_err(|_| storage_failed())?;
        let roster = grants::profiles_in(&mut tx, owner)
            .await
            .map_err(|_| storage_failed())?;
        if agent {
            roster
                .agent_profile
                .unwrap_or_else(|| DEFAULT_PROFILE.to_owned())
        } else {
            roster.default_profile
        }
    };
    require_profile(database, owner, &id).await?;
    Ok(id)
}

pub async fn resolve_human_profile(
    database: &Database,
    data_dir: &Path,
    owner: &str,
    id: &str,
) -> BrowserResult<()> {
    resolve_profile(database, data_dir, owner, Some(id), false)
        .await
        .map(|_| ())
}

pub async fn open_human(
    database: &Database,
    handles: &RuntimeHandles,
    data_dir: &Path,
    owner: &str,
    explicit: Option<&str>,
) -> BrowserResult<BrowserSessionView> {
    let id = resolve_profile(database, data_dir, owner, explicit, false).await?;
    open(database, handles, data_dir, owner, &id).await
}

pub async fn open(
    database: &Database,
    handles: &RuntimeHandles,
    data_dir: &Path,
    owner: &str,
    profile: &str,
) -> BrowserResult<BrowserSessionView> {
    let profile = checked_profile(profile)?;
    prepare_profiles(database, data_dir, owner).await?;
    handles
        .browsers
        .open(database, &handles.lifecycle, data_dir, owner, profile)
        .await
}

pub async fn view(
    database: &Database,
    handles: &RuntimeHandles,
    owner: &str,
    profile: &str,
) -> BrowserResult<BrowserSessionView> {
    handles
        .browsers
        .profile_view(database, owner, checked_profile(profile)?)
        .await
}

/// A person's action from one client. Input needs that client to hold the person's input.
/// `authority` rechecks the caller's HTTP session or paired device before the effect.
#[allow(clippy::too_many_arguments)]
pub async fn person_command(
    database: &Database,
    data_dir: &Path,
    handles: &RuntimeHandles,
    principal: &Principal,
    profile: &str,
    client: &str,
    authority: LiveAuthority,
    lease: BrowserInputLease,
    command: BrowserCommand,
) -> BrowserResult<BrowserSessionView> {
    let profile = checked_profile(profile)?;
    command.validate()?;
    // Screenshots become attachments of an agent's run, so a person's view never takes one.
    if matches!(
        command,
        BrowserCommand::Screenshot | BrowserCommand::ReadSelection { .. }
    ) {
        return Err(BrowserError::InvalidRequest);
    }
    let sources = match &command {
        BrowserCommand::ChooseFiles {
            project_directory_id,
            attachment_ids,
            ..
        } => {
            let mut sources = Vec::with_capacity(attachment_ids.len());
            for id in attachment_ids {
                let (attachment, file) = attachments::scoped_upload_file(
                    database,
                    data_dir,
                    &handles.blobs,
                    principal,
                    project_directory_id,
                    id,
                )
                .await
                .map_err(|_| unavailable_file())?;
                sources.push(upload_source(attachment, file));
            }
            sources
        }
        _ => Vec::new(),
    };
    let actor = Actor::Person(Person::input(client.to_owned(), authority, lease));
    let outcome = handles
        .browsers
        .command(principal.user_id(), profile, actor, command, sources)
        .await?;
    Ok(outcome.view)
}

/// Reads only the current tab selection, without publishing it in a view or event.
pub async fn selection(
    handles: &RuntimeHandles,
    owner: &str,
    client: &str,
    authority: LiveAuthority,
    request: BrowserSelectionRequest,
) -> BrowserResult<Option<String>> {
    let actor = Actor::Person(Person::input(client.to_owned(), authority, request.lease));
    let outcome = handles
        .browsers
        .command(
            owner,
            checked_profile(&request.profile)?,
            actor,
            BrowserCommand::ReadSelection {
                session: request.session,
                tab: request.tab,
            },
            Vec::new(),
        )
        .await?;
    Ok(outcome.text)
}

/// Fit a watched browser without taking its keyboard or pointer control.
pub async fn resize(
    handles: &RuntimeHandles,
    owner: &str,
    profile: &str,
    client: &str,
    authority: LiveAuthority,
    command: BrowserCommand,
) -> BrowserResult<BrowserSessionView> {
    if !matches!(command, BrowserCommand::Resize { .. }) {
        return Err(BrowserError::InvalidRequest);
    }
    let actor = Actor::Person(Person::new(client.to_owned(), authority));
    Ok(handles
        .browsers
        .command(owner, checked_profile(profile)?, actor, command, Vec::new())
        .await?
        .view)
}

/// Takes input for `client`, or hands it back to the agent. The change is queued behind
/// any effect already dispatched, so the reply means the handoff has taken effect.
pub async fn control(
    handles: &RuntimeHandles,
    owner: &str,
    profile: &str,
    client: &str,
    authority: LiveAuthority,
    control: BrowserControl,
) -> BrowserResult<BrowserSessionView> {
    let person = Person::new(client.to_owned(), authority);
    handles
        .browsers
        .control(owner, checked_profile(profile)?, person, control)
        .await
}

pub async fn close(
    handles: &RuntimeHandles,
    owner: &str,
    profile: &str,
    authority: LiveAuthority,
) -> BrowserResult<BrowserSessionView> {
    handles
        .browsers
        .close(owner, checked_profile(profile)?, authority)
        .await
}

/// Records the owner's grant for the agent. Only the owner may call this.
pub async fn set_grant(
    database: &Database,
    handles: &RuntimeHandles,
    owner: &str,
    profile: &str,
    grant: BrowserGrant,
) -> BrowserResult<BrowserGrant> {
    let profile = checked_profile(profile)?;
    handles
        .browsers
        .set_agent_grant(database, owner, profile, grant)
        .await?;
    Ok(grant)
}

/// Answers `client`'s WebRTC input offer for a session it is watching. Its input over
/// the connection still needs the current input lease.
pub async fn video(
    handles: &RuntimeHandles,
    owner: &str,
    profile: &str,
    client: &str,
    authority: LiveAuthority,
    input_offer: &str,
) -> BrowserResult<BrowserVideoAnswer> {
    handles
        .browsers
        .video(
            owner,
            checked_profile(profile)?,
            client,
            authority,
            input_offer,
        )
        .await
}

/// A viewer's stream for `client`. Watching never takes input; when the client's last
/// stream closes, any input it holds is returned to the agent.
pub fn subscribe(
    handles: &RuntimeHandles,
    owner: &str,
    profile: &str,
    client: &str,
) -> BrowserResult<Subscription> {
    handles
        .browsers
        .subscribe(owner, checked_profile(profile)?, client)
}

/// An agent's action for one run under the owner's grant. Opens the owner's browser for
/// the profile when none is running, the same session a person would open. A file chooser
/// answer uses the attachments of the run's own project and root.
#[allow(clippy::too_many_arguments)]
pub async fn agent_command(
    database: &Database,
    handles: &RuntimeHandles,
    data_dir: &Path,
    owner: &str,
    run_id: &str,
    request: &AdmittedRunRequest,
    profile: &str,
    command: BrowserCommand,
) -> BrowserResult<Outcome> {
    let profile = checked_profile(profile)?;
    command.validate()?;
    let grant = stored_grant(database, owner, profile).await?;
    if !permits(grant, &command) {
        return Err(BrowserError::NoGrant);
    }
    if matches!(
        command,
        BrowserCommand::Screenshot | BrowserCommand::ChooseFiles { .. }
    ) {
        agent_principal(owner, request)?;
    }
    if matches!(command, BrowserCommand::Screenshot) && request.project_directory_id.is_none() {
        return Err(failed("A screenshot needs a project to be saved into."));
    }
    let sources = match &command {
        BrowserCommand::ChooseFiles { attachment_ids, .. } => {
            let mut sources = Vec::with_capacity(attachment_ids.len());
            for id in attachment_ids {
                let (attachment, file) = attachments::run_upload_file(
                    database,
                    data_dir,
                    &handles.blobs,
                    request,
                    run_id,
                    id,
                )
                .await
                .map_err(|_| unavailable_file())?;
                sources.push(upload_source(attachment, file));
            }
            sources
        }
        _ => Vec::new(),
    };
    match handles.browsers.view(owner, profile) {
        Ok(_) => {}
        Err(BrowserError::NotRunning) => {
            handles
                .browsers
                .open(database, &handles.lifecycle, data_dir, owner, profile)
                .await?;
        }
        Err(error) => return Err(error),
    }
    let actor = Actor::Agent {
        run: run_id.to_owned(),
        authority: crate::tools::dispatch::current_effect_authority(),
    };
    let mut outcome = handles
        .browsers
        .command(owner, profile, actor, command, sources)
        .await?;
    if let Some(path) = outcome.screenshot.take() {
        outcome.text = Some(
            publish_screenshot(database, data_dir, handles, owner, run_id, request, &path).await?,
        );
    }
    Ok(outcome)
}

/// The owner's downloads for one profile. They are listed whether or not the browser runs.
pub async fn list_downloads(
    database: &Database,
    owner: &str,
    profile: &str,
) -> BrowserResult<Vec<BrowserDownload>> {
    downloads::list(database, owner, checked_profile(profile)?).await
}

/// Saves one of the person's downloads as an attachment of the project and chat in the
/// request. `caller` is the person's original session or device, captured at ingress. The save
/// checks it before the copy and again inside the writer that records the attachment.
pub async fn save_download(
    database: &Database,
    data_dir: &Path,
    handles: &RuntimeHandles,
    principal: &Principal,
    caller: &AuthenticatedCaller,
    request: &BrowserDownloadSaveRequest,
) -> BrowserResult<Attachment> {
    let profile = checked_profile(&request.profile)?;
    checked_download_id(&request.id)?;
    let target = Target {
        project: checked_project(&request.project_directory_id)?,
        chat: checked_chat(request.chat_id)?,
        run: None,
    };
    downloads::save(
        database,
        data_dir,
        &handles.blobs,
        principal,
        profile,
        &request.id,
        target,
        Saver::Person(caller),
    )
    .await
}

/// Removes one of the person's unsaved downloads.
pub async fn discard_download(
    database: &Database,
    data_dir: &Path,
    owner: &str,
    profile: &str,
    id: &str,
) -> BrowserResult<()> {
    let profile = checked_profile(profile)?;
    checked_download_id(id)?;
    downloads::discard(database, data_dir, owner, profile, id).await
}

/// An agent lists the owner's downloads. Listing needs at least a read-only grant.
pub async fn agent_list_downloads(
    database: &Database,
    owner: &str,
    profile: &str,
) -> BrowserResult<Vec<BrowserDownload>> {
    let profile = checked_profile(profile)?;
    if !stored_grant(database, owner, profile)
        .await?
        .allows_observation()
    {
        return Err(BrowserError::NoGrant);
    }
    downloads::list(database, owner, profile).await
}

/// An agent saves a download into the project and chat of its run. The save is rechecked
/// against the run and the owner's full grant before the copy, after it and in its commit.
#[allow(clippy::too_many_arguments)]
pub async fn agent_save_download(
    database: &Database,
    data_dir: &Path,
    handles: &RuntimeHandles,
    owner: &str,
    run_id: &str,
    request: &AdmittedRunRequest,
    profile: &str,
    id: &str,
) -> BrowserResult<Attachment> {
    let profile = checked_profile(profile)?;
    checked_download_id(id)?;
    require_full_grant(database, owner, profile).await?;
    let principal = agent_principal(owner, request)?;
    let project = request
        .project_directory_id
        .as_deref()
        .ok_or_else(|| failed("This run has no project to save into."))?;
    let target = Target {
        project,
        chat: (request.chat_id > 0).then_some(request.chat_id),
        run: Some(run_id),
    };
    downloads::save(
        database,
        data_dir,
        &handles.blobs,
        &principal,
        profile,
        id,
        target,
        Saver::Agent {
            run: run_id,
            lifecycle: &handles.lifecycle,
            authority: crate::tools::dispatch::current_effect_authority(),
        },
    )
    .await
}

/// An agent discards one of the owner's unsaved downloads. Discarding needs a full grant.
pub async fn agent_discard_download(
    database: &Database,
    data_dir: &Path,
    owner: &str,
    profile: &str,
    id: &str,
) -> BrowserResult<()> {
    let profile = checked_profile(profile)?;
    checked_download_id(id)?;
    require_full_grant(database, owner, profile).await?;
    downloads::discard(database, data_dir, owner, profile, id).await
}

/// Saves a screenshot the session wrote as an attachment of the run's project and chat, then
/// removes the file whatever the outcome.
async fn publish_screenshot(
    database: &Database,
    data_dir: &Path,
    handles: &RuntimeHandles,
    owner: &str,
    run_id: &str,
    request: &AdmittedRunRequest,
    path: &Path,
) -> BrowserResult<String> {
    let stored = store_screenshot(database, data_dir, handles, owner, run_id, request, path).await;
    let _ = std::fs::remove_file(path);
    let attachment = stored?;
    Ok(format!(
        "Saved a screenshot as attachment {} ({} bytes).",
        attachment.file.id, attachment.file.size
    ))
}

async fn store_screenshot(
    database: &Database,
    data_dir: &Path,
    handles: &RuntimeHandles,
    owner: &str,
    run_id: &str,
    request: &AdmittedRunRequest,
    path: &Path,
) -> BrowserResult<Attachment> {
    let principal = agent_principal(owner, request)?;
    let project = request
        .project_directory_id
        .as_deref()
        .ok_or_else(|| failed(SCREENSHOT_FAILED))?;
    let directory = path.parent().ok_or_else(|| failed(SCREENSHOT_FAILED))?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| failed(SCREENSHOT_FAILED))?;
    let file = downloads::open_file_in(directory, name).map_err(|_| failed(SCREENSHOT_FAILED))?;
    let size = file
        .metadata()
        .map_err(|_| failed(SCREENSHOT_FAILED))?
        .len();
    let start = UploadStart {
        project_directory_id: project.into(),
        chat_id: (request.chat_id > 0).then_some(request.chat_id),
        name: "screenshot.png".into(),
        content_type: "image/png".into(),
        size,
    };
    attachments::publish_file(
        database,
        data_dir,
        &handles.blobs,
        &principal,
        start,
        file,
        Some(run_id),
    )
    .await
    .map_err(|_| failed(SCREENSHOT_FAILED))
}

const SCREENSHOT_FAILED: &str = "The screenshot could not be saved.";

/// The principal an agent run's attachment operations act as. Connector senders have no
/// attachment authority here, so their runs neither publish nor receive files.
fn agent_principal(owner: &str, request: &AdmittedRunRequest) -> BrowserResult<Principal> {
    if request.connector_delegation.is_some() {
        return Err(failed(
            "Browser files are not available to connector senders.",
        ));
    }
    Ok(Principal::verified(owner.to_owned(), "admin".into()))
}

async fn require_full_grant(database: &Database, owner: &str, profile: &str) -> BrowserResult<()> {
    if stored_grant(database, owner, profile).await?.allows_input() {
        Ok(())
    } else {
        Err(BrowserError::NoGrant)
    }
}

fn upload_source(attachment: Attachment, file: Arc<File>) -> UploadSource {
    UploadSource {
        name: attachment.file.name,
        size: attachment.file.size,
        file,
    }
}

/// One refusal for every attachment a file chooser cannot receive. It never says which
/// project or run the attachment belongs to.
fn unavailable_file() -> BrowserError {
    failed("An attached file is not available here.")
}

fn checked_project(project: &str) -> BrowserResult<&str> {
    if !project.is_empty() && project.len() <= 256 {
        Ok(project)
    } else {
        Err(BrowserError::InvalidRequest)
    }
}

fn checked_chat(chat: Option<i64>) -> BrowserResult<Option<i64>> {
    if chat.is_none_or(|chat| chat > 0) {
        Ok(chat)
    } else {
        Err(BrowserError::InvalidRequest)
    }
}

fn checked_download_id(id: &str) -> BrowserResult<()> {
    if valid_download_id(id) {
        Ok(())
    } else {
        Err(BrowserError::InvalidRequest)
    }
}

async fn stored_grant(
    database: &Database,
    owner: &str,
    profile: &str,
) -> BrowserResult<BrowserGrant> {
    require_profile(database, owner, profile).await?;
    grants::profile_grant(database, owner, profile)
        .await
        .map_err(|_| storage_failed())
}

fn checked_profile(profile: &str) -> BrowserResult<&str> {
    if valid_profile(profile) {
        Ok(profile)
    } else {
        Err(BrowserError::InvalidRequest)
    }
}

fn failed(detail: &str) -> BrowserError {
    BrowserError::Failed {
        detail: detail.into(),
    }
}

fn storage_failed() -> BrowserError {
    BrowserError::Failed {
        detail: "The browser grant could not be read or saved.".into(),
    }
}
