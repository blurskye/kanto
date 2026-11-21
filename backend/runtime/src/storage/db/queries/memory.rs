//! Memory storage: the baseline schema, versioned records, visibility and search
//! reads, mutation replay and embedding jobs. Settings live in
//! `settings_context_memory`, which owns the revision checks.
use crate::memory::{parse_memory_kind, parse_memory_lifecycle, parse_memory_scope};
use crate::storage::{db::Database, unix_timestamp};
use kanto_contracts::memory::{MemoryLifecycle, StoredMemory};

pub(crate) mod original_operations;
pub(crate) mod provider_embeddings;

/// Columns of every memory read, in the order `MemoryRow` decodes them.
macro_rules! memory_columns {
    () => {
        "m.id,m.version,m.scope_kind,m.scope_id,m.owner_id,m.title,m.folder,m.kind,m.applies_when,m.content,m.pinned,m.lifecycle,m.provenance_json,m.sources_json,m.desired_embedding_space,m.updated_at"
    };
}

/// Joins each record to its latest version.
macro_rules! latest_version {
    () => {
        "join (select id,max(version) version from memory_versions group by id) latest on latest.id=m.id and latest.version=m.version"
    };
}

/// What one principal's chat can see: its user-scope memories, this chat's session
/// and its project. `$1` is the principal and `$2` the chat.
macro_rules! visible_to_chat {
    () => {
        "((m.scope_kind='user' and m.owner_id=$1) or (m.scope_kind='session' and m.scope_id=$2) or (m.scope_kind='workspace' and m.scope_id=(select project_id from chats where id=$2)))"
    };
}

/// Case-insensitive text match of a query over title, folder, when and content.
/// `$3` is the query; an empty query matches everything.
macro_rules! text_matches {
    () => {
        "($3='' or instr(unicode_lower(m.title),unicode_lower($3))>0 or instr(unicode_lower(m.folder),unicode_lower($3))>0 or instr(unicode_lower(coalesce(m.applies_when,'')),unicode_lower($3))>0 or instr(unicode_lower(m.content),unicode_lower($3))>0)"
    };
}

