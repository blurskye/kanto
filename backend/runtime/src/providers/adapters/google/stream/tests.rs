use super::*;
use crate::providers::{adapters::find_adapter, Model, ModelProtocol};

fn parser(provider: &str) -> Box<dyn ProviderStreamParser> {
    find_adapter(provider, "").unwrap().stream_parser(
        &Model {
            id: "gemini-fixture".into(),
            name: "Fixture".into(),
            endpoint: "https://example.com".into(),
            protocol: ModelProtocol::OpenAiCompatible,
            thinking_variants: vec![],
            supports_forced_tool_choice: false,
            operations: vec![],
            capabilities: Default::default(),
            metadata: Value::Null,
        },
        vec![],
    )
}

#[test]
fn all_gemini_routes_decode_the_same_split_frames_and_reject_malformed_json() {
    let mut expected = None;
    for provider in ["google", "google", "google"] {
        let mut parser = parser(provider);
        let response = json!({"usageMetadata":{"promptTokenCount":7,"candidatesTokenCount":3,"thoughtsTokenCount":2},
            "candidates":[{"content":{"parts":[{"text":"考える","thought":true},{"text":"answer"},
                {"functionCall":{"id":"call-1","name":"read_file"}}]},"finishReason":"STOP"}]});
        let raw = if provider == "google" {
            response
        } else {
            json!({"response":response})
        };
        let frame = format!("data: {raw}\r\n");
        let split = frame.find("answer").unwrap() + 3;
        assert!(parser.push(&frame[..split]).unwrap().is_empty());
        let mut events = parser.push(&frame[split..]).unwrap();
        events.extend(parser.finish().unwrap());
        assert!(events.iter().any(|event| matches!(event, ChatStreamEvent::ToolCall { call } if call.arguments == json!({}))));
        assert!(events.iter().any(|event| matches!(
            event,
            ChatStreamEvent::Usage {
                output_tokens: Some(5),
                ..
            }
        )));
        assert!(events.iter().any(
            |event| matches!(event, ChatStreamEvent::ThinkingDelta { text } if text == "考える")
        ));
        if let Some(expected) = &expected {
            assert_eq!(&events, expected);
        } else {
            expected = Some(events);
        }
        let mut invalid = super::tests::parser(provider);
        assert!(invalid.push("data: {bad json}\n").is_err());
        let mut unfinished = super::tests::parser(provider);
        assert!(unfinished.push("data: [DONE]\n").unwrap().is_empty());
        assert!(unfinished.finish().unwrap().is_empty());
    }
}
