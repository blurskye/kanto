use super::*;

fn frame(value: Value) -> String {
    format!("data: {value}\n\n")
}

#[test]
fn multiline_events_wait_for_blank_lines_across_chunk_splits() {
    for newline in ["\n", "\r\n"] {
        let wire = format!("event: message{newline}data: {{\"choices\":[{newline}: comment{newline}data: {{\"delta\":{{\"content\":\"hello\"}}}}]}}{newline}{newline}");
        for split in 0..=wire.len() {
            let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiCompatible, vec![]);
            let mut events = parser.push(&wire[..split]).unwrap();
            events.extend(parser.push(&wire[split..]).unwrap());
            assert_eq!(
                events,
                vec![ChatStreamEvent::Delta {
                    text: "hello".into()
                }]
            );
        }
        let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiCompatible, vec![]);
        assert!(parser
            .push(&format!("data: {{}}{newline}"))
            .unwrap()
            .is_empty());
        let line = format!("data: {}{newline}", " ".repeat(1024));
        let mut rejected = false;
        for _ in 0..=MAX_STREAM_LINE_BYTES / 1024 {
            if parser.push(&line).is_err() {
                rejected = true;
                break;
            }
        }
        assert!(rejected, "unfinished multiline event must be bounded");
        assert!(parser.finish().unwrap().is_empty());
    }
}

#[test]
fn completed_lines_and_pending_tools_are_bounded() {
    let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiCompatible, vec![]);
    assert!(parser
        .push(&format!("data: {}\n", "x".repeat(MAX_STREAM_LINE_BYTES)))
        .is_err());
    for protocol in [
        ModelProtocol::OpenAiCompatible,
        ModelProtocol::OpenAiResponses,
        ModelProtocol::AnthropicMessages,
        ModelProtocol::RadiusMessages,
    ] {
        let argument = |index, text: &str| match protocol {
            ModelProtocol::OpenAiCompatible => {
                json!({"choices":[{"delta":{"tool_calls":[{"index":index,"function":{"arguments":text}}]}}]})
            }
            ModelProtocol::OpenAiResponses => {
                json!({"type":"response.function_call_arguments.delta","output_index":index,"delta":text})
            }
            ModelProtocol::AnthropicMessages => {
                json!({"type":"content_block_delta","index":index,"delta":{"type":"input_json_delta","partial_json":text}})
            }
            _ => json!({"type":"toolcall_delta","contentIndex":index,"delta":text}),
        };
        let mut parser = ProtocolStreamParser::new(protocol, vec![]);
        let fragment = "x".repeat(16 * 1024);
        for _ in 0..MAX_PENDING_TOOL_BYTES / fragment.len() {
            parser.push(&frame(argument(0, &fragment))).unwrap();
        }
        assert!(parser.push(&frame(argument(0, "x"))).is_err());
        assert_eq!(
            parser.tool_calls[&0].arguments.len(),
            MAX_PENDING_TOOL_BYTES
        );
        assert!(parser.finish().unwrap().is_empty());
        let mut parser = ProtocolStreamParser::new(protocol, vec![]);
        for index in 0..MAX_PENDING_TOOL_CALLS {
            parser.push(&frame(argument(index, "x"))).unwrap();
        }
        assert!(parser
            .push(&frame(argument(MAX_PENDING_TOOL_CALLS, "x")))
            .is_err());
        assert_eq!(parser.tool_calls.len(), MAX_PENDING_TOOL_CALLS);
    }
}