const LOAD_MEMORY: &str = concat!(
    "select ",
    memory_columns!(),
    " from memory_versions m where m.id=$1 and ($2 is null or m.version=$2) order by m.version desc limit 1"
);
const LIST_VISIBLE: &str = concat!(
    "select ",
    memory_columns!(),
    " from memory_versions m ",
    latest_version!(),
    " where m.lifecycle='active' and ",
    visible_to_chat!(),
    " and ($3=0 or m.pinned=1) order by case m.scope_kind when 'user' then 0 when 'workspace' then 1 else 2 end, m.updated_at desc, m.id limit $4"
);
const VISIBLE_FOLDERS: &str = concat!(
    "select distinct m.folder from memory_versions m ",
    latest_version!(),
    " where m.lifecycle='active' and ",
    visible_to_chat!(),
    " order by m.folder"
);
const LIST_IN_FOLDER: &str = concat!(
    "select ",
    memory_columns!(),
    " from memory_versions m ",
    latest_version!(),
    " where m.lifecycle='active' and ",
    visible_to_chat!(),
    " and m.folder=$3 order by m.updated_at desc, m.id limit $4"
);
const PAGE_VISIBLE: &str = concat!(
    "select ",
    memory_columns!(),
    " from memory_versions m ",
    latest_version!(),
    " where m.lifecycle='active' and ",
    visible_to_chat!(),
    " and ",
    text_matches!(),
    " and ($4 is null or m.id>$4) order by m.id limit $5"
);
/// Where a memory's words are matched: its title, folder, when and content.
macro_rules! search_text {
    () => {
        "unicode_lower(m.title||' '||m.folder||' '||coalesce(m.applies_when,'')||' '||m.content)"
    };
}
/// Whether the memory holds the query word bound at `$n`; an unused slot is NULL.
macro_rules! holds_word {
    ($n:literal) => {
        concat!(
            "($",
            $n,
            " is not null and instr(",
            search_text!(),
            ",unicode_lower(coalesce($",
            $n,
            ",'')))>0)"
        )
    };
}
/// The search read. `$3` is a folder subtree, `$4` the limit, `$5..=$16` the
/// query's words (`MAX_SEARCH_TERMS`, NULL when unused) and `$17` is 1 for a
/// session-only search. Memories that hold any word match; those holding more
/// come first, then the newest.
macro_rules! search_by_words {
    () => {
        concat!(
            "select ",
            memory_columns!(),
            " from memory_versions m ",
            latest_version!(),
            " where m.lifecycle='active' and ",
            visible_to_chat!(),
            " and ($3='' or m.folder=$3 or substr(m.folder,1,length($3)+1)=$3||'/')",
            " and ($17=0 or m.scope_kind='session')",
            " and (",
            holds_word!(5),
            " or ",
            holds_word!(6),
            " or ",
            holds_word!(7),
            " or ",
            holds_word!(8),
            " or ",
            holds_word!(9),
            " or ",
            holds_word!(10),
            " or ",
            holds_word!(11),
            " or ",
            holds_word!(12),
            " or ",
            holds_word!(13),
            " or ",
            holds_word!(14),
            " or ",
            holds_word!(15),
            " or ",
            holds_word!(16),
            ") order by (",
            holds_word!(5),
            " + ",
            holds_word!(6),
            " + ",
            holds_word!(7),
            " + ",
            holds_word!(8),
            " + ",
            holds_word!(9),
            " + ",
            holds_word!(10),
            " + ",
            holds_word!(11),
            " + ",
            holds_word!(12),
            " + ",
            holds_word!(13),
            " + ",
            holds_word!(14),
            " + ",
            holds_word!(15),
            " + ",
            holds_word!(16),
            ") desc, m.updated_at desc, m.id limit $4"
        )
    };
}
/// The search read for an empty query: everything visible, newest first.
const SEARCH_ALL: &str = concat!(
    "select ",
    memory_columns!(),
    " from memory_versions m ",
    latest_version!(),
    " where m.lifecycle='active' and ",
    visible_to_chat!(),
    " and ($3='' or m.folder=$3 or substr(m.folder,1,length($3)+1)=$3||'/')",
    " and ($17=0 or m.scope_kind='session')",
    " order by m.updated_at desc, m.id limit $4"
);
const SEARCH_BY_WORDS: &str = search_by_words!();
const MAX_SEARCH_TERMS: usize = 12;
const FILLER_WORDS: &[&str] = &[
    "a", "about", "am", "an", "and", "are", "as", "at", "be", "by", "can", "did", "do", "does",
    "for", "i", "in", "is", "it", "its", "know", "me", "my", "of", "on", "or", "tell", "that",
    "the", "this", "to", "was", "what", "which",
];
const INDEX_COUNTS_VISIBLE: &str = concat!(
    "select j.state,count(*) from embedding_jobs j join memory_versions m on m.id=j.memory_id and m.version=j.memory_version ",
    latest_version!(),
    " where m.lifecycle='active' and ",
    visible_to_chat!(),
    " and j.action='upsert' and j.embedding_space=(select embedding_descriptor from memory_settings where id=1) group by j.state"
);

#[derive(sqlx::FromRow)]
struct MemoryRow {
    id: String,
    version: i64,
    scope_kind: String,
    scope_id: i64,
    owner_id: String,
    title: String,
    folder: String,
    kind: String,
    applies_when: Option<String>,
    content: String,
    pinned: bool,
    lifecycle: String,
    provenance_json: String,
    sources_json: String,
    desired_embedding_space: Option<String>,
    updated_at: String,
}

#[derive(Debug, sqlx::FromRow)]
pub struct EmbeddingJobRow {
    pub id: String,
    pub memory_id: String,
    pub memory_version: i64,
    pub embedding_space: String,
    pub action: String,
    pub folder: String,
    pub applies_when: Option<String>,
    pub title: String,
    pub content: String,
}

pub async fn migrate_memory(database: &Database) -> anyhow::Result<()> {
    crate::storage::db::migrations::memory::migrate(database).await
}

/// Latest or exact version of one record, read outside any writer.
pub async fn load_memory(
    database: &Database,
    id: &str,
    version: Option<u64>,
) -> anyhow::Result<Option<StoredMemory>> {
    let version = version.map(i64::try_from).transpose()?;
    let row: Option<MemoryRow> = sqlx::query_as(LOAD_MEMORY)
        .bind(id)
        .bind(version)
        .fetch_optional(database.pool())
        .await?;
    row.map(decode).transpose()
}
/// Exact historical result read in the original writer/read snapshot.
pub(crate) async fn load_memory_in(
    tx: &mut crate::storage::db::Transaction<'_>,
    id: &str,
    version: Option<u64>,
) -> anyhow::Result<Option<StoredMemory>> {
    let version = version.map(i64::try_from).transpose()?;
    let row: Option<MemoryRow> = sqlx::query_as(LOAD_MEMORY)
        .bind(id)
        .bind(version)
        .fetch_optional(&mut **tx.transaction_mut())
        .await?;
    row.map(decode).transpose()
}

