use super::*;

pub(super) async fn compat_gemini_models(
    Extension(principal): Extension<kanto_runtime::identity::Principal>,
    State(state): State<kanto_runtime::storage::installed::DurableStore>,
) -> Result<Json<Value>, ApiError> {
    let mut models = Vec::new();
    for (provider, model) in owned_models(&state, principal.user_id()).await? {
        models.push(json!({
            "name": format!("models/{}/{}", provider, model.id),
            "displayName": model.name,
            "supportedGenerationMethods": ["generateContent", "streamGenerateContent"]
        }));
    }
    Ok(Json(json!({"models": models})))
}

pub(super) async fn compat_gemini_generate(
    Extension(principal): Extension<kanto_runtime::identity::Principal>,
    Path(action): Path<String>,
    State(state): State<kanto_runtime::storage::installed::DurableStore>,
    Extension(resources): Extension<crate::resources::RuntimeResources>,
    Extension(caller): Extension<kanto_runtime::identity::caller::AuthenticatedCaller>,
    headers: HeaderMap,
    Json(raw): Json<Value>,
) -> Result<Response, ApiError> {
    let action = action.trim_start_matches('/');
    let (selected, method) = action
        .rsplit_once(':')
        .ok_or_else(|| bad_request("Gemini model action is invalid"))?;
    if !matches!(method, "generateContent" | "streamGenerateContent") {
        return Err(bad_request("unsupported Gemini model action"));
    }
    let selected = selected.trim_start_matches("models/");
    let (provider_id, model_id) =
        resolve_compat_model(&state, principal.user_id(), selected).await?;
    let lowered = lower_gemini(&raw)?;
    let request = chat_request(&provider_id, &model_id, lowered);
    let result = dispatch_compat(
        &resources,
        &caller,
        &headers,
        &provider_id,
        &model_id,
        request,
    )
    .await?;
    let response = gemini_body(&result);
    if method == "streamGenerateContent" {
        return sse_response(format!("data: {response}\n\n"));
    }
    json_response(response)
}

pub(super) fn gemini_tool_choice(raw: &Value) -> Result<(ToolChoice, bool), ApiError> {
    let config = raw.pointer("/toolConfig/functionCallingConfig");
    let mode = config
        .and_then(|c| c.get("mode"))
        .and_then(Value::as_str)
        .unwrap_or("AUTO");
    match mode {
        "AUTO" => Ok((ToolChoice::Auto, true)),
        "NONE" => Ok((ToolChoice::Auto, false)),
        "ANY" => match items(config.and_then(|c| c.get("allowedFunctionNames"))) {
            [] => Ok((ToolChoice::Required, true)),
            [only] => {
                let name = only
                    .as_str()
                    .ok_or_else(|| bad_request("allowed function names must be text"))?;
                Ok((ToolChoice::Tool(name.into()), true))
            }
            _ => Err(bad_request("only one allowed function name is supported")),
        },
        _ => Err(bad_request("unsupported functionCallingConfig mode")),
    }
}

