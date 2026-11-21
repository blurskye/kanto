//! OpenAI speech generation with bounded output. No automatic playback or chat
//! fallback. Wire source: openai-python v1.109.1 audio/speech_create_params.py.
use crate::configuration::media_settings::validate_speech;
use crate::providers::adapter::{MediaCall, MediaFuture};
use crate::providers::api_key::ApiKeyProtocolAdapter;
use crate::providers::operations::media::{authorized_request, bounded_response, Failure, OutputFile};
use kanto_contracts::media_settings::SpeechOptions;
use serde_json::{json, Value};

const SPEECH_ENDPOINT: &str = "https://api.openai.com/v1/audio/speech";

pub(crate) fn speak<'a>(
    adapter: &'a ApiKeyProtocolAdapter,
    call: MediaCall<'a>,
    text: &'a str,
    options: &'a SpeechOptions,
) -> MediaFuture<'a, OutputFile> {
    Box::pin(async move {
        let body = body(call.model.id.as_str(), text, options)?;
        let request = authorized_request(adapter, call, SPEECH_ENDPOINT)
            .await?
            .json(&body);
        let bytes = bounded_response(request, 32 * 1024 * 1024).await?;
        if bytes.is_empty()
            || options.format == "wav"
                && (!bytes.starts_with(b"RIFF") || bytes.get(8..12) != Some(b"WAVE"))
        {
            return Err(Failure::Unknown);
        }
        let content_type = match options.format.as_str() {
            "wav" => "audio/wav",
            "mp3" => "audio/mpeg",
            "opus" => "audio/ogg",
            "aac" => "audio/aac",
            "flac" => "audio/flac",
            "pcm" => "application/octet-stream",
            _ => return Err(Failure::Invalid),
        };
        Ok(OutputFile {
            name: format!("generated-speech.{}", options.format),
            content_type: content_type.into(),
            bytes,
            usage: Default::default(),
        })
    })
}

fn body(model: &str, text: &str, options: &SpeechOptions) -> Result<Value, Failure> {
    validate_speech(options)?;
    Ok(
        json!({"model":model,"input":text,"voice":options.voice,"response_format":options.format,"speed":f64::from(options.speed_percent)/100.0}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_format_speed_and_unicode_are_real_wire_options() {
        let options = SpeechOptions {
            voice: "echo".into(),
            format: "wav".into(),
            speed_percent: 125,
        };
        let value = body("tts-1", "سلام\r\n\n", &options).unwrap();
        assert_eq!(value["input"], "سلام\r\n\n");
        assert_eq!(value["speed"], 1.25);
        assert_eq!(value["voice"], "echo");
        assert_eq!(value["model"], "tts-1");
    }

    #[test]
    fn unsupported_voice_is_rejected_before_request() {
        let options = SpeechOptions {
            voice: "custom-unknown".into(),
            ..Default::default()
        };
        assert!(body("tts-1", "x", &options).is_err());
    }
}
