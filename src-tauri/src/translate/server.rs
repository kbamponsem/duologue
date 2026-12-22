use crate::translate::{
    clean_translation, TranslateError, TranslateRequest, Translator, TranslatorSettings,
};
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

/// Talks to a local OpenAI-compatible server (llama-server, Ollama, MLX, vLLM).
/// This is the desktop development path and mirrors exactly the chat template
/// used by the embedded mobile backend.
pub struct LlamaServerTranslator {
    endpoint: String,
    model: String,
    model_id: String,
    temperature: f32,
    max_tokens: u32,
    enable_thinking: bool,
    client: reqwest::blocking::Client,
}

#[derive(Debug, Deserialize)]
struct ChatResponse {
    #[serde(default)]
    choices: Vec<ChatChoice>,
    #[serde(default)]
    error: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    #[serde(default)]
    message: Option<ChatMessage>,
}

#[derive(Debug, Deserialize)]
struct ChatMessage {
    #[serde(default)]
    content: Option<String>,
}

impl LlamaServerTranslator {
    pub fn new(settings: TranslatorSettings) -> Result<Self, TranslateError> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(settings.request_timeout_secs))
            .build()
            .map_err(|e| TranslateError::Config(format!("could not create http client: {e}")))?;
        Ok(Self {
            endpoint: format!("{}/v1/chat/completions", settings.server_url.trim_end_matches('/')),
            model: settings.server_model.clone(),
            model_id: settings.model_id.clone(),
            temperature: settings.temperature,
            max_tokens: settings.max_tokens,
            enable_thinking: settings.enable_thinking,
            client,
        })
    }
}

impl Translator for LlamaServerTranslator {
    fn model_id(&self) -> String {
        // The prompt revision is part of the record key, so changing the
        // prompt invalidates cached translations made by the old one.
        format!("{}@{}", self.model_id, crate::translate::PROMPT_REVISION)
    }

    fn translate(&self, request: &TranslateRequest) -> Result<String, TranslateError> {
        let (system, user) = request.messages();
        let mut body = json!({
            "model": self.model,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user},
            ],
            "temperature": self.temperature,
            "max_tokens": self.max_tokens,
            "stream": false,
        });
        if !self.enable_thinking {
            // llama-server passes this to the model's Jinja chat template.
            // Translation models (Hy-MT2, Qwen-MT, ...) skip their thinking
            // block when `enable_thinking` is false; other templates ignore it.
            body["chat_template_kwargs"] = json!({ "enable_thinking": false });
        }

        let response = self
            .client
            .post(&self.endpoint)
            .json(&body)
            .send()
            .map_err(|e| TranslateError::Http(format!("{}: {e}", self.endpoint)))?;

        let status = response.status();
        let raw = response
            .text()
            .map_err(|e| TranslateError::Http(format!("could not read response body: {e}")))?;

        if !status.is_success() {
            let snippet: String = raw.chars().take(400).collect();
            return Err(TranslateError::Http(format!(
                "server returned {status}: {snippet}"
            )));
        }

        let parsed: ChatResponse = serde_json::from_str(&raw)
            .map_err(|e| TranslateError::Http(format!("invalid JSON from server: {e}")))?;
        if let Some(error) = parsed.error {
            return Err(TranslateError::Http(format!("server error: {error}")));
        }
        let content = parsed
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message)
            .and_then(|m| m.content)
            .unwrap_or_default();
        let cleaned = clean_translation(&content);
        if cleaned.is_empty() {
            return Err(TranslateError::EmptyOutput);
        }
        Ok(cleaned)
    }
}