pub(super) fn lower_gemini(raw: &Value) -> Result<Lowered, ApiError> {
    if let Some(count) = raw.pointer("/generationConfig/candidateCount") {
        if count.as_u64() != Some(1) {
            return Err(bad_request(
                "candidateCount must be the integer 1; only one candidate is supported",
            ));
        }
    }
    let (tool_choice, offer_tools) = gemini_tool_choice(raw)?;
    let mut messages = Vec::new();
    if let Some(system) = raw.get("systemInstruction") {
        messages.push(ChatMessage::text(ChatRole::System, gemini_text(system)?));
    }
    for content in items(raw.get("contents")) {
        let role = match content
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("user")
        {
            "model" => ChatRole::Assistant,
            "user" => ChatRole::User,
            _ => return Err(bad_request("unsupported content role")),
        };
        let mut parts = Vec::new();
        let mut calls = Vec::new();
        let mut results = Vec::new();
        for part in items(content.get("parts")) {
            if let Some(value) = part.get("text").and_then(Value::as_str) {
                parts.push(ChatContentPart::Text {
                    text: value.to_owned(),
                });
            } else if let Some(call) = part.get("functionCall") {
                let name = string_field(call, "name")?;
                calls.push(ToolCall {
                    id: call
                        .get("id")
                        .and_then(Value::as_str)
                        .map_or_else(|| name.clone(), str::to_owned),
                    name,
                    arguments: call.get("args").cloned().unwrap_or_else(|| json!({})),
                });
            } else if let Some(response) = part.get("functionResponse") {
                let name = string_field(response, "name")?;
                results.push(ChatMessage {
                    tool_call_id: Some(
                        response
                            .get("id")
                            .and_then(Value::as_str)
                            .map_or_else(|| name.clone(), str::to_owned),
                    ),
                    tool_name: Some(name),
                    ..ChatMessage::text(
                        ChatRole::Tool,
                        response
                            .get("response")
                            .map(Value::to_string)
                            .unwrap_or_default(),
                    )
                });
            } else if let Some(image) = part.get("inlineData") {
                parts.push(ChatContentPart::Image {
                    media_type: image_media_type(image, "mimeType")?,
                    data: string_field(image, "data")?,
                });
            } else if let Some(file) = part.get("fileData") {
                image_media_type(file, "mimeType")?;
                parts.push(ChatContentPart::ImageUrl {
                    url: string_field(file, "fileUri")?,
                });
            } else {
                return Err(bad_request("unsupported Gemini content part"));
            }
        }
        messages.extend(results);
        let (content, content_parts) = shape_content(parts);
        let turn = ChatMessage {
            content_parts,
            ..ChatMessage::text(role, content)
        };
        if role == ChatRole::Assistant {
            if !turn.content.is_empty() || !turn.content_parts.is_empty() || !calls.is_empty() {
                messages.push(ChatMessage {
                    tool_calls: calls,
                    ..turn
                });
            }
        } else if !turn.content.is_empty() || !turn.content_parts.is_empty() {
            messages.push(turn);
        }
    }
    let config = raw.get("generationConfig");
    let mut fields = Map::new();
    put(
        &mut fields,
        "max_output_tokens",
        config.and_then(|c| c.get("maxOutputTokens")),
    );
    put(
        &mut fields,
        "temperature",
        config.and_then(|c| c.get("temperature")),
    );
    put(&mut fields, "top_p", config.and_then(|c| c.get("topP")));
    put(
        &mut fields,
        "presence_penalty",
        config.and_then(|c| c.get("presencePenalty")),
    );
    put(
        &mut fields,
        "frequency_penalty",
        config.and_then(|c| c.get("frequencyPenalty")),
    );
    let stop = stop_list(config.and_then(|c| c.get("stopSequences")));
    put(&mut fields, "stop", stop.as_ref());
    if config
        .and_then(|c| c.get("responseMimeType"))
        .and_then(Value::as_str)
        == Some("application/json")
    {
        let format = match config.and_then(|c| c.get("responseSchema")) {
            Some(schema) => json!({"kind":"json_schema","name":"response","schema":schema}),
            None => json!({"kind":"json"}),
        };
        put(&mut fields, "format", Some(&format));
    }
    let declarations: Vec<Value> = items(raw.get("tools"))
        .iter()
        .flat_map(|tool| items(tool.get("functionDeclarations")).iter().cloned())
        .collect();
    Ok(Lowered {
        account_id: account_id(raw),
        messages,
        tools: if offer_tools {
            normalize_tools(&declarations)
        } else {
            Vec::new()
        },
        tool_choice,
        thinking_variant: thinking(raw.pointer("/generationConfig/thinkingConfig/thinkingLevel")),
        settings: settings_from(fields)?,
    })
}

pub(super) fn gemini_text(system: &Value) -> Result<String, ApiError> {
    let parts = items(system.get("parts"));
    let mut text = Vec::new();
    for part in parts {
        text.push(string_field(part, "text")?);
    }
    Ok(text.join("\n"))
}

pub(super) fn gemini_body(result: &ChatResponse) -> Value {
    let mut parts = Vec::new();
    if writes_text(result) {
        parts.push(json!({"text": result.text}));
    }
    parts.extend(
        result.tool_calls.iter().map(
            |call| json!({"functionCall":{"id":call.id,"name":call.name,"args":call.arguments}}),
        ),
    );
    if !result.reasoning.is_empty() {
        parts.push(json!({"thought":true,"text":result.reasoning}));
    }
    let reason = match super::openai_chat::chat_finish(result) {
        Some("stop" | "tool_calls") => Some("STOP"),
        Some("length") => Some("MAX_TOKENS"),
        Some("content_filter") => Some("SAFETY"),
        other => other,
    };
    json!({"candidates":[{"content":{"role":"model","parts":parts},"finishReason":reason}],"usageMetadata":result.usage.as_ref().map(|u| json!({"promptTokenCount":u.input_tokens,"candidatesTokenCount":u.output_tokens,"cachedContentTokenCount":u.cache_read_tokens}))})
}