#[test]
fn semantic_terminals_stop_input_but_keep_final_usage_and_tools() {
    for (protocol, prefix, terminal) in [
        (
            ModelProtocol::OpenAiCompatible,
            frame(
                json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call","function":{"name":"read","arguments":"{}"}}]},"finish_reason":"tool_calls"}]}),
            ) + &frame(json!({"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":3}})),
            "data: [DONE]\n\n".to_owned(),
        ),
        (
            ModelProtocol::OpenAiResponses,
            frame(json!({"type":"response.output_text.delta","delta":"answer"})),
            frame(
                json!({"type":"response.completed","response":{"usage":{"input_tokens":12,"output_tokens":3}}}),
            ),
        ),
        (
            ModelProtocol::AnthropicMessages,
            frame(
                json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"answer"}}),
            ) + &frame(
                json!({"type":"message_delta","usage":{"input_tokens":12,"output_tokens":3},"delta":{"stop_reason":"end_turn"}}),
            ),
            frame(json!({"type":"message_stop"})),
        ),
        (
            ModelProtocol::RadiusMessages,
            frame(json!({"type":"text_delta","delta":"answer"})),
            frame(
                json!({"type":"done","reason":"stop","message":{"usage":{"input":12,"output":3}}}),
            ),
        ),
    ] {
        let mut parser = ProtocolStreamParser::new(protocol, vec![]);
        let mut events = parser.push(&prefix).unwrap();
        assert!(!parser.is_complete());
        events.extend(
            parser
                .push(&(terminal + "data: {malformed ignored after terminal}\n"))
                .unwrap(),
        );
        assert!(parser.is_complete());
        events.extend(parser.finish().unwrap());
        assert!(events.iter().any(|event| matches!(
            event,
            ChatStreamEvent::Usage {
                input_tokens: Some(12),
                output_tokens: Some(3),
                ..
            }
        )));
        if protocol == ModelProtocol::OpenAiCompatible {
            assert!(events.iter().any(
                |event| matches!(event, ChatStreamEvent::ToolCall { call } if call.id == "call")
            ));
        }
    }
}

#[test]
fn reasoning_fallback_survives_absent_null_and_empty_preferred_fields() {
    for preferred in [None, Some(Value::Null), Some(json!(""))] {
        let mut delta = json!({"reasoning":"思考 🦀 آخر"});
        if let Some(preferred) = preferred {
            delta["reasoning_content"] = preferred;
        }
        let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiCompatible, vec![]);
        let events = parser
            .push(&frame(json!({"choices":[{"delta":delta}]})))
            .unwrap();
        assert!(
            matches!(&events[0], ChatStreamEvent::ThinkingDelta { text } if text == "思考 🦀 آخر")
        );
        let events = parser.finish().unwrap();
        assert!(
            matches!(&events[0], ChatStreamEvent::NativeReplay { items, .. } if items[0]["text"] == "思考 🦀 آخر")
        );
    }
}

#[test]
fn refusals_preserve_public_text_and_prevent_reasoning_promotion() {
    let refusal = "I cannot assist. 抱歉\r\n";
    for reasoning in ["", "private-looking but public thinking"] {
        let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiCompatible, vec![]);
        let mut events = parser
            .push(&frame(
                json!({"choices":[{"delta":{"reasoning_content":reasoning}}]}),
            ))
            .unwrap();
        events.extend(
            parser
                .push(&frame(
                    json!({"choices":[{"delta":{"refusal":refusal},"finish_reason":"stop"}]}),
                ))
                .unwrap(),
        );
        assert!(events.contains(&ChatStreamEvent::Delta {
            text: refusal.into()
        }));
        assert!(events.contains(&ChatStreamEvent::Finish {
            reason: FinishReason::ContentFilter
        }));
        assert!(parser.finish().unwrap().is_empty());
        let response = super::super::extract::normalize_response(ModelProtocol::OpenAiCompatible, &json!({"choices":[{"message":{"refusal":refusal,"reasoning_content":reasoning},"finish_reason":"stop"}]}), &[]).unwrap();
        assert_eq!(response.text, refusal);
        assert_eq!(response.reasoning, reasoning);
        assert_eq!(response.finish_reason, Some(FinishReason::ContentFilter));
        assert!(!response.completed());
    }
    let item = json!({"type":"message","role":"assistant","content":[{"type":"refusal","refusal":refusal}]});
    for streamed in [false, true] {
        let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiResponses, vec![]);
        let mut events = parser
            .push(&frame(
                json!({"type":"response.reasoning_summary_text.delta","delta":"思考"}),
            ))
            .unwrap();
        if streamed {
            events.extend(
                parser
                    .push(&frame(
                        json!({"type":"response.refusal.delta","delta":refusal}),
                    ))
                    .unwrap(),
            );
        }
        events.extend(
            parser
                .push(&frame(
                    json!({"type":"response.output_item.done","output_index":0,"item":item}),
                ))
                .unwrap(),
        );
        events.extend(parser.push(&frame(json!({"type":"response.completed","response":{"status":"completed","output":[item]}}))).unwrap());
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, ChatStreamEvent::Delta { text } if text == refusal))
                .count(),
            1
        );
        assert!(events.contains(&ChatStreamEvent::Finish {
            reason: FinishReason::ContentFilter
        }));
        assert!(parser.finish().unwrap().is_empty());
    }
    let response = super::super::extract::normalize_response(
        ModelProtocol::OpenAiResponses,
        &json!({"status":"completed","output":[item]}),
        &[],
    )
    .unwrap();
    assert_eq!(response.text, refusal);
    assert_eq!(response.finish_reason, Some(FinishReason::ContentFilter));
}

