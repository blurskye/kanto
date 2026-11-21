use super::*;

#[test]
fn gemini_requires_exactly_one_candidate() {
    for count in [
        json!(2),
        json!(0),
        json!(-1),
        json!(1.5),
        json!("1"),
        Value::Null,
    ] {
        let error = gemini::lower_gemini(&json!({"generationConfig":{"candidateCount":count}}))
            .err()
            .unwrap();
        assert_eq!(error.0, StatusCode::BAD_REQUEST);
    }
    assert!(gemini::lower_gemini(&json!({"generationConfig":{"candidateCount":1}})).is_ok());
    assert!(gemini::lower_gemini(&json!({})).is_ok());
}

#[test]
fn openai_ingresses_normalize_embedded_images_without_changing_bytes() {
    let data = "iVBORw0KGgo=";
    let chat = openai_chat::lower_openai_chat(&json!({"messages":[{"role":"user","content":[{"type":"image_url","image_url":{"url":format!("data:image/png;base64,{data}")}}]}]})).unwrap();
    let responses = responses::lower_responses(&json!({"input":[{"role":"user","content":[{"type":"input_image","image_url":format!("data:image/png;base64,{data}")}]}]})).unwrap();
    for lowered in [chat, responses] {
        assert!(
            matches!(&lowered.messages[0].content_parts[0], ChatContentPart::Image { media_type, data: actual } if media_type == "image/png" && actual == data)
        );
    }
    for url in [
        "data:text/plain;base64,YQ==",
        "data:image/png,YQ==",
        "data:image/png;base64,%%%",
        "data:image/png;base64,",
    ] {
        assert!(openai_image(&json!({"image_url":url})).is_err());
    }
    assert!(matches!(
        openai_image(&json!({"image_url":"https://example.test/a.png"})).unwrap(),
        ChatContentPart::ImageUrl { .. }
    ));
}

#[test]
fn token_limit_is_preserved_in_every_compatibility_protocol() {
    use kanto_contracts::providers::{catalog::ModelProtocol, wire::FinishReason};
    let result = kanto_runtime::providers::protocols::normalize_response(
        ModelProtocol::OpenAiCompatible,
        &json!({"choices":[{"message":{"content":"partial"},"finish_reason":"length"}]}),
        &[],
    )
    .unwrap();
    assert_eq!(result.finish_reason, Some(FinishReason::Length));
    assert_eq!(
        openai_chat::chat_completion_body("m", &result)["choices"][0]["finish_reason"],
        "length"
    );
    assert!(
        openai_chat::chat_completion_stream("m", &result).contains("\"finish_reason\":\"length\"")
    );
    assert_eq!(anthropic::anthropic_stop(&result), Some("max_tokens"));
    assert_eq!(
        responses::responses_body("m", &result)["status"],
        "incomplete"
    );
    assert!(responses::responses_stream("m", &result).contains("response.incomplete"));
    assert_eq!(
        gemini::gemini_body(&result)["candidates"][0]["finishReason"],
        "MAX_TOKENS"
    );
}
