pub mod mock;
pub mod server;

#[cfg(feature = "embedded-llm")]
pub mod embedded;

use crate::pipeline::prompt;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Bumped whenever the prompt or output cleanup changes, so translations made
/// by an older prompt are not silently reused from the translation memory.
pub const PROMPT_REVISION: &str = "p3";

#[derive(Debug, Error)]
pub enum TranslateError {
    #[error("translator is not configured: {0}")]
    Config(String),
    #[error("translation request failed: {0}")]
    Http(String),
    #[allow(dead_code)]
    #[error("the translation model returned an empty response")]
    EmptyOutput,
    #[error("embedded llama.cpp error: {0}")]
    #[allow(dead_code)]
    Embedded(String),
    #[error("the embedded llama.cpp backend is not compiled in (build with `--features embedded-llm`)")]
    EmbeddedUnavailable,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BackendKind {
    /// Deterministic, offline placeholder for UI development and tests.
    Mock,
    /// OpenAI-compatible `/v1/chat/completions` endpoint (llama-server, Ollama, MLX server).
    LlamaServer,
    /// In-process llama.cpp via `llama-cpp-2` (iOS, Android, desktop).
    EmbeddedLlama,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TranslatorSettings {
    pub backend: BackendKind,
    pub source_lang: String,
    pub target_lang: String,
    /// Human-readable model name stored with each translation (e.g. `hy-mt2-1.8b-q4`).
    pub model_id: String,
    /// Base URL of a local llama-server, e.g. `http://127.0.0.1:8080`.
    pub server_url: String,
    /// Model field sent to the OpenAI-compatible endpoint (llama-server ignores it).
    pub server_model: String,
    /// Path to a local GGUF file for the embedded backend.
    pub model_path: String,
    pub temperature: f32,
    pub max_tokens: u32,
    pub context_tokens: u32,
    /// Layers offloaded to the GPU (Metal on iOS, Vulkan/OpenCL on Android). 999 = all.
    pub gpu_layers: u32,
    pub request_timeout_secs: u64,
    /// Disable chain-of-thought on "thinking" translation models (Hy-MT2/MiLMMT).
    pub enable_thinking: bool,
}

impl Default for TranslatorSettings {
    fn default() -> Self {
        Self {
            backend: BackendKind::Mock,
            // Primary use case: French books read in English.
            source_lang: "fr".into(),
            target_lang: "en".into(),
            model_id: "plamo-3-translate-2b-q4".into(),
            server_url: "http://127.0.0.1:8080".into(),
            server_model: "local".into(),
            model_path: String::new(),
            temperature: 0.0,
            max_tokens: 1024,
            context_tokens: 4096,
            gpu_layers: 999,
            request_timeout_secs: 300,
            enable_thinking: false,
        }
    }
}

impl TranslatorSettings {
    pub fn normalized(mut self) -> Self {
        self.source_lang = normalize_lang(&self.source_lang);
        self.target_lang = normalize_lang(&self.target_lang);
        if self.target_lang == self.source_lang {
            self.target_lang = if self.source_lang == "fr" { "en".into() } else { "fr".into() };
        }
        self.max_tokens = self.max_tokens.clamp(64, 8192);
        self.context_tokens = self.context_tokens.clamp(512, 32768);
        self.temperature = self.temperature.clamp(0.0, 1.5);
        self.request_timeout_secs = self.request_timeout_secs.clamp(10, 3600);
        if self.server_url.trim().is_empty() {
            self.server_url = "http://127.0.0.1:8080".into();
        }
        self.server_url = self.server_url.trim().trim_end_matches('/').to_string();
        if self.model_id.trim().is_empty() {
            self.model_id = match self.backend {
                BackendKind::Mock => "mock-dev".into(),
                BackendKind::LlamaServer => "llama-server-local".into(),
                BackendKind::EmbeddedLlama => "embedded-gguf".into(),
            };
        }
        self
    }

    /// Cheap validation before spawning a background job, so misconfiguration
    /// is reported immediately instead of as an async event.
    pub fn validate(&self) -> Result<(), TranslateError> {
        match self.backend {
            BackendKind::Mock => Ok(()),
            BackendKind::LlamaServer => {
                if !(self.server_url.starts_with("http://") || self.server_url.starts_with("https://")) {
                    return Err(TranslateError::Config(
                        "server URL must start with http:// or https://".into(),
                    ));
                }
                Ok(())
            }
            BackendKind::EmbeddedLlama => {
                if !cfg!(feature = "embedded-llm") {
                    return Err(TranslateError::EmbeddedUnavailable);
                }
                if self.model_path.trim().is_empty() {
                    return Err(TranslateError::Config(
                        "choose a GGUF model file for the embedded backend".into(),
                    ));
                }
                if !std::path::Path::new(&self.model_path).is_file() {
                    return Err(TranslateError::Config(format!(
                        "model file not found: {}",
                        self.model_path
                    )));
                }
                Ok(())
            }
        }
    }
}

pub fn normalize_lang(code: &str) -> String {
    let lower = code.trim().to_ascii_lowercase();
    match lower.as_str() {
        "fr" | "fr-fr" | "fra" | "french" | "français" => "fr".into(),
        "en" | "en-us" | "en-gb" | "eng" | "english" => "en".into(),
        other => other.to_string(),
    }
}

#[derive(Debug, Clone)]
pub struct TranslateRequest {
    pub source_lang: String,
    pub target_lang: String,
    pub text: String,
    /// Kept for future model-specific prompt profiles; the default prompt
    /// deliberately sends only the text to translate.
    #[allow(dead_code)]
    pub context: Option<String>,
    #[allow(dead_code)]
    pub book_title: Option<String>,
    #[allow(dead_code)]
    pub chapter_title: Option<String>,
    pub heading: bool,
    pub glossary: Vec<(String, String)>,
}

impl TranslateRequest {
    /// System and user chat messages derived from this request. Context and
    /// glossary go into the system message; the user message is only the text.
    pub fn messages(&self) -> (String, String) {
        // `context`, `book_title` and `chapter_title` are intentionally not
        // rendered into the prompt: see prompt::user_prompt.
        let system = prompt::system_prompt(
            &self.source_lang,
            &self.target_lang,
            &self.glossary,
            self.heading,
        );
        let user = prompt::user_prompt(&self.text);
        (system, user)
    }
}

/// A translation backend. Implementations must be thread-safe; the pipeline
/// serialises calls, so `&self` is enough.
pub trait Translator: Send + Sync {
    /// Identifier saved with translation records (model name + backend).
    fn model_id(&self) -> String;
    fn translate(&self, request: &TranslateRequest) -> Result<String, TranslateError>;
}

/// Removes common wrappers produced by translation models, without touching
/// legitimate punctuation in the target language.
pub fn clean_translation(raw: &str) -> String {
    let mut text = raw.trim().to_string();

    // Defensive cleanup for models that echo prompt scaffolding. Keep the
    // part after the last "[Text to translate]" marker, and drop any lines
    // that are our own bracketed labels.
    for marker in ["[Text to translate]", "[Text to translate]:"] {
        if let Some((_, rest)) = text.rsplit_once(marker) {
            if !rest.trim().is_empty() {
                text = rest.trim().to_string();
                break;
            }
        }
    }
    let label_prefixes = [
        "[Chapter:",
        "[Previous paragraph",
        "[Text to translate]",
        "[Heading]",
    ];
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| {
            let trimmed = line.trim_start();
            !label_prefixes.iter().any(|prefix| trimmed.starts_with(prefix))
        })
        .collect();
    if !kept.is_empty() {
        text = kept.join("\n").trim().to_string();
    }

    // Some models wrap the output in straight or French quotes.
    for (open, close) in [('"', '"'), ('“', '”'), ('«', '»')] {
        if text.starts_with(open) && text.ends_with(close) && text.chars().count() >= 2 {
            let inner: String = text
                .chars()
                .skip(1)
                .take(text.chars().count() - 2)
                .collect();
            if !inner.contains(open) {
                text = inner.trim().to_string();
            }
        }
    }

    // Guard against an English/French label prepended by chatty models:
    // "French: ...", "Traduction : ...", "English: ...".
    for prefix in ["French:", "Français :", "Français:", "Traduction :", "English:", "Anglais :"] {
        if let Some(rest) = text.strip_prefix(prefix) {
            if !rest.trim().is_empty() {
                text = rest.trim().to_string();
            }
        }
    }

    text
}

/// Builds the configured backend.
pub fn create_translator(settings: &TranslatorSettings) -> Result<Box<dyn Translator>, TranslateError> {
    let settings = settings.clone().normalized();
    settings.validate()?;
    match settings.backend {
        BackendKind::Mock => Ok(Box::new(mock::MockTranslator::new(&settings.model_id))),
        BackendKind::LlamaServer => Ok(Box::new(server::LlamaServerTranslator::new(settings)?)),
        BackendKind::EmbeddedLlama => {
            #[cfg(feature = "embedded-llm")]
            {
                Ok(Box::new(embedded::EmbeddedLlamaTranslator::new(settings)?))
            }
            #[cfg(not(feature = "embedded-llm"))]
            {
                Err(TranslateError::EmbeddedUnavailable)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_normalize_and_swap_same_language() {
        let s = TranslatorSettings {
            source_lang: "FR".into(),
            target_lang: "fr-FR".into(),
            server_url: "http://127.0.0.1:8080/".into(),
            ..TranslatorSettings::default()
        }
        .normalized();
        assert_eq!(s.source_lang, "fr");
        assert_eq!(s.target_lang, "en");
        assert_eq!(s.server_url, "http://127.0.0.1:8080");
    }

    #[test]
    fn embedded_backend_reports_unavailable_without_feature() {
        if cfg!(feature = "embedded-llm") {
            return;
        }
        let s = TranslatorSettings {
            backend: BackendKind::EmbeddedLlama,
            ..TranslatorSettings::default()
        };
        assert!(matches!(s.validate(), Err(TranslateError::EmbeddedUnavailable)));
    }

    #[test]
    fn cleans_model_wrappers_and_prompt_echo() {
        assert_eq!(clean_translation("  \"Bonjour le monde.\" \n"), "Bonjour le monde.");
        assert_eq!(clean_translation("French: Bonjour."), "Bonjour.");
        assert_eq!(clean_translation("« Bonjour »"), "Bonjour");
        assert_eq!(
            clean_translation(
                "[Chapter: La Montagne]\n[Previous paragraph — context only, do not translate]\nThe guide stopped.\n\n[Text to translate]\nWhen they reached the summit, the sun broke through."
            ),
            "When they reached the summit, the sun broke through."
        );
        assert_eq!(
            clean_translation("[Heading]\nThe Mountain"),
            "The Mountain"
        );
    }

    #[test]
    fn messages_do_not_include_context_or_title() {
        let request = TranslateRequest {
            source_lang: "fr".into(),
            target_lang: "en".into(),
            text: "La montagne se réveillait.".into(),
            context: Some("The guide stopped.".into()),
            book_title: Some("La Montagne".into()),
            chapter_title: Some("Chapitre un".into()),
            heading: false,
            glossary: vec![],
        };
        let (system, user) = request.messages();
        assert_eq!(user, "La montagne se réveillait.");
        assert!(!system.contains("The guide stopped."));
        assert!(!system.contains("La Montagne"));
        assert!(!system.contains("Chapitre un"));
    }
}
