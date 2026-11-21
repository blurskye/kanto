//! Project storage: project records, ownership, directory links, workspace
//! roots and the transaction-scoped steps of a project selection. Directory
//! registration, lease and principal authority stay with `crate::projects`.
use crate::storage::db::{with_transaction, Database, Transaction};
use kanto_contracts::conversations::sessions::StoredProject;
use kanto_contracts::events::{AppEvent, ChangeDomain};
use kanto_contracts::projects::{ProjectDirectory, ProjectSelection, SavedProjectIdentity};

#[cfg(test)]
mod tests;

/// Disposable native-effect revocation/restore probe; real epoch triggers run.
#[cfg(any(test, feature = "test-support"))]
pub async fn fixture_set_workspace_owner(
    database: &Database,
    directory: &str,
    owner: &str,
) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    let changed = sqlx::query("update workspaces set principal_id=$2 where id=$1")
        .bind(directory)
        .bind(owner)
        .execute(&mut **tx.transaction_mut())
        .await?
        .rows_affected();
    anyhow::ensure!(changed == 1, "Disposable workspace was not found.");
    tx.commit().await
}

/// `workspaces` and `workspace_selections` are created before the project
/// ownership and directory links that reference them.
pub async fn migrate_workspaces(database: &Database) -> anyhow::Result<()> {
    for query in [
        "create table if not exists workspaces(id text primary key, principal_id text not null, label text not null, path text not null, device text not null, inode text not null)",
        "create table if not exists workspace_selections(principal_id text primary key, workspace_id text not null references workspaces(id))",
        "create table if not exists scratch_folders(workspace_id text primary key, chat_id bigint unique)",
    ] {
        {
            let pool = database.pool();
                sqlx::query(query).execute(pool).await?;
        }
    }
    let mut tx = database.write_transaction().await?;
    crate::storage::db::migrations::bookkeeping::add_column(
        &mut tx,
        "workspaces",
        "bot_copy_method",
        "alter table workspaces add column bot_copy_method text",
    )
    .await?;
    tx.commit().await
}

/// A project's own bot copy method. `None` inherits the machine default.
pub async fn bot_copy_method(
    database: &Database,
    workspace_id: &str,
) -> anyhow::Result<Option<String>> {
    let found: Option<Option<String>> = {
        let pool = database.pool();
        sqlx::query_scalar("select bot_copy_method from workspaces where id=$1")
            .bind(workspace_id)
            .fetch_optional(pool)
            .await?
    };
    Ok(found.flatten())
}

/// Outer None means the saved link isn't accessible; inner None inherits the machine default.
pub(crate) async fn saved_bot_copy_method(
    tx: &mut Transaction<'_>,
    principal_id: &str,
    project: &SavedProjectIdentity,
) -> anyhow::Result<Option<Option<String>>> {
    Ok(sqlx::query_scalar(
        "select w.bot_copy_method from workspaces w
         join project_directories d on d.directory_id=w.id and d.principal_id=w.principal_id
         join users u on u.id=w.principal_id and u.enabled=true and u.role='admin'
         left join project_owners o on o.project_id=d.project_id
         where w.id=$1 and w.principal_id=$2 and d.project_id=$3
           and (o.principal_id is null or o.principal_id=$2)",
    )
    .bind(&project.directory_id)
    .bind(principal_id)
    .bind(project.project_id)
    .fetch_optional(&mut **tx.transaction_mut())
    .await?)
}

/// Save or clear an override only if the owned workspace still has the expected value.
pub(crate) async fn set_bot_copy_method(
    tx: &mut Transaction<'_>,
    principal_id: &str,
    workspace_id: &str,
    expected: Option<&str>,
    method: Option<&str>,
) -> anyhow::Result<bool> {
    let changed = sqlx::query(
        "update workspaces set bot_copy_method=$4 where id=$1 and principal_id=$2 and bot_copy_method is $3",
    )
    .bind(workspace_id)
    .bind(principal_id)
    .bind(expected)
    .bind(method)
    .execute(&mut **tx.transaction_mut())
    .await?
    .rows_affected();
    Ok(changed == 1)
}

