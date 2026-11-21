//! Discord API/Gateway v10, JSON/uncompressed. Mention/DM text works without
//! privileged MESSAGE_CONTENT. Permission overwrites follow Discord's order.
use super::*;
const API: &str = "https://discord.com/api/v10";
fn get(http: &ConnectorTransport, credentials: &Credentials, path: &str) -> ConnectorRequest {
    http.get(format!("{API}{path}"))
        .header("Authorization", format!("Bot {}", credentials.bot))
}
async fn read(
    http: &ConnectorTransport,
    credentials: &Credentials,
    path: &str,
) -> anyhow::Result<Value> {
    Ok(metadata_request(get(http, credentials, path)).await?.0)
}
pub(crate) async fn check(
    http: &ConnectorTransport,
    credentials: &Credentials,
) -> anyhow::Result<Metadata> {
    let me = read(http, credentials, "/users/@me").await?;
    anyhow::ensure!(me["bot"] == true, "Discord credential is not a bot.");
    let user_id = id(&me, "id")?;
    Ok(Metadata { identity: user_id.clone(), user_id, app_id: None, username: me["username"].as_str().map(str::to_owned), scopes: vec![],
        explanation: "Discord bot identity verified. This adapter requests unprivileged guild/DM message intents; only direct/mentioned text is supported. Current channel/role grants are checked before send. No post.".into() })
}
fn bits(value: &Value) -> u64 {
    value
        .as_str()
        .and_then(|v| v.parse().ok())
        .or_else(|| value.as_u64())
        .unwrap_or(0)
}
pub(crate) fn permissions(
    guild: &str,
    bot: &str,
    roles: &[Value],
    member: &Value,
    channel: &Value,
) -> u64 {
    let member_roles: Vec<&str> = member["roles"]
        .as_array()
        .map(|rs| rs.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut permission = roles
        .iter()
        .filter(|role| {
            role["id"] == guild
                || role["id"]
                    .as_str()
                    .is_some_and(|id| member_roles.contains(&id))
        })
        .fold(0, |a, role| a | bits(&role["permissions"]));
    if permission & 8 != 0 {
        return u64::MAX;
    } // Platform admin, never Kanto admin.
    let overwrites = channel["permission_overwrites"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if let Some(everyone) = overwrites
        .iter()
        .find(|o| o["id"] == guild && o["type"] == 0)
    {
        permission = (permission & !bits(&everyone["deny"])) | bits(&everyone["allow"]);
    }
    let (mut deny, mut allow) = (0, 0);
    for o in &overwrites {
        if o["type"] == 0
            && o["id"]
                .as_str()
                .is_some_and(|id| member_roles.contains(&id))
        {
            deny |= bits(&o["deny"]);
            allow |= bits(&o["allow"]);
        }
    }
    permission = (permission & !deny) | allow;
    if let Some(own) = overwrites.iter().find(|o| o["type"] == 1 && o["id"] == bot) {
        permission = (permission & !bits(&own["deny"])) | bits(&own["allow"]);
    }
    permission
}
pub(crate) async fn permit(
    http: &ConnectorTransport,
    credentials: &Credentials,
    metadata: &Metadata,
    destination: &ExternalDestination,
) -> anyhow::Result<()> {
    let target = destination
        .thread_id
        .as_ref()
        .unwrap_or(&destination.conversation_id);
    let mut channel = read(http, credentials, &format!("/channels/{target}")).await?;
    anyhow::ensure!(
        channel["id"] == target.as_str(),
        "Discord channel identity mismatch."
    );
    if destination.direct {
        anyhow::ensure!(
            destination.source_id == metadata.user_id
                && destination.thread_id.is_none()
                && channel["type"] == 1,
            "Discord destination is not an authorized bot DM."
        );
        return Ok(());
    }
    anyhow::ensure!(
        channel["guild_id"] == destination.source_id,
        "Discord channel belongs to another guild."
    );
    if destination.thread_id.is_some() {
        anyhow::ensure!(
            channel["parent_id"] == destination.conversation_id
                && matches!(channel["type"].as_i64(), Some(10 | 11 | 12))
                && channel["thread_metadata"]["archived"] != true
                && channel["thread_metadata"]["locked"] != true,
            "Discord thread is unavailable, archived or belongs to another parent."
        );
        if channel["type"] == 12 {
            read(
                http,
                credentials,
                &format!("/channels/{target}/thread-members/@me"),
            )
            .await?;
        }
        channel = read(
            http,
            credentials,
            &format!("/channels/{}", destination.conversation_id),
        )
        .await?;
    }
    let roles = read(
        http,
        credentials,
        &format!("/guilds/{}/roles", destination.source_id),
    )
    .await?;
    let roles = roles
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("Discord role metadata is invalid."))?;
    let member = read(
        http,
        credentials,
        &format!(
            "/guilds/{}/members/{}",
            destination.source_id, metadata.user_id
        ),
    )
    .await?;
    anyhow::ensure!(
        member["pending"] != true && member["communication_disabled_until"].is_null(),
        "Discord bot membership is pending or timed out."
    );
    let permission = permissions(
        &destination.source_id,
        &metadata.user_id,
        roles,
        &member,
        &channel,
    );
    let send = if destination.thread_id.is_some() {
        1u64 << 38
    } else {
        1u64 << 11
    };
    anyhow::ensure!(
        permission & (1 << 10) != 0 && permission & send != 0,
        "Discord bot lacks View Channel/Send Messages permission in this destination."
    );
    Ok(())
}
pub(crate) async fn send(
    http: &ConnectorTransport,
    credentials: &Credentials,
    destination: &ExternalDestination,
    text: &str,
    operation: &str,
) -> SendOutcome {
    let target = destination
        .thread_id
        .as_ref()
        .unwrap_or(&destination.conversation_id);
    // nonce uniqueness is only a few minutes; it does NOT justify crash retries.
    let nonce = &operation[operation.len().saturating_sub(24)..];
    send_request(http.post(format!("{API}/channels/{target}/messages")).header("Authorization", format!("Bot {}", credentials.bot))
        .json(&json!({"content":text,"allowed_mentions":{"parse":[]},"nonce":nonce,"enforce_nonce":true})), ConnectorService::Discord).await
}
pub(crate) fn parse(
    value: &Value,
    metadata: &Metadata,
    thread_parent: Option<&str>,
) -> Option<VerifiedMessage> {
    if value["author"]["bot"] == true || value.get("webhook_id").is_some() {
        return None;
    }
    let channel = id(value, "channel_id").ok()?;
    let guild = value["guild_id"].as_str().map(str::to_owned);
    let direct = guild.is_none();
    let destination = ExternalDestination {
        source_id: guild.unwrap_or_else(|| metadata.user_id.clone()),
        conversation_id: thread_parent.unwrap_or(&channel).to_owned(),
        thread_id: thread_parent.map(|_| channel.clone()),
        direct,
    };
    let mentioned = value["mentions"]
        .as_array()
        .is_some_and(|mentions| mentions.iter().any(|m| m["id"] == metadata.user_id))
        || value["referenced_message"]["author"]["id"] == metadata.user_id;
    Some(VerifiedMessage {
        event_id: id(value, "id").ok()?,
        sender_id: id(&value["author"], "id").ok()?,
        destination,
        text: value["content"].as_str()?.into(),
        mentioned,
    })
}
pub(crate) async fn listen(
    runtime: &ConnectorRuntime,
    http: &ConnectorTransport,
    record: &db::ConnectionRecord,
    binding: i64,
    credentials: &Credentials,
    metadata: &Metadata,
    mut stop: tokio::sync::watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let gateway = read(http, credentials, "/gateway/bot").await?;
    anyhow::ensure!(
        gateway["shards"].as_i64() == Some(1),
        "Discord required sharding is unsupported by this connector."
    );
    let mut cursor: Value = serde_json::from_str(&record.cursor)?;
    let resume = cursor["session_id"].as_str().is_some() && cursor["seq"].as_i64().is_some();
    anyhow::ensure!(resume || gateway["session_start_limit"]["remaining"].as_i64().is_some_and(|s| s>0),"Discord Identify session-start capacity is exhausted; reconnect after the platform reset. Resume does not consume an Identify.");
    let base = if resume {
        cursor["resume_url"].as_str()
    } else {
        gateway["url"].as_str()
    }
    .ok_or_else(|| anyhow::anyhow!("Discord omitted Gateway URL."))?;
    let mut socket = socket(
        http,
        &format!("{}/?v=10&encoding=json", base.trim_end_matches('/')),
        false,
    )
    .await?;
    let hello = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        socket_next(http, &mut socket),
    )
    .await
    .map_err(|_| anyhow::anyhow!("Discord Hello timed out."))??
    .ok_or_else(|| anyhow::anyhow!("Discord Gateway closed before Hello."))?;
    let hello = wire(hello)?.ok_or_else(|| anyhow::anyhow!("Discord omitted Hello."))?;
    let interval = hello["d"]["heartbeat_interval"]
        .as_u64()
        .filter(|v| (1000..=120000).contains(v))
        .ok_or_else(|| anyhow::anyhow!("Discord heartbeat interval is invalid."))?;
    anyhow::ensure!(hello["op"] == 10, "Discord did not send Gateway Hello.");
    if resume {
        socket_json(http, &mut socket, json!({"op":6,"d":{"token":credentials.bot,"session_id":cursor["session_id"],"seq":cursor["seq"]}})).await?;
    } else {
        socket_json(http, &mut socket, json!({"op":2,"d":{"token":credentials.bot,"intents":1|512|4096,"properties":{"os":"linux","browser":"Kanto","device":"Kanto"}}})).await?;
    }
    let jitter = rand::random::<u64>() % interval;
    let mut heartbeat = tokio::time::interval_at(
        tokio::time::Instant::now() + std::time::Duration::from_millis(jitter),
        std::time::Duration::from_millis(interval),
    );
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ack = true;
    loop {
        tokio::select! {
            biased;
            _ = stop.changed() => { let _ = socket.close(None).await; return Ok(()); },
            _ = heartbeat.tick() => {
                anyhow::ensure!(ack, "Discord heartbeat was not acknowledged; reconnect/resume required.");
                socket_json(http, &mut socket, json!({"op":1,"d":cursor["seq"]})).await?; ack = false;
            },
            frame = socket_next(http, &mut socket) => {
                let frame = frame?.ok_or_else(|| anyhow::anyhow!("Discord Gateway disconnected."))?;
                // 4007 (invalid sequence) and 4009 (session timed out) cannot be resumed.
                // Forget the saved session and sequence so the next start identifies again.
                if let Message::Close(Some(close)) = &frame {
                    if matches!(u16::from(close.code), 4007 | 4009) {
                        cursor = json!({});
                        runtime.receive(record, binding, None, &cursor.to_string()).await?;
                    }
                }
                let Some(value) = wire(frame)? else { continue; };
                match value["op"].as_i64() {
                    Some(11) => ack = true,
                    Some(1) => { socket_json(http, &mut socket, json!({"op":1,"d":cursor["seq"]})).await?; },
                    Some(7) => anyhow::bail!("Discord requested reconnect/resume."),
                    Some(9) => {
                        if value["d"] == false { cursor = json!({}); runtime.receive(record, binding, None, &cursor.to_string()).await?; }
                        anyhow::bail!("Discord Gateway session is invalid; bounded reconnect required.");
                    },
                    Some(0) => {
                        if value["t"] == "READY" {
                            anyhow::ensure!(value["d"]["user"]["id"] == metadata.user_id, "Discord READY identity mismatch.");
                            cursor["session_id"] = json!(id(&value["d"], "session_id")?);
                            cursor["resume_url"] = json!(value["d"]["resume_gateway_url"].as_str().ok_or_else(|| anyhow::anyhow!("Discord omitted resume URL."))?);
                            db::listener_status(&runtime.database, &record.definition.id, record.definition.revision, binding, ConnectorStatus::Connected, "Discord Gateway READY; mention/DM text only, no unrelated history.").await?;
                        }
                        if value["t"] == "RESUMED" { db::listener_status(&runtime.database, &record.definition.id, record.definition.revision, binding, ConnectorStatus::Connected, "Discord Gateway resumed from committed cursor.").await?; }
                        cursor["seq"] = json!(value["s"].as_i64().ok_or_else(|| anyhow::anyhow!("Discord omitted dispatch sequence."))?);
                        let message = if value["t"] == "MESSAGE_CREATE" {
                            let channel = id(&value["d"], "channel_id")?;
                            let parent = record.definition.draft.access.destinations.iter().find(|d| d.thread_id.as_ref() == Some(&channel)).map(|d| d.conversation_id.as_str());
                            if value["d"]["author"]["id"] == metadata.user_id && value["d"]["author"]["bot"] == true {
                                if let (Some(nonce), Some(external), Some(text)) = (value["d"]["nonce"].as_str(),value["d"]["id"].as_str(),value["d"]["content"].as_str()) {
                                    let direct = value["d"]["guild_id"].is_null();
                                    let destination = ExternalDestination { source_id:value["d"]["guild_id"].as_str().unwrap_or(&metadata.user_id).into(),conversation_id:parent.unwrap_or(&channel).into(),thread_id:parent.map(|_|channel.clone()),direct };
                                    runtime.observe_delivery(record,binding,&destination,nonce,external,text).await?;
                                }
                            }
                            let valid_thread = if let Some(parent) = parent {
                                let thread = read(http,credentials,&format!("/channels/{channel}")).await?;
                                thread["parent_id"] == parent && thread["guild_id"] == value["d"]["guild_id"]
                            } else { true };
                            if valid_thread { parse(&value["d"], metadata, parent) } else { None }
                        } else { None };
                        runtime.receive(record, binding, message, &cursor.to_string()).await?;
                    },
                    _ => {},
                }
            },
        }
    }
}