/// SAME original memory writer: version CAS, mutation and embedding queue are
/// committed by the domain with its journal, never by this helper.
pub(crate) async fn persist_memory_in(
    tx: &mut crate::storage::db::Transaction<'_>,
    memory: &StoredMemory,
    mutation: &str,
    hash: &str,
) -> anyhow::Result<StoredMemory> {
    let previous: Option<i64> =
        sqlx::query_scalar("select max(version) from memory_versions where id=$1")
            .bind(&memory.id)
            .fetch_one(&mut **tx.transaction_mut())
            .await?;
    anyhow::ensure!(
        previous.unwrap_or(0).checked_add(1) == Some(i64::try_from(memory.version)?),
        "Memory version changed."
    );
    persist_common_sqlite(tx.transaction_mut(), memory, mutation, hash).await?;
    load_memory_in(tx, &memory.id, Some(memory.version))
        .await?
        .ok_or_else(|| anyhow::anyhow!("Memory result is unavailable."))
}

/// Active latest versions a principal's chat can see. Pinned-only reads feed the
/// run profile; the order is user scope, then project, then session, newest first.
pub(crate) async fn list_visible(
    database: &Database,
    owner: &str,
    chat_id: i64,
    pinned_only: bool,
    limit: usize,
) -> anyhow::Result<Vec<StoredMemory>> {
    let rows: Vec<MemoryRow> = sqlx::query_as(LIST_VISIBLE)
        .bind(owner)
        .bind(chat_id)
        .bind(i64::from(pinned_only))
        .bind(limit as i64)
        .fetch_all(database.pool())
        .await?;
    rows.into_iter().map(decode).collect()
}

/// Every folder that holds a visible active memory. Folder names are few, so this
/// is not cut by the record scan limit that bounds the memory lists.
pub(crate) async fn visible_folders(
    database: &Database,
    owner: &str,
    chat_id: i64,
) -> anyhow::Result<Vec<String>> {
    let folders: Vec<String> = sqlx::query_scalar(VISIBLE_FOLDERS)
        .bind(owner)
        .bind(chat_id)
        .fetch_all(database.pool())
        .await?;
    Ok(folders)
}

/// Visible active memories filed directly in one folder, newest first.
pub(crate) async fn list_in_folder(
    database: &Database,
    owner: &str,
    chat_id: i64,
    folder: &str,
    limit: usize,
) -> anyhow::Result<Vec<StoredMemory>> {
    let rows: Vec<MemoryRow> = sqlx::query_as(LIST_IN_FOLDER)
        .bind(owner)
        .bind(chat_id)
        .bind(folder)
        .bind(limit as i64)
        .fetch_all(database.pool())
        .await?;
    rows.into_iter().map(decode).collect()
}

/// Cursor page of visible active memories for the Settings list, ordered by ID.
pub(crate) async fn page_visible_in(
    tx: &mut crate::storage::db::Transaction<'_>,
    owner: &str,
    chat_id: i64,
    query: &str,
    after: Option<&str>,
    limit: usize,
) -> anyhow::Result<Vec<StoredMemory>> {
    let rows: Vec<MemoryRow> = sqlx::query_as(PAGE_VISIBLE)
        .bind(owner)
        .bind(chat_id)
        .bind(query)
        .bind(after)
        .bind(limit as i64)
        .fetch_all(&mut **tx.transaction_mut())
        .await?;
    rows.into_iter().map(decode).collect()
}

/// Embedding job states for the visible memories, for the Settings index status.
pub(crate) async fn index_counts_visible_in(
    tx: &mut crate::storage::db::Transaction<'_>,
    owner: &str,
    chat_id: i64,
) -> anyhow::Result<Vec<(String, i64)>> {
    Ok(sqlx::query_as(INDEX_COUNTS_VISIBLE)
        .bind(owner)
        .bind(chat_id)
        .fetch_all(&mut **tx.transaction_mut())
        .await?)
}

/// The words of a query that are worth matching: runs of letters and digits
/// without filler words and single ASCII letters. A query made only of those
/// matches as the whole text instead.
fn search_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    for word in query.split(|c: char| !c.is_alphanumeric()) {
        let lower = word.to_lowercase();
        if word.is_empty()
            || FILLER_WORDS.contains(&lower.as_str())
            || terms.iter().any(|term| term.to_lowercase() == lower)
        {
            continue;
        }
        terms.push(word.to_owned());
    }
    terms.truncate(MAX_SEARCH_TERMS);
    if terms.is_empty() && !query.trim().is_empty() {
        terms.push(query.trim().to_owned());
    }
    terms
}

