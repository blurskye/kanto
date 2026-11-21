use super::*;
use crate::storage::db::queries::conversations::sidebar;
use kanto_contracts::conversations::browse::*;

pub async fn page(
    db: &Database,
    principal: &Principal,
    request: &ChatPageRequest,
) -> Result<Option<ChatPage>> {
    anyhow::ensure!(
        principal.is_admin() && request.valid(),
        "Chat browsing is not authorized"
    );
    // Literal substring matching: '%' and '_' in a title are not query operators.
    let needle = format!(
        "%{}%",
        request
            .query
            .trim()
            .to_lowercase()
            .replace('!', "!!")
            .replace('%', "!%")
            .replace('_', "!_")
    );
    let group = match request.group {
        ChatGroup::All => -1,
        ChatGroup::Unassigned => 0,
        ChatGroup::Project(id) => id,
    };
    let cursor = request.after.clone().unwrap_or(ChatCursor {
        bucket: 0,
        position: 0,
        updated_at: String::new(),
        id: 0,
        revision: 0,
    });
    let Some((mut rows, revision)) = sidebar::page_rows(
        db,
        group,
        &needle,
        cursor.id,
        cursor.bucket,
        cursor.position,
        &cursor.updated_at,
        request.after.as_ref().map(|cursor| cursor.revision),
        i64::from(request.limit) + 1,
    )
    .await?
    else {
        return Ok(None);
    };
    let more = rows.len() > usize::from(request.limit);
    rows.truncate(usize::from(request.limit));
    let next = if more {
        rows.last().map(|r| ChatCursor {
            id: r.0,
            updated_at: r.2.clone(),
            bucket: r.4,
            position: r.5,
            revision,
        })
    } else {
        None
    };
    let ids: Vec<i64> = rows.iter().map(|row| row.0).collect();
    let mut bots = crate::storage::db::queries::bots::bot_ids_for(db, &ids).await?;
    let mut stops = sidebar::latest_stops(db, &ids).await?;
    let mut positions = crate::storage::db::queries::conversations::chats::message_positions(
        db,
        Some(principal.user_id()),
        &ids,
    )
    .await?;
    Ok(Some(ChatPage {
        chats: rows
            .into_iter()
            .map(|(id, title, updated_at, project_id, _, _)| {
                let stop = stops.remove(&id);
                let (seen_through, last_message_id) = positions.remove(&id).unwrap_or_default();
                StoredChatSummary {
                    seen_through,
                    last_message_id,
                    id,
                    title,
                    updated_at,
                    project_id,
                    bot_ids: bots.remove(&id).unwrap_or_default(),
                    limited: stop.is_some(),
                    resets_at: stop.as_ref().and_then(|stop| {
                        let kanto_contracts::runs::RunStop::UsageLimit { resets_at, .. } = stop;
                        *resets_at
                    }),
                    stop,
                }
            })
            .collect(),
        next,
        revision,
    }))
}

pub async fn place(
    db: &Database,
    principal: &Principal,
    request: &ChatPlacement,
) -> Result<Option<i64>> {
    anyhow::ensure!(
        principal.is_admin() && request.valid(),
        "Chat organization is not authorized"
    );
    let mut tx = db.transaction().await?;
    sidebar::touch_lock(&mut tx).await?;
    let revision = sidebar::revision(&mut tx).await?;
    if revision != request.revision {
        tx.rollback().await?;
        return Ok(None);
    }
    // Re-rank on an explicit drag, never download this full order to a client.
    let mut ids = sidebar::ordered_ids(&mut tx).await?;
    let Some(from) = ids.iter().position(|id| *id == request.chat_id) else {
        tx.rollback().await?;
        return Ok(None);
    };
    ids.remove(from);
    let Some(anchor) = ids.iter().position(|id| *id == request.anchor_id) else {
        tx.rollback().await?;
        return Ok(None);
    };
    ids.insert(anchor + usize::from(request.after), request.chat_id);
    for (index, id) in ids.iter().enumerate() {
        sidebar::write_position(&mut tx, *id, i64::try_from(index)?).await?;
    }
    sidebar::set_max_chat_id(&mut tx, ids.iter().copied().max().unwrap_or(0)).await?;
    let revision = sidebar::bump_version(&mut tx).await?;
    tx.commit().await?;
    Ok(Some(revision))
}
