//! OpenAI transport. Credentials stay here, outside shared robot configuration.
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use kepler_core::{Intelligence, OpenAiConfig, Speech, Transcription};
use reqwest::header::{AUTHORIZATION, HeaderValue};
use serde_json::{Value, json};

pub mod gemini;
pub mod live;
pub mod look;
pub mod think;
pub mod tools;
pub mod video;

#[derive(Clone)]
pub struct Client {
    uploads: look::Uploads,
    http: reqwest::Client,
    authorization: HeaderValue,
    config: OpenAiConfig,
    base: String,
}

fn api_key() -> Result<String> {
    key("OPENAI_API_KEY")
}

fn key(wanted: &str) -> Result<String> {
    if let Ok(key) = std::env::var(wanted) {
        return Ok(key);
    }
    // Read only the project file. Never mutate the environment of a running process.
    if std::path::Path::new(".env").try_exists()? {
        for entry in dotenvy::from_path_iter(".env").context("cannot open .env")? {
            let (name, value) = entry.map_err(|_| anyhow::anyhow!("invalid .env syntax"))?;
            if name == wanted && !value.trim().is_empty() {
                return Ok(value);
            }
        }
    }
    bail!("set {wanted} in the environment or .env for conversation")
}

impl Client {
    pub fn from_env(config: OpenAiConfig) -> Result<Self> {
        Self::new(config, &api_key()?)
    }

