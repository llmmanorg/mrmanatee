//! Client for llmman's HTTP API. Only llmman is ever contacted for speech
//! recognition, command interpretation and spoken replies.

use std::time::Duration;

use mrmanatee_core::config::LlmmanConfig;
use mrmanatee_core::intent::{Intent, IntentCatalog};
use mrmanatee_core::{Error, Result};
use reqwest::multipart::{Form, Part};
use reqwest::{RequestBuilder, Response};
use serde_json::{json, Value};

#[derive(Clone)]
pub struct LlmmanClient {
    http: reqwest::Client,
    cfg: LlmmanConfig,
}

impl LlmmanClient {
    pub fn new(cfg: &LlmmanConfig) -> Result<LlmmanClient> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(cfg.timeout_secs.max(1)))
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| Error::Other(e.to_string()))?;
        Ok(LlmmanClient {
            http,
            cfg: cfg.clone(),
        })
    }

    pub fn base_url(&self) -> &str {
        &self.cfg.base_url
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.cfg.base_url, path)
    }

    fn auth(&self, rb: RequestBuilder) -> RequestBuilder {
        match &self.cfg.api_key {
            Some(k) => rb.bearer_auth(k),
            None => rb,
        }
    }

    fn unreachable(&self, e: reqwest::Error) -> Error {
        let reason = if e.is_timeout() {
            "timed out".to_string()
        } else if e.is_connect() {
            "connection refused or host not found".to_string()
        } else {
            e.without_url().to_string()
        };
        Error::LlmmanUnreachable {
            url: self.cfg.base_url.clone(),
            reason,
        }
    }

    async fn send(&self, rb: RequestBuilder, what: &'static str) -> Result<Response> {
        let resp = self
            .auth(rb)
            .send()
            .await
            .map_err(|e| self.unreachable(e))?;
        let status = resp.status();
        if status.is_success() {
            return Ok(resp);
        }
        let body = resp.text().await.unwrap_or_default();
        let mut body: String = body.chars().take(300).collect();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            body = format!("the API key was refused ({body})");
        }
        Err(Error::LlmmanStatus {
            what,
            status: status.as_u16(),
            body,
        })
    }

    /// Lists the model ids llmman offers. Used as a connection check.
    pub async fn models(&self) -> Result<Vec<String>> {
        let resp = self
            .send(self.http.get(self.url("/v1/models")), "model list")
            .await?;
        let v: Value = resp.json().await.map_err(|e| Error::LlmmanProtocol {
            what: "model list",
            reason: e.to_string(),
        })?;
        Ok(v["data"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|m| m["id"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// `wav` is a complete WAV file (16 kHz, mono, 16 bit).
    pub async fn transcribe(&self, wav: Vec<u8>) -> Result<String> {
        let part = Part::bytes(wav)
            .file_name("speech.wav")
            .mime_str("audio/wav")
            .map_err(|e| Error::Other(e.to_string()))?;
        let form = Form::new()
            .part("file", part)
            .text("model", self.cfg.speech_model.clone())
            .text("response_format", "json");
        let resp = self
            .send(
                self.http
                    .post(self.url("/v1/audio/transcriptions"))
                    .multipart(form),
                "transcription",
            )
            .await?;
        let v: Value = resp.json().await.map_err(|e| Error::LlmmanProtocol {
            what: "transcription",
            reason: e.to_string(),
        })?;
        v["text"]
            .as_str()
            .map(|t| t.trim().to_string())
            .ok_or_else(|| Error::LlmmanProtocol {
                what: "transcription",
                reason: "no \"text\" field in the answer".into(),
            })
    }

    /// Chat completion constrained to the catalog's JSON schema.
    pub async fn interpret(&self, catalog: &IntentCatalog, transcript: &str) -> Result<Intent> {
        let body = json!({
            "model": self.cfg.chat_model,
            "temperature": 0,
            "max_tokens": 200,
            "stream": false,
            "chat_template_kwargs": {"enable_thinking": false},
            "messages": [
                {"role": "system", "content": catalog.system_prompt()},
                {"role": "user", "content": format!("Command: {transcript}\nJSON:")},
            ],
            "response_format": {
                "type": "json_schema",
                "json_schema": {"name": "intent", "strict": true, "schema": catalog.schema()},
            },
        });
        let resp = self
            .send(
                self.http.post(self.url("/v1/chat/completions")).json(&body),
                "chat completion",
            )
            .await?;
        let v: Value = resp.json().await.map_err(|e| Error::LlmmanProtocol {
            what: "chat completion",
            reason: e.to_string(),
        })?;
        let content = v["choices"][0]["message"]["content"]
            .as_str()
            .ok_or_else(|| Error::LlmmanProtocol {
                what: "chat completion",
                reason: "no message content in the answer".into(),
            })?;
        catalog.interpret(content, transcript)
    }

    /// Spoken reply through llmman's speech endpoint, as a WAV file. Returns
    /// `None` when no speech model is configured.
    pub async fn speak(&self, text: &str) -> Result<Option<Vec<u8>>> {
        let Some(model) = &self.cfg.tts_model else {
            return Ok(None);
        };
        let body = json!({"model": model, "input": text, "response_format": "wav"});
        let resp = self
            .send(
                self.http.post(self.url("/v1/audio/speech")).json(&body),
                "speech",
            )
            .await?;
        let bytes = resp.bytes().await.map_err(|e| self.unreachable(e))?;
        Ok(Some(bytes.to_vec()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_string_contains, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn cfg(server: &MockServer) -> LlmmanConfig {
        LlmmanConfig {
            base_url: server.uri(),
            api_key: Some("secret-key".into()),
            speech_model: "speech-m".into(),
            chat_model: "chat-m".into(),
            tts_model: None,
            timeout_secs: 5,
        }
    }

    #[tokio::test]
    async fn transcribes_with_the_configured_model_and_key() {
        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/audio/transcriptions"))
            .and(header("authorization", "Bearer secret-key"))
            .and(body_string_contains("speech-m"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"text": " Mr. Manatee, play Nirvana. "})),
            )
            .expect(1)
            .mount(&s)
            .await;
        let c = LlmmanClient::new(&cfg(&s)).unwrap();
        assert_eq!(
            c.transcribe(vec![0; 64]).await.unwrap(),
            "Mr. Manatee, play Nirvana."
        );
    }

    #[tokio::test]
    async fn interprets_with_a_json_schema_request() {
        let s = MockServer::start().await;
        let out = r#"{"skill":"music.play","artist":"Nirvana","song":null,"album":null,"playlist":null,"query":null}"#;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .and(body_string_contains("json_schema"))
            .and(body_string_contains("chat-m"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(
                    json!({"choices":[{"message":{"role":"assistant","content":out}}]}),
                ),
            )
            .expect(1)
            .mount(&s)
            .await;
        let c = LlmmanClient::new(&cfg(&s)).unwrap();
        let i = c
            .interpret(&IntentCatalog::default(), "play Nirvana")
            .await
            .unwrap();
        match i {
            Intent::Play(p) => assert_eq!(p.artist.as_deref(), Some("Nirvana")),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn explains_an_unreachable_server() {
        let c = LlmmanConfig {
            base_url: "http://127.0.0.1:9".into(),
            timeout_secs: 2,
            ..LlmmanConfig::default()
        };
        let err = LlmmanClient::new(&c).unwrap().models().await.unwrap_err();
        assert!(
            err.to_string()
                .starts_with("cannot reach llmman at http://127.0.0.1:9"),
            "{err}"
        );
    }

    #[tokio::test]
    async fn explains_a_refused_key() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(ResponseTemplate::new(401).set_body_string("unauthorized"))
            .mount(&s)
            .await;
        let err = LlmmanClient::new(&cfg(&s))
            .unwrap()
            .models()
            .await
            .unwrap_err();
        assert!(err.to_string().contains("API key was refused"), "{err}");
    }

    #[tokio::test]
    async fn lists_models_and_skips_speech_without_a_tts_model() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"data":[{"id":"a"},{"id":"b"}]})),
            )
            .mount(&s)
            .await;
        let c = LlmmanClient::new(&cfg(&s)).unwrap();
        assert_eq!(c.models().await.unwrap(), vec!["a", "b"]);
        assert_eq!(c.speak("hi").await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_malformed_answer_is_a_protocol_error() {
        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/audio/transcriptions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"nope": 1})))
            .mount(&s)
            .await;
        let err = LlmmanClient::new(&cfg(&s))
            .unwrap()
            .transcribe(vec![0; 8])
            .await
            .unwrap_err();
        assert!(matches!(err, Error::LlmmanProtocol { .. }));
    }
}