#[test]
fn provider_error_envelopes_preserve_prefix_and_safe_classification() {
    for (protocol, prefix, error) in [
        (
            ModelProtocol::OpenAiCompatible,
            json!({"choices":[{"delta":{"content":"answer 字"}}]}),
            json!({"error":{"code":"rate_limit_exceeded","message":"secret-token"}}),
        ),
        (
            ModelProtocol::AnthropicMessages,
            json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"answer 字"}}),
            json!({"type":"error","error":{"type":"overloaded_error","message":"secret-token"}}),
        ),
    ] {
        for partial in [false, true] {
            let mut parser = ProtocolStreamParser::new(protocol, vec![]);
            let wire = format!(
                "{}{}",
                if partial {
                    frame(prefix.clone())
                } else {
                    String::new()
                },
                frame(error.clone())
            );
            let headers = vec![crate::providers::HeaderPair {
                name: "authorization".into(),
                value: "Bearer secret-token".into(),
            }];
            let events = parser
                .push(&wire)
                .unwrap()
                .into_iter()
                .map(|event| crate::providers::inference::public_stream_event(event, &headers))
                .collect::<Vec<_>>();
            if partial {
                assert!(events.contains(&ChatStreamEvent::Delta {
                    text: "answer 字".into()
                }));
            }
            assert!(events.iter().any(|event| matches!(event, ChatStreamEvent::Error { message, retryable: true } if message == "[redacted]")));
            assert!(!serde_json::to_string(&events)
                .unwrap()
                .contains("secret-token"));
            assert!(parser.finish().unwrap().is_empty());
        }
    }
}

#[test]
fn anthropic_final_usage_keeps_cache_inclusive_input() {
    for delta in [
        json!({"input_tokens":10,"output_tokens":30,"cache_read_input_tokens":1000,"cache_creation_input_tokens":200}),
        json!({"input_tokens":10,"output_tokens":30}),
        json!({"output_tokens":30}),
    ] {
        let mut parser = ProtocolStreamParser::new(ModelProtocol::AnthropicMessages, vec![]);
        let start = parser.push(&frame(json!({"type":"message_start","message":{"usage":{"input_tokens":10,"cache_read_input_tokens":1000,"cache_creation_input_tokens":200}}}))).unwrap();
        assert!(matches!(
            start[0],
            ChatStreamEvent::Usage {
                input_tokens: Some(1210),
                ..
            }
        ));
        let events = parser
            .push(&frame(json!({"type":"message_delta","usage":delta})))
            .unwrap();
        assert!(matches!(
            events[0],
            ChatStreamEvent::Usage {
                input_tokens: Some(1210) | None,
                output_tokens: Some(30),
                cache_read_tokens: Some(1000),
                cache_write_tokens: Some(200)
            }
        ));
    }
}

#[test]
fn incomplete_responses_keep_reported_usage_before_failed_finish() {
    for kind in ["response.incomplete", "response.done", "response.failed"] {
        let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiResponses, vec![]);
        let events = parser.push(&frame(json!({"type":kind,"response":{"status":if kind == "response.failed" { "failed" } else { "incomplete" },"incomplete_details":{"reason":"max_output_tokens"},"usage":{"input_tokens":123,"output_tokens":456,"input_tokens_details":{"cached_tokens":100}}}}))).unwrap();
        assert!(matches!(
            events[0],
            ChatStreamEvent::Usage {
                input_tokens: Some(123),
                output_tokens: Some(456),
                cache_read_tokens: Some(100),
                ..
            }
        ));
        assert!(events.iter().any(|event| matches!(
            event,
            ChatStreamEvent::Finish {
                reason: FinishReason::Length | FinishReason::Error
            }
        )));
    }
}