/// Case-insensitive lexical search over title, folder, applicability and content,
/// restricted to a folder subtree when one is given. A memory matches when it holds
/// any word of the query, so "What is my favourite colour?" finds "Favourite colour
/// is blue". Memories holding more of the words come first, then the newest. A
/// session-only search skips user and project memories before the limit applies.
pub(crate) async fn search_visible(
    database: &Database,
    owner: &str,
    chat_id: i64,
    query: &str,
    folder: Option<&str>,
    limit: usize,
    session_only: bool,
) -> anyhow::Result<Vec<StoredMemory>> {
    let terms = search_terms(query);
    let sql = if terms.is_empty() {
        SEARCH_ALL
    } else {
        SEARCH_BY_WORDS
    };
    let mut search = sqlx::query_as::<_, MemoryRow>(sql)
        .bind(owner)
        .bind(chat_id)
        .bind(folder.unwrap_or_default())
        .bind(limit as i64);
    for slot in 0..MAX_SEARCH_TERMS {
        search = search.bind(terms.get(slot));
    }
    let rows = search
        .bind(session_only as i64)
        .fetch_all(database.pool())
        .await?;
    rows.into_iter().map(decode).collect()
}

pub async fn replay_memory_mutation(
    database: &Database,
    id: &str,
    hash: &str,
) -> anyhow::Result<Option<StoredMemory>> {
    let q = "select request_hash,memory_id,version from memory_mutations where mutation_id=$1";
    let row: Option<(String, String, i64)> = sqlx::query_as(q)
        .bind(id)
        .fetch_optional(database.pool())
        .await?;
    let Some((old, mid, v)) = row else {
        return Ok(None);
    };
    if old != hash {
        anyhow::bail!("Memory mutation id was already used for another request.")
    }
    load_memory(database, &mid, Some(v as u64)).await
}

pub async fn pending_embedding_jobs(
    database: &Database,
    action: &str,
    limit: usize,
) -> anyhow::Result<Vec<EmbeddingJobRow>> {
    let q = "select j.id,j.memory_id,j.memory_version,j.embedding_space,j.action,m.folder,m.applies_when,m.title,m.content from embedding_jobs j join memory_versions m on m.id=j.memory_id and m.version=j.memory_version where not exists(select 1 from memory_embedding_spaces s where s.id=j.embedding_space) and j.state in ('pending','failed') and j.attempts<3 and j.action=$2 and (j.action='delete' or (m.lifecycle='active' and not exists(select 1 from memory_versions later where later.id=m.id and later.version>m.version) and j.embedding_space=(select embedding_descriptor from memory_settings where id=1 and mode in ('direct','agent')))) order by j.created_at,j.id limit $1";
    Ok(sqlx::query_as(q)
        .bind(limit as i64)
        .bind(action)
        .fetch_all(database.pool())
        .await?)
}

pub async fn lease_embedding_job(database: &Database, id: &str) -> anyhow::Result<bool> {
    let now = unix_timestamp()?.to_string();
    let q = "update embedding_jobs set state='leased',attempts=attempts+1,error=null,updated_at=$2 where id=$1 and state in ('pending','failed') and attempts<3 and (action='delete' or (embedding_space=(select embedding_descriptor from memory_settings where id=1 and mode in ('direct','agent')) and exists(select 1 from memory_versions m where m.id=embedding_jobs.memory_id and m.version=embedding_jobs.memory_version and m.lifecycle='active' and not exists(select 1 from memory_versions later where later.id=m.id and later.version>m.version))))";
    let changed = sqlx::query(q)
        .bind(id)
        .bind(&now)
        .execute(database.pool())
        .await?
        .rows_affected();
    Ok(changed == 1)
}

pub(crate) async fn local_embedding_current(database: &Database, id: &str) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar("select exists(select 1 from embedding_jobs j join memory_versions m on m.id=j.memory_id and m.version=j.memory_version join memory_settings s on s.id=1 and s.mode in ('direct','agent') and s.embedding_descriptor=j.embedding_space where j.id=$1 and j.state='leased' and j.action='upsert' and m.lifecycle='active' and not exists(select 1 from memory_versions later where later.id=m.id and later.version>m.version))")
        .bind(id).fetch_one(database.pool()).await?)
}

/// Startup only, under the installation lease: jobs leased by a stopped runtime
/// return to pending, or to failed once they have used every attempt, so a job
/// that keeps crashing the runtime still stops at the claim limit.
pub async fn requeue_leased_embedding_jobs(database: &Database) -> anyhow::Result<u64> {
    let now = unix_timestamp()?.to_string();
    let q = "update embedding_jobs set state=case when attempts<3 then 'pending' else 'failed' end,error=case when attempts<3 then error else 'Interrupted by a runtime restart after the last attempt.' end,updated_at=$1 where state='leased' and not exists(select 1 from memory_embedding_spaces s where s.id=embedding_jobs.embedding_space)";
    let changed = sqlx::query(q)
        .bind(&now)
        .execute(database.pool())
        .await?
        .rows_affected();
    Ok(changed)
}