/// Record one principal-visible workspace root. Same identifiers keep the
/// existing label and identity stable.
pub async fn upsert_workspace(
    database: &Database,
    id: &str,
    principal_id: &str,
    label: &str,
    path: &str,
    device: &str,
    inode: &str,
) -> anyhow::Result<()> {
    let mut tx = database.write_transaction().await?;
    let conn = tx.transaction_mut();
    sqlx::query("insert into workspaces(id,principal_id,label,path,device,inode) values($1,$2,$3,$4,$5,$6) on conflict(id) do nothing")
        .bind(id).bind(principal_id).bind(label).bind(path).bind(device).bind(inode)
        .execute(&mut **conn).await?;
    let restored = sqlx::query("update workspaces set forgotten=0 where id=$1 and principal_id=$2 and forgotten=1
        and exists(select 1 from users where id=$2 and enabled=true and role='admin')
        and exists(select 1 from project_directories d join project_owners o on o.project_id=d.project_id and o.principal_id=d.principal_id
                   where d.directory_id=$1 and d.principal_id=$2)")
        .bind(id).bind(principal_id).execute(&mut **conn).await?.rows_affected() == 1;
    if restored {
        sqlx::query("update projects set forgotten=0 where id=(select project_id from project_directories where principal_id=$1 and directory_id=$2)")
            .bind(principal_id).bind(id).execute(&mut **conn).await?;
        tx.publish(
            principal_id,
            AppEvent::DataChanged {
                domain: ChangeDomain::Sidebar,
            },
        );
    }
    tx.commit().await
}

/// `(id, label, path)` of the principal's registered roots.
pub async fn list_workspaces(
    database: &Database,
    principal_id: &str,
) -> anyhow::Result<Vec<(String, String, String)>> {
    let query = "select id,label,path from workspaces where principal_id=$1 and forgotten=0 and id not in (select workspace_id from scratch_folders) order by label,id";
    Ok({
        let pool = database.pool();
        sqlx::query_as(query)
            .bind(principal_id)
            .fetch_all(pool)
            .await?
    })
}

/// The workspace the principal last selected, if any.
pub async fn selected_workspace(
    database: &Database,
    principal_id: &str,
) -> anyhow::Result<Option<String>> {
    let query = "select s.workspace_id from workspace_selections s join workspaces w on w.id=s.workspace_id and w.principal_id=s.principal_id where s.principal_id=$1 and w.forgotten=0";
    Ok({
        let pool = database.pool();
        sqlx::query_scalar(query)
            .bind(principal_id)
            .fetch_optional(pool)
            .await?
    })
}

/// `(path, device, inode)` for a workspace owned by the principal.
pub async fn workspace_identity(
    database: &Database,
    principal_id: &str,
    id: &str,
) -> anyhow::Result<Option<(String, String, String)>> {
    let query = "select path,device,inode from workspaces where principal_id=$1 and id=$2";
    Ok({
        let pool = database.pool();
        sqlx::query_as(query)
            .bind(principal_id)
            .bind(id)
            .fetch_optional(pool)
            .await?
    })
}

/// `project_owners` and `project_directories`; `workspaces` is created by
/// [`migrate_workspaces`], which the caller runs first.
pub async fn migrate(database: &Database) -> anyhow::Result<()> {
    for query in [
        "create table if not exists project_owners(project_id bigint primary key references projects(id) on delete cascade, principal_id text not null)",
        "create table if not exists project_directories(principal_id text not null, project_id bigint not null references projects(id) on delete cascade, directory_id text not null references workspaces(id), primary key(principal_id,project_id), unique(principal_id,directory_id))",
    ] {
        {
            let pool = database.pool();
                sqlx::query(query).execute(pool).await?;
        }
    }
    Ok(())
}

/// Case-insensitive project lookup used when binding a chat to a named project.
pub async fn project_id_by_title(database: &Database, title: &str) -> anyhow::Result<Option<i64>> {
    let query =
        "select id from projects where forgotten=0 and lower(title)=lower($1) order by id limit 1";
    Ok({
        let pool = database.pool();
        sqlx::query_scalar(query)
            .bind(title)
            .fetch_optional(pool)
            .await?
    })
}

/// Insert an administrator-shared project and announce it after commit.
pub async fn create_project(
    database: &Database,
    title: &str,
    location: Option<&str>,
) -> anyhow::Result<i64> {
    let mut tx = database.write_transaction().await?;
    let id = sqlx::query("insert into projects(title,location) values($1,$2)")
        .bind(title)
        .bind(location)
        .execute(&mut **tx.transaction_mut())
        .await?
        .last_insert_rowid();
    let principals: Vec<String> = sqlx::query_scalar("select u.id from users u where u.enabled=true and u.role='admin' and exists(select 1 from projects p left join project_owners o on o.project_id=p.id where p.id=$1 and (o.principal_id is null or o.principal_id=u.id))")
        .bind(id)
        .fetch_all(&mut **tx.transaction_mut())
        .await?;
    for principal in principals {
        tx.publish(
            &principal,
            AppEvent::DataChanged {
                domain: ChangeDomain::Sidebar,
            },
        );
    }
    tx.commit().await?;
    Ok(id)
}

pub async fn list_sidebar_projects(database: &Database) -> anyhow::Result<Vec<StoredProject>> {
    let query = "select id,title,location from projects where forgotten=0 order by updated_at desc,id desc limit 100";
    let rows: Vec<(i64, String, Option<String>)> = {
        let pool = database.pool();
        sqlx::query_as(query).fetch_all(pool).await?
    };
    Ok(rows
        .into_iter()
        .map(|(id, title, location)| StoredProject {
            id,
            title,
            location,
        })
        .collect())
}

/// Administrator-shared projects plus the principal's own; another principal's
/// private project paths are never disclosed.
pub async fn list_authorized(
    database: &Database,
    principal_id: &str,
) -> anyhow::Result<Vec<StoredProject>> {
    let query = "select p.id,p.title,p.location from projects p left join project_owners o on o.project_id=p.id where p.forgotten=0 and (o.principal_id is null or o.principal_id=$1) order by p.updated_at desc,p.id desc";
    let rows: Vec<(i64, String, Option<String>)> = {
        let pool = database.pool();
        sqlx::query_as(query)
            .bind(principal_id)
            .fetch_all(pool)
            .await?
    };
    Ok(rows
        .into_iter()
        .map(|(id, title, location)| StoredProject {
            id,
            title,
            location,
        })
        .collect())
}

#[derive(sqlx::FromRow)]
pub(crate) struct SkillDirectory {
    pub directory_id: String,
    pub project_id: Option<i64>,
    pub path: String,
    pub device: String,
    pub inode: String,
}

/// The current or next registered grant and one lookahead, in cursor order.
pub(crate) async fn skill_directories(
    database: &Database,
    principal: &str,
    at_or_after: &str,
) -> anyhow::Result<Vec<SkillDirectory>> {
    let pool = database.pool();
    Ok(sqlx::query_as(
        "select w.id as directory_id,d.project_id,w.path,w.device,w.inode
         from workspaces w
         join users u on u.id=w.principal_id and u.enabled=true and u.role='admin'
         left join project_directories d on d.directory_id=w.id and d.principal_id=w.principal_id
         left join project_owners o on o.project_id=d.project_id
         where w.principal_id=$1 and w.id >= $2
           and (o.principal_id is null or o.principal_id=$1)
           and not exists(select 1 from scratch_folders s where s.workspace_id=w.id)
         order by w.id limit 2",
    )
    .bind(principal)
    .bind(at_or_after)
    .fetch_all(pool)
    .await?)
}

/// `(directory_id, project_id)` links owned by the principal.
pub async fn directory_links(
    database: &Database,
    principal_id: &str,
) -> anyhow::Result<Vec<(String, i64)>> {
    let query = "select directory_id,project_id from project_directories where principal_id=$1";
    Ok({
        let pool = database.pool();
        sqlx::query_as(query)
            .bind(principal_id)
            .fetch_all(pool)
            .await?
    })
}

/// Project choices with their registered directory, for automatic selection.
pub async fn choices(
    database: &Database,
    principal_id: &str,
    id: Option<i64>,
) -> anyhow::Result<Vec<ProjectSelection>> {
    let query = "select p.id,substr(p.title,1,256),substr(p.location,1,4096),w.id,w.label,w.path from projects p left join project_owners o on o.project_id=p.id left join project_directories d on d.project_id=p.id and d.principal_id=$1 left join workspaces w on w.id=d.directory_id and w.principal_id=$1 where (o.principal_id is null or o.principal_id=$1) and p.id=coalesce($2,p.id) and ($2 is not null or p.forgotten=0) order by p.id";
    let rows: Vec<(
        i64,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    )> = {
        let pool = database.pool();
        sqlx::query_as(query)
            .bind(principal_id)
            .bind(id)
            .fetch_all(pool)
            .await?
    };
    Ok(rows
        .into_iter()
        .map(
            |(id, title, location, directory, label, path)| ProjectSelection {
                record: Some(StoredProject {
                    id,
                    title,
                    location,
                }),
                directory: match (directory, label, path) {
                    (Some(directory), Some(label), Some(path)) => {
                        Some(kanto_contracts::projects::ProjectDirectory {
                            id: directory,
                            label,
                            path,
                            record_id: Some(id),
                        })
                    }
                    _ => None,
                },
            },
        )
        .collect())
}

/// The project a principal's directory link already points at.
pub async fn linked_project(
    tx: &mut Transaction<'_>,
    principal_id: &str,
    directory_id: &str,
) -> anyhow::Result<Option<i64>> {
    with_transaction!(tx, |conn| Ok(sqlx::query_scalar(
        "select project_id from project_directories where principal_id=$1 and directory_id=$2",
    )
    .bind(principal_id)
    .bind(directory_id)
    .fetch_optional(&mut **conn)
    .await?))
}

/// Insert a project and its owner in one step.
pub async fn create_owned_project(
    tx: &mut Transaction<'_>,
    title: &str,
    location: &str,
    principal_id: &str,
) -> anyhow::Result<i64> {
    let insert = "insert into projects(title,location) values($1,$2)";
    let owner = "insert into project_owners(project_id,principal_id) values($1,$2)";
    let id = {
        let conn = tx.transaction_mut();
        let id = sqlx::query(insert)
            .bind(title)
            .bind(location)
            .execute(&mut **conn)
            .await?
            .last_insert_rowid();
        sqlx::query(owner)
            .bind(id)
            .bind(principal_id)
            .execute(&mut **conn)
            .await?;
        id
    };
    tx.publish(
        principal_id,
        AppEvent::DataChanged {
            domain: ChangeDomain::Sidebar,
        },
    );
    Ok(id)
}

/// Compare and set both sides of an owned link without changing any references.
pub(crate) async fn forget_owned_project(
    tx: &mut Transaction<'_>,
    principal: &str,
    project: &SavedProjectIdentity,
) -> anyhow::Result<Option<bool>> {
    let conn = tx.transaction_mut();
    let flags: Option<(i64, i64)> = sqlx::query_as(
        "select p.forgotten,w.forgotten from projects p
         join project_owners o on o.project_id=p.id and o.principal_id=$2
         join project_directories d on d.project_id=p.id and d.principal_id=o.principal_id
         join workspaces w on w.id=d.directory_id and w.principal_id=d.principal_id
         join users u on u.id=d.principal_id and u.enabled=true and u.role='admin'
         where p.id=$1 and w.id=$3",
    )
    .bind(project.project_id)
    .bind(principal)
    .bind(&project.directory_id)
    .fetch_optional(&mut **conn)
    .await?;
    match flags {
        Some((1, 1)) => return Ok(Some(false)),
        Some((0, 0)) => {}
        _ => return Ok(None),
    }
    sqlx::query("update projects set forgotten=1 where id=$1")
        .bind(project.project_id)
        .execute(&mut **conn)
        .await?;
    sqlx::query("update workspaces set forgotten=1 where id=$1 and principal_id=$2")
        .bind(&project.directory_id)
        .bind(principal)
        .execute(&mut **conn)
        .await?;
    sqlx::query("delete from workspace_selections where principal_id=$1 and workspace_id=$2")
        .bind(principal)
        .bind(&project.directory_id)
        .execute(&mut **conn)
        .await?;
    Ok(Some(true))
}

/// Rename just the project record if the exact owned link and title still match.
pub(crate) async fn rename_owned_project(
    tx: &mut Transaction<'_>,
    principal_id: &str,
    project: &SavedProjectIdentity,
    expected_title: &str,
    title: &str,
) -> anyhow::Result<Option<ProjectSelection>> {
    let conn = tx.transaction_mut();
    let row: Option<(String, Option<String>)> = sqlx::query_as(
        "update projects set title=$5 where id=$1 and title=$4
           and exists(select 1 from project_owners where project_id=$1 and principal_id=$2)
           and exists(select 1 from project_directories d
                      join workspaces w on w.id=d.directory_id and w.principal_id=d.principal_id
                      join users u on u.id=d.principal_id and u.enabled=true and u.role='admin'
                      where d.project_id=$1 and d.principal_id=$2 and d.directory_id=$3)
         returning title,location",
    )
    .bind(project.project_id)
    .bind(principal_id)
    .bind(&project.directory_id)
    .bind(expected_title)
    .bind(title)
    .fetch_optional(&mut **conn)
    .await?;
    let Some((title, location)) = row else {
        return Ok(None);
    };
    let (label, path) = sqlx::query_as("select label,path from workspaces where id=$1")
        .bind(&project.directory_id)
        .fetch_one(&mut **conn)
        .await?;
    Ok(Some(ProjectSelection {
        record: Some(StoredProject {
            id: project.project_id,
            title,
            location,
        }),
        directory: Some(ProjectDirectory {
            id: project.directory_id.clone(),
            label,
            path,
            record_id: Some(project.project_id),
        }),
    }))
}

/// `(title, location)` of a project the principal may still use.
pub async fn authorized_project(
    tx: &mut Transaction<'_>,
    id: i64,
    principal_id: &str,
) -> anyhow::Result<Option<(String, Option<String>)>> {
    with_transaction!(tx, |conn| {
        Ok(
        sqlx::query_as(
            "select p.title,p.location from projects p left join project_owners o on o.project_id=p.id where p.id=$1 and (o.principal_id is null or o.principal_id=$2)",
        )
        .bind(id)
        .bind(principal_id)
        .fetch_optional(&mut **conn)
        .await?
    )
    })
}

pub async fn bind_directory(
    tx: &mut Transaction<'_>,
    principal_id: &str,
    project_id: i64,
    directory_id: &str,
) -> anyhow::Result<()> {
    with_transaction!(tx, |conn| {
        sqlx::query("insert into project_directories(principal_id,project_id,directory_id) values($1,$2,$3) on conflict(principal_id,project_id) do update set directory_id=excluded.directory_id")
            .bind(principal_id)
            .bind(project_id)
            .bind(directory_id)
            .execute(&mut **conn)
            .await?;
        Ok(())
    })
}

pub async fn set_selected_workspace(
    tx: &mut Transaction<'_>,
    principal_id: &str,
    directory_id: &str,
) -> anyhow::Result<()> {
    with_transaction!(tx, |conn| {
        let changed = sqlx::query("insert into workspace_selections(principal_id,workspace_id)
            select $1,$2 where exists(select 1 from workspaces where id=$2 and principal_id=$1 and forgotten=0)
            on conflict(principal_id) do update set workspace_id=excluded.workspace_id")
            .bind(principal_id)
            .bind(directory_id)
            .execute(&mut **conn)
            .await?.rows_affected();
        anyhow::ensure!(changed == 1, "The project is no longer in the list.");
        Ok(())
    })
}

pub async fn clear_selected_workspace(
    tx: &mut Transaction<'_>,
    principal_id: &str,
) -> anyhow::Result<()> {
    with_transaction!(tx, |conn| {
        sqlx::query("delete from workspace_selections where principal_id=$1")
            .bind(principal_id)
            .execute(&mut **conn)
            .await?;
        Ok(())
    })
}

/// The saved secret names of a project record. Unreadable or missing lists read
/// as empty, so no saved secret becomes usable by accident.
pub async fn secret_names(database: &Database, project_id: i64) -> anyhow::Result<Vec<String>> {
    let raw: Option<String> = sqlx::query_scalar("select secrets from projects where id=$1")
        .bind(project_id)
        .fetch_optional(database.pool())
        .await?;
    Ok(raw
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default())
}

/// Replace a project's saved secret names for its owner only. Returns false when
/// the principal does not own the project.
pub async fn set_secret_names(
    database: &Database,
    principal_id: &str,
    project_id: i64,
    names: &[String],
) -> anyhow::Result<bool> {
    let mut tx = database.write_transaction().await?;
    let changed = sqlx::query("update projects set secrets=$3 where id=$2 and exists(select 1 from project_owners where project_id=$2 and principal_id=$1)")
        .bind(principal_id)
        .bind(project_id)
        .bind(serde_json::to_string(names)?)
        .execute(&mut **tx.transaction_mut())
        .await?
        .rows_affected();
    tx.commit().await?;
    Ok(changed == 1)
}

pub(crate) mod chat_workspace;