#[test]
fn anthropic_replay_appends_many_multilingual_fragments_exactly() {
    let protocol = ModelProtocol::AnthropicMessages;
    let mut capture = replay::Capture::default();
    capture.push(protocol, &json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}})).unwrap();
    capture.push(protocol, &json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}})).unwrap();
    let fragment = "思考 🦀 آخر\r\n";
    for _ in 0..10000 {
        capture.push(protocol, &json!({"type":"content_block_delta","index":0,"delta":{"thinking":fragment,"signature":"sig"}})).unwrap();
        capture
            .push(
                protocol,
                &json!({"type":"content_block_delta","index":1,"delta":{"text":fragment}}),
            )
            .unwrap();
    }
    let event = capture.finish(protocol, &BTreeMap::new()).unwrap().unwrap();
    let ChatStreamEvent::NativeReplay { items, .. } = event else {
        panic!("missing replay")
    };
    assert_eq!(items[0]["thinking"], fragment.repeat(10000));
    assert_eq!(items[0]["signature"], "sig".repeat(10000));
    assert_eq!(items[1]["text"], fragment.repeat(10000));
}

#[test]
fn reasoning_summary_parts_are_separate_paragraphs() {
    let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiResponses, vec![]);
    let mut thinking = String::new();
    for (index, part) in ["**Formulating**", "**Designing**"].into_iter().enumerate() {
        for event in [
            json!({"type":"response.reasoning_summary_part.added","summary_index":index}),
            json!({"type":"response.reasoning_summary_text.delta","summary_index":index,"delta":part}),
        ] {
            for event in parser.push(&frame(event)).unwrap() {
                if let ChatStreamEvent::ThinkingDelta { text } = event {
                    thinking.push_str(&text);
                }
            }
        }
    }
    assert_eq!(thinking, "**Formulating**\n\n**Designing**");
}

#[test]
fn function_call_finish_requires_delivered_tools() {
    for protocol in [
        ModelProtocol::OpenAiCompatible,
        ModelProtocol::AlibabaChatCompletions,
    ] {
        let reason = normalize_finish_reason("function_call");
        assert_eq!(reason, FinishReason::ToolCalls);
        assert!(!crate::providers::inference::framing::completes_turn(
            Some(&reason),
            0
        ));
        let raw = json!({"choices":[{"message":{"tool_calls":[{"id":"c","function":{"name":"read","arguments":"{}"}}]},"delta":{"tool_calls":[{"index":0,"id":"c","function":{"name":"read","arguments":"{}"}}]},"finish_reason":"function_call"}]});
        let mut parser = ProtocolStreamParser::new(protocol, vec![]);
        let mut events = parser.push(&frame(raw.clone())).unwrap();
        events.extend(parser.finish().unwrap());
        let mut framing = crate::providers::inference::framing::StreamFraming::default();
        for event in &events {
            framing.observe(event);
        }
        assert!(framing.successful());
        assert!(
            super::super::extract::normalize_response(protocol, &raw, &[])
                .unwrap()
                .completed()
        );
    }
}

#[test]
fn missing_tool_indexes_route_by_id_across_parallel_batches() {
    let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiCompatible, vec![]);
    parser.push(&frame(json!({"choices":[{"delta":{"tool_calls":[{"id":"a","function":{"name":"read","arguments":"{\"a\":"}},{"id":"b","function":{"name":"write","arguments":"{\"b\":"}}]}}]}))).unwrap();
    parser.push(&frame(json!({"choices":[{"delta":{"tool_calls":[{"id":"b","function":{"arguments":"2}"}},{"id":"a","function":{"arguments":"1}"}}]}}]}))).unwrap();
    let events = parser.finish().unwrap();
    let calls: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            ChatStreamEvent::ToolCall { call } => Some(call),
            _ => None,
        })
        .collect();
    assert_eq!(calls.len(), 2);
    assert_eq!(
        (&calls[0].id, &calls[0].name, &calls[0].arguments),
        (&"a".into(), &"read".into(), &json!({"a":1}))
    );
    assert_eq!(
        (&calls[1].id, &calls[1].name, &calls[1].arguments),
        (&"b".into(), &"write".into(), &json!({"b":2}))
    );
}