    fn new(config: OpenAiConfig, key: &str) -> Result<Self> {
        let key = key.trim();
        ensure!(!key.is_empty(), "OPENAI_API_KEY is empty");
        let mut authorization =
            HeaderValue::from_str(&format!("Bearer {key}")).context("invalid OPENAI_API_KEY")?;
        authorization.set_sensitive(true);
        Ok(Self {
            uploads: Default::default(),
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(8))
                .timeout(Duration::from_secs(45))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            authorization,
            config,
            base: "https://api.openai.com/v1".into(),
        })
    }

    async fn post(&self, path: &str, body: Value, limit: usize) -> Result<Vec<u8>> {
        self.send(
            path,
            self.http.post(format!("{}/{path}", self.base)).json(&body),
            limit,
        )
        .await
    }

    async fn send(
        &self,
        path: &str,
        request: reqwest::RequestBuilder,
        limit: usize,
    ) -> Result<Vec<u8>> {
        let mut response = request
            .header(AUTHORIZATION, self.authorization.clone())
            .send()
            .await
            .context("OpenAI request failed")?;
        // Never log provider error bodies (they may echo credentials or prompts).
        ensure!(
            response.status().is_success(),
            "OpenAI {path} returned {}",
            response.status()
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(
                bytes.len() + chunk.len() <= limit,
                "OpenAI {path} response too large"
            );
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}

impl Intelligence for Client {
    async fn reply(
        &self,
        instructions: &str,
        history: &[(String, String)],
        question: &str,
    ) -> Result<String> {
        let mut input = Vec::new();
        for (user, assistant) in history {
            input.push(json!({"role":"user","content":user}));
            input.push(json!({"role":"assistant","content":assistant}));
        }
        input.push(json!({"role":"user","content":question}));
        let body = json!({
            "model": self.config.model,
            "instructions": instructions,
            "input": input,
            "store": false,
            "max_output_tokens": 512
        });
        let bytes = self.post("responses", body, 1024 * 1024).await?;
        let response: Value = serde_json::from_slice(&bytes)?;
        extract_text(&response)
    }
}

impl Transcription for Client {
    async fn transcribe(&self, wav: Vec<u8>) -> Result<String> {
        use reqwest::multipart::{Form, Part};

        ensure!(
            wav.len() > 44 && wav.len() <= 25_000_000,
            "invalid recording length"
        );
        let file = Part::bytes(wav)
            .file_name("speech.wav")
            .mime_str("audio/wav")?;
        let mut form = Form::new().text("model", self.config.transcription_model.clone());
        if !self.config.transcription_prompt.trim().is_empty() {
            form = form.text("prompt", self.config.transcription_prompt.clone());
        }
        let form = form.part("file", file);
        let path = "audio/transcriptions";
        let request = self
            .http
            .post(format!("{}/{path}", self.base))
            .multipart(form);
        let bytes = self.send(path, request, 256 * 1024).await?;
        let response: Value = serde_json::from_slice(&bytes)?;
        Ok(response["text"]
            .as_str()
            .context("missing transcript")?
            .trim()
            .to_owned())
    }
}

impl Speech for Client {
    async fn speech(&self, text: &str) -> Result<Vec<u8>> {
        let body = json!({
            "model": self.config.speech_model,
            "voice": self.config.voice,
            "input": text,
            "response_format": "wav"
        });
        let bytes = self.post("audio/speech", body, 16 * 1024 * 1024).await?;
        ensure!(
            bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE"),
            "expected WAV audio from OpenAI"
        );
        Ok(bytes)
    }
}

fn extract_text(response: &Value) -> Result<String> {
    ensure!(
        response["status"] == "completed",
        "OpenAI did not complete the reply"
    );
    let mut parts = Vec::new();
    for item in response["output"]
        .as_array()
        .context("missing OpenAI output")?
    {
        if item["type"] != "message" || item["role"] != "assistant" {
            continue;
        }
        for content in item["content"]
            .as_array()
            .context("missing message content")?
        {
            let field = match content["type"].as_str() {
                Some("output_text") => "text",
                Some("refusal") => "refusal",
                _ => continue,
            };
            if let Some(text) = content[field].as_str() {
                parts.push(text);
            }
        }
    }
    let text = parts.join("\n");
    ensure!(!text.trim().is_empty(), "empty OpenAI reply");
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Json, Router,
        http::{HeaderMap, StatusCode},
        routing::post,
    };

    pub(super) async fn local_client(router: Router) -> Client {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut client = Client::new(OpenAiConfig::default(), "fake-test-key").unwrap();
        client.base = format!("http://{}/v1", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        client
    }

    #[tokio::test]
    async fn responses_and_wav_speech_use_the_expected_wire_format() {
        let router = Router::new()
            .route("/v1/responses", post(async |headers: HeaderMap, Json(body): Json<Value>| {
                assert_eq!(headers[AUTHORIZATION], "Bearer fake-test-key");
                assert_eq!(body["model"], "gpt-4.1-mini");
                assert_eq!(body["store"], false);
                assert_eq!(body["input"], json!([
                    {"role":"user","content":"first"},
                    {"role":"assistant","content":"one"},
                    {"role":"user","content":"second"}
                ]));
                Json(json!({"status":"completed","output":[
                    {"type":"reasoning"},
                    {"type":"message","role":"assistant","content":[
                        {"type":"output_text","text":"two"}
                    ]}
                ]}))
            }))
            .route("/v1/audio/speech", post(async |headers: HeaderMap, Json(body): Json<Value>| {
                assert_eq!(headers[AUTHORIZATION], "Bearer fake-test-key");
                assert_eq!(body, json!({"model":"gpt-4o-mini-tts","voice":"coral","input":"two","response_format":"wav"}));
                b"RIFF....WAVE".to_vec()
            }));
        let client = local_client(router).await;
        let reply = client
            .reply("test", &[("first".into(), "one".into())], "second")
            .await
            .unwrap();
        assert_eq!(reply, "two");
        assert_eq!(client.speech(&reply).await.unwrap(), b"RIFF....WAVE");
    }

    #[tokio::test]
    async fn provider_error_body_is_private_and_invalid_wav_is_rejected() {
        let client = local_client(
            Router::new()
                .route(
                    "/v1/responses",
                    post(async || (StatusCode::UNAUTHORIZED, "private data")),
                )
                .route("/v1/audio/speech", post(async || "invalid audio")),
        )
        .await;
        let error = client.reply("", &[], "private data").await.unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("401"));
        assert!(!message.contains("private") && !message.contains("fake-test-key"));
        assert!(client.speech("hello").await.is_err());
    }

    #[test]
    fn rejects_blank_keys_and_incomplete_output() {
        assert!(Client::new(OpenAiConfig::default(), " ").is_err());
        assert!(extract_text(&json!({"status":"incomplete","output":[]})).is_err());
        assert!(extract_text(&json!({"status":"completed","output":[]})).is_err());
    }

    #[tokio::test]
    async fn transcription_sends_a_multipart_recording_and_parses_text() {
        let router = Router::new().route(
            "/v1/audio/transcriptions",
            post(async |headers: HeaderMap, body: axum::body::Bytes| {
                assert_eq!(headers[AUTHORIZATION], "Bearer fake-test-key");
                assert!(
                    headers["content-type"]
                        .to_str()
                        .unwrap()
                        .starts_with("multipart/form-data; boundary=")
                );
                let parts = String::from_utf8_lossy(&body);
                assert!(parts.contains("name=\"model\"\r\n\r\ngpt-transcribe"));
                assert!(!parts.contains("name=\"prompt\""));
                assert!(parts.contains("name=\"file\"; filename=\"speech.wav\""));
                assert!(parts.contains("audio/wav"));
                assert!(parts.contains("RIFF"));
                Json(json!({"text":"  Hallo Kepler! "}))
            }),
        );
        let client = local_client(router).await;
        let mut wav = b"RIFF....WAVE".to_vec();
        wav.resize(100, 0);
        assert_eq!(client.transcribe(wav).await.unwrap(), "Hallo Kepler!");
    }

    #[tokio::test]
    async fn transcription_prompt_is_sent_when_set() {
        let router = Router::new().route(
            "/v1/audio/transcriptions",
            post(async |body: axum::body::Bytes| {
                let parts = String::from_utf8_lossy(&body);
                assert!(parts.contains("name=\"prompt\"\r\n\r\nEnglish or German."));
                Json(json!({"text":"Hello"}))
            }),
        );
        let mut client = local_client(router).await;
        client.config.transcription_prompt = "English or German.".into();
        let mut wav = b"RIFF....WAVE".to_vec();
        wav.resize(100, 0);
        assert_eq!(client.transcribe(wav).await.unwrap(), "Hello");
    }
}