pub async fn finish_embedding_job(
    database: &Database,
    id: &str,
    generation: Option<&str>,
    error: Option<&str>,
) -> anyhow::Result<()> {
    let now = unix_timestamp()?.to_string();
    let state = if error.is_some() {
        "failed"
    } else {
        "committed"
    };
    let q = "update embedding_jobs set state=$2,vector_generation=$3,error=$4,updated_at=$5 where id=$1";
    sqlx::query(q)
        .bind(id)
        .bind(state)
        .bind(generation)
        .bind(error)
        .bind(&now)
        .execute(database.pool())
        .await?;
    Ok(())
}

fn decode(row: MemoryRow) -> anyhow::Result<StoredMemory> {
    let scope = parse_memory_scope(&row.scope_kind)?;
    Ok(StoredMemory {
        id: row.id,
        version: row.version.max(0) as u64,
        scope,
        scope_id: row.scope_id,
        owner_id: row.owner_id,
        title: row.title,
        folder: row.folder,
        kind: parse_memory_kind(&row.kind)?,
        when: row.applies_when,
        content: row.content,
        pinned: row.pinned,
        lifecycle: parse_memory_lifecycle(&row.lifecycle)?,
        provenance: serde_json::from_str(&row.provenance_json)?,
        sources: serde_json::from_str(&row.sources_json)?,
        desired_embedding_space: row.desired_embedding_space,
        updated_at: row.updated_at,
    })
}

pub(super) async fn persist_common_sqlite(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    m: &StoredMemory,
    mutation: &str,
    hash: &str,
) -> anyhow::Result<()> {
    // A version copied from an older one can carry no space, for example one written
    // before embeddings were turned on. Index it in the selection current at write time.
    let space: Option<String> = match &m.desired_embedding_space {
        Some(space) => Some(space.clone()),
        None => sqlx::query_scalar::<_, Option<String>>(
            "select embedding_descriptor from memory_settings where id=1 and mode in ('direct','agent')",
        )
        .fetch_optional(&mut **tx)
        .await?
        .flatten(),
    };
    let q = "insert into memory_versions(id,version,scope_kind,scope_id,owner_id,title,folder,kind,applies_when,content,pinned,lifecycle,provenance_json,sources_json,desired_embedding_space)values($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)";
    sqlx::query(q)
        .bind(&m.id)
        .bind(m.version as i64)
        .bind(m.scope.as_str())
        .bind(m.scope_id)
        .bind(&m.owner_id)
        .bind(&m.title)
        .bind(&m.folder)
        .bind(m.kind.as_str())
        .bind(&m.when)
        .bind(&m.content)
        .bind(m.pinned)
        .bind(m.lifecycle.as_str())
        .bind(serde_json::to_string(&m.provenance)?)
        .bind(serde_json::to_string(&m.sources)?)
        .bind(&space)
        .execute(&mut **tx)
        .await?;
    sqlx::query("insert into memory_mutations(mutation_id,request_hash,memory_id,version)values($1,$2,$3,$4)").bind(mutation).bind(hash).bind(&m.id).bind(m.version as i64).execute(&mut **tx).await?;
    let action = if m.lifecycle == MemoryLifecycle::Active {
        "upsert"
    } else {
        "delete"
    };
    // A deleted memory may hold vectors in every space it was ever indexed in, so
    // each of those spaces gets a delete job. Spaces come from the jobs that indexed
    // it too, since a reindex records its space there. A live version has one target,
    // the space resolved above from the selection current at write time.
    let spaces: Vec<String> = if action == "delete" {
        sqlx::query_scalar("select embedding_space from embedding_jobs where memory_id=$1 union select desired_embedding_space from memory_versions where id=$1 and desired_embedding_space is not null")
            .bind(&m.id)
            .fetch_all(&mut **tx)
            .await?
    } else {
        space.iter().cloned().collect()
    };
    for space in spaces {
        sqlx::query("insert or ignore into embedding_jobs(id,memory_id,memory_version,embedding_space,action,state)values($1,$2,$3,$4,$5,'pending')").bind(format!("emb_{}_{}_{}_{}", m.id, m.version, action, space)).bind(&m.id).bind(m.version as i64).bind(&space).bind(action).execute(&mut **tx).await?;
    }
    Ok(())
}