#[test]
fn missing_tool_indexes_still_enforce_pending_call_bound() {
    let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiCompatible, vec![]);
    for index in 0..MAX_PENDING_TOOL_CALLS {
        parser.push(&frame(json!({"choices":[{"delta":{"tool_calls":[{"id":format!("c{index}"),"function":{"name":"read"}}]}}]}))).unwrap();
    }
    assert!(parser.push(&frame(json!({"choices":[{"delta":{"tool_calls":[{"id":"overflow","function":{"name":"read"}}]}}]}))).is_err());
}

#[test]
fn missing_tool_identity_rejects_ambiguous_sparse_delta() {
    let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiCompatible, vec![]);
    parser.push(&frame(json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"read"}},{"index":1,"id":"b","function":{"name":"write"}}]}}]}))).unwrap();
    let error = parser
        .push(&frame(
            json!({"choices":[{"delta":{"tool_calls":[{"function":{"arguments":"{}"}}]}}]}),
        ))
        .unwrap_err();
    assert!(error.to_string().contains("ambiguous"));
    assert!(parser.finish().unwrap().is_empty());
}

#[test]
fn repeated_tool_names_do_not_change_argument_fragments() {
    let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiCompatible, vec![]);
    for arguments in ["{\"path\":", "\"x\"}"] {
        parser.push(&frame(json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"read","arguments":arguments}}]}}]}))).unwrap();
    }
    let events = parser.finish().unwrap();
    assert!(events.iter().any(|event| matches!(event, ChatStreamEvent::ToolCall { call } if call.name == "read" && call.arguments == json!({"path":"x"}))));
}

#[test]
fn tool_events_wait_for_id_and_publish_buffered_arguments_once() {
    let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiCompatible, vec![]);
    assert!(parser.push(&frame(json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"read","arguments":"{\"path\":"}}]}}]}))).unwrap().is_empty());
    let events = parser.push(&frame(json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"arguments":"\"x\"}"}}]}}]}))).unwrap();
    assert_eq!(
        events,
        vec![
            ChatStreamEvent::ToolCallStart {
                id: "a".into(),
                name: "read".into()
            },
            ChatStreamEvent::ToolCallArgumentsDelta {
                id: "a".into(),
                delta: "{\"path\":\"x\"}".into()
            }
        ]
    );
    assert!(parser
        .finish()
        .unwrap()
        .iter()
        .any(|event| matches!(event, ChatStreamEvent::ToolCall { call } if call.id == "a")));
}

#[test]
fn finished_tool_without_id_is_rejected() {
    let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiCompatible, vec![]);
    parser.push(&frame(json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"read","arguments":"{}"}}]}}]}))).unwrap();
    assert!(parser.finish().is_err());
    assert!(parser.finish().unwrap().is_empty());
}

#[test]
fn choice_local_usage_is_read_once_with_top_level_precedence() {
    for protocol in [
        ModelProtocol::OpenAiCompatible,
        ModelProtocol::AlibabaChatCompletions,
    ] {
        for top_level in [false, true] {
            let mut raw = json!({"choices":[{"message":{"content":"ok"},"usage":{"prompt_tokens":12,"completion_tokens":3,"prompt_tokens_details":{"cached_tokens":2}}}]});
            if top_level {
                raw["usage"] = json!({"prompt_tokens":99,"completion_tokens":3,"prompt_tokens_details":{"cached_tokens":2}});
            }
            let expected = if top_level { 99 } else { 12 };
            let mut parser = ProtocolStreamParser::new(protocol, vec![]);
            assert_eq!(
                parser.push(&frame(raw.clone())).unwrap(),
                vec![ChatStreamEvent::Usage {
                    input_tokens: Some(expected),
                    output_tokens: Some(3),
                    cache_read_tokens: Some(2),
                    cache_write_tokens: None
                }]
            );
            let usage = super::super::extract::normalize_response(protocol, &raw, &[])
                .unwrap()
                .usage
                .unwrap();
            assert_eq!(
                (
                    usage.input_tokens,
                    usage.output_tokens,
                    usage.cache_read_tokens
                ),
                (Some(expected), Some(3), Some(2))
            );
        }
    }
}

#[test]
fn missing_tool_indexes_use_separate_batch_positions_before_ids() {
    let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiCompatible, vec![]);
    parser.push(&frame(json!({"choices":[{"delta":{"tool_calls":[{"function":{"name":"read","arguments":"{}"}},{"function":{"name":"write","arguments":"{}"}}]}}]}))).unwrap();
    parser
        .push(&frame(
            json!({"choices":[{"delta":{"tool_calls":[{"id":"a"},{"id":"b"}]}}]}),
        ))
        .unwrap();
    let events = parser.finish().unwrap();
    let calls: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            ChatStreamEvent::ToolCall { call } => Some((call.id.as_str(), call.name.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(calls, vec![("a", "read"), ("b", "write")]);
}

#[test]
fn anonymous_partial_tool_batches_are_rejected() {
    let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiCompatible, vec![]);
    parser.push(&frame(json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"read"}},{"index":1,"id":"b","function":{"name":"read"}},{"index":2,"id":"c","function":{"name":"read"}}]}}]}))).unwrap();
    let error = parser.push(&frame(json!({"choices":[{"delta":{"tool_calls":[{"function":{"arguments":"{}"}},{"function":{"arguments":"{}"}}]}}]}))).unwrap_err();
    assert!(error.to_string().contains("ambiguous"));
    assert!(parser
        .tool_calls
        .values()
        .all(|call| call.arguments.is_empty()));
    assert!(parser.finish().unwrap().is_empty());
}

#[test]
fn anonymous_tool_deltas_cannot_reuse_id_matched_slots() {
    for calls in [
        json!([{"id":"b","function":{"arguments":"1"}},{"function":{"arguments":"2"}}]),
        json!([{"function":{"arguments":"1"}},{"id":"a","function":{"arguments":"2"}}]),
    ] {
        let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiCompatible, vec![]);
        parser.push(&frame(json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"read"}},{"index":1,"id":"b","function":{"name":"read"}}]}}]}))).unwrap();
        let error = parser
            .push(&frame(json!({"choices":[{"delta":{"tool_calls":calls}}]})))
            .unwrap_err();
        assert!(error.to_string().contains("ambiguous"));
        assert!(parser
            .tool_calls
            .values()
            .all(|call| call.arguments.is_empty()));
        assert!(parser.finish().unwrap().is_empty());
    }
}

#[test]
fn anonymous_tool_deltas_cannot_reuse_newly_allocated_slots() {
    let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiCompatible, vec![]);
    parser.push(&frame(json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"read"}}]}}]}))).unwrap();
    let error = parser.push(&frame(json!({"choices":[{"delta":{"tool_calls":[{"id":"b","function":{"arguments":"1"}},{"function":{"arguments":"2"}}]}}]}))).unwrap_err();
    assert!(error.to_string().contains("ambiguous"));
    assert_eq!(parser.tool_calls.len(), 1);
    assert!(parser.tool_calls[&0].arguments.is_empty());
    assert!(parser.finish().unwrap().is_empty());
}

#[test]
fn pv3c_15_stream_error_explanations_reach_credential_redaction() {
    for (protocol, value) in [
        (
            ModelProtocol::OpenAiCompatible,
            json!({"error":{"message":"Try another model: opaque-pass"}}),
        ),
        (
            ModelProtocol::OpenAiResponses,
            json!({"type":"response.failed","response":{"error":{"message":"Try another model: opaque-pass"}}}),
        ),
    ] {
        let mut parser = ProtocolStreamParser::new(protocol, vec![]);
        let headers = vec![crate::providers::HeaderPair {
            name: "authorization".into(),
            value: "Bearer opaque-pass".into(),
        }];
        let events = parser
            .push(&frame(value))
            .unwrap()
            .into_iter()
            .map(|event| crate::providers::inference::public_stream_event(event, &headers))
            .collect::<Vec<_>>();
        assert!(events.iter().any(|event| matches!(event, ChatStreamEvent::Error { message, .. } if message == "Try another model: [redacted]")));
    }
}

#[test]
fn pv3c_16_specific_and_numeric_codes_override_generic_error_types() {
    for code in [json!("rate_limit_exceeded"), json!(429)] {
        let mut parser = ProtocolStreamParser::new(ModelProtocol::OpenAiCompatible, vec![]);
        let events = parser
            .push(&frame(
                json!({"error":{"type":"invalid_request_error","code":code}}),
            ))
            .unwrap();
        assert!(events.iter().any(|event| matches!(
            event,
            ChatStreamEvent::Error {
                retryable: true,
                ..
            }
        )));
    }
}
