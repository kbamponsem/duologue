use crate::translate::{TranslateError, TranslateRequest, Translator, TranslatorSettings};
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::{LlamaChatMessage, LlamaModel};
use llama_cpp_2::sampling::LlamaSampler;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

/// In-process llama.cpp runtime for mobile (and desktop).
///
/// * Models are GGUF files downloaded at runtime (kept out of the app bundle);
///   a model is loaded once and cached for the lifetime of the process.
/// * On iOS llama.cpp runs on Metal (build with `--features embedded-llm,metal`).
/// * On Android it runs on the CPU by default, or Vulkan/OpenCL when enabled
///   (`--features embedded-llm,vulkan`).
/// * `LlamaBackend` is a process-wide singleton; inference is serialised with
///   one lock because a single model context is not safe for concurrent decode.
struct Engine {
    model: LlamaModel,
}

static BACKEND: OnceLock<Result<LlamaBackend, String>> = OnceLock::new();
static ENGINES: OnceLock<Mutex<HashMap<String, Arc<Engine>>>> = OnceLock::new();
static INFER_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn backend() -> Result<&'static LlamaBackend, TranslateError> {
    let result = BACKEND.get_or_init(|| LlamaBackend::init().map_err(|e| e.to_string()));
    result
        .as_ref()
        .map_err(|e| TranslateError::Embedded(format!("could not initialise llama.cpp: {e}")))
}

fn engine_for(path: &str, gpu_layers: u32) -> Result<Arc<Engine>, TranslateError> {
    let engines = ENGINES.get_or_init(|| Mutex::new(HashMap::new()));
    let key = format!("{path}#{gpu_layers}");
    if let Some(engine) = engines
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .cloned()
    {
        return Ok(engine);
    }

    let backend = backend()?;
    let params = LlamaModelParams::default().with_n_gpu_layers(gpu_layers);
    let model_path = PathBuf::from(path);
    if !model_path.is_file() {
        return Err(TranslateError::Embedded(format!(
            "model file not found: {path}. Download it from Setup, then select it again."
        )));
    }
    let model = LlamaModel::load_from_file(backend, &model_path, &params).map_err(|e| {
        let reason = match e {
            llama_cpp_2::LlamaModelLoadError::NullResult => {
                "llama.cpp could not load this file: it may be incomplete, or it may use a model architecture or tokenizer this runtime does not support"
            }
            other => return TranslateError::Embedded(format!("could not load GGUF model {path}: {other}")),
        };
        TranslateError::Embedded(format!("{reason} ({path})"))
    })?;
    let engine = Arc::new(Engine { model });
    engines
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, engine.clone());
    Ok(engine)
}

fn build_prompt(model: &LlamaModel, system: &str, user: &str) -> Result<String, TranslateError> {
    let messages = vec![
        LlamaChatMessage::new("system".to_string(), system.to_string())
            .map_err(|e| TranslateError::Embedded(format!("invalid system message: {e}")))?,
        LlamaChatMessage::new("user".to_string(), user.to_string())
            .map_err(|e| TranslateError::Embedded(format!("invalid user message: {e}")))?,
    ];
    match model.chat_template(None) {
        Ok(template) => model
            .apply_chat_template(&template, &messages, true)
            .map_err(|e| TranslateError::Embedded(format!("could not apply chat template: {e}"))),
        // Model without a chat template: use a plain instruction format.
        Err(_) => Ok(format!("System: {system}\n\nUser: {user}\n\nAssistant:")),
    }
}

pub struct EmbeddedLlamaTranslator {
    model_path: String,
    model_id: String,
    gpu_layers: u32,
    context_tokens: u32,
    max_tokens: u32,
    temperature: f32,
    threads: i32,
}

impl EmbeddedLlamaTranslator {
    pub fn new(settings: TranslatorSettings) -> Result<Self, TranslateError> {
        if settings.model_path.trim().is_empty() {
            return Err(TranslateError::Config("no GGUF model path configured".into()));
        }
        // Load eagerly so a bad model fails before the pipeline starts and so
        // the engine is warm for the first paragraph.
        let _ = engine_for(&settings.model_path, settings.gpu_layers)?;
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().min(6) as i32)
            .unwrap_or(4)
            .max(1);
        Ok(Self {
            model_path: settings.model_path,
            model_id: settings.model_id,
            gpu_layers: settings.gpu_layers,
            context_tokens: settings.context_tokens,
            max_tokens: settings.max_tokens,
            temperature: settings.temperature,
            threads,
        })
    }

    fn generate(&self, system: &str, user: &str) -> Result<String, TranslateError> {
        let _guard = INFER_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let backend = backend()?;
        let engine = engine_for(&self.model_path, self.gpu_layers)?;
        let model = &engine.model;

        let prompt = build_prompt(model, system, user)?;
        let vocab = model.vocab();
        let tokens = vocab.tokenize(prompt.as_bytes(), true, true);
        if tokens.is_empty() {
            return Err(TranslateError::Embedded("prompt tokenised to no tokens".into()));
        }
        let n_ctx = self.context_tokens.max(512) as usize;
        if tokens.len() + 64 >= n_ctx {
            return Err(TranslateError::Embedded(format!(
                "prompt is too long for the configured context ({} tokens vs context {n_ctx}); reduce max_unit_chars",
                tokens.len()
            )));
        }
        let n_predict = (self.max_tokens as usize).min(n_ctx - tokens.len() - 1).max(1);

        let ctx_params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(n_ctx as u32))
            .with_n_batch(512)
            .with_n_threads(self.threads)
            .with_n_threads_batch(self.threads)
            .with_offload_kqv(true);
        let mut ctx = model
            .new_context(backend, ctx_params)
            .map_err(|e| TranslateError::Embedded(format!("could not create llama context: {e}")))?;

        const BATCH: usize = 512;
        let mut batch = LlamaBatch::new(BATCH, 1);
        let mut pos: i32 = 0;

        for (chunk_index, chunk) in tokens.chunks(BATCH).enumerate() {
            batch.clear();
            let is_last_chunk = (chunk_index + 1) * BATCH >= tokens.len();
            for (j, token) in chunk.iter().enumerate() {
                let is_last = is_last_chunk && j + 1 == chunk.len();
                batch
                    .add(*token, pos, &[0], is_last)
                    .map_err(|e| TranslateError::Embedded(format!("batch add failed: {e}")))?;
                pos += 1;
            }
            ctx.decode(&mut batch)
                .map_err(|e| TranslateError::Embedded(format!("prompt decode failed: {e}")))?;
        }

        let mut sampler = if self.temperature <= 0.0 {
            LlamaSampler::greedy()
        } else {
            let seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(1);
            LlamaSampler::chain_simple([
                LlamaSampler::temp(self.temperature),
                LlamaSampler::top_p(0.95, 1),
                LlamaSampler::dist(seed.max(1)),
            ])
        };

        eprintln!(
            "[lector] translate: {} prompt tokens, up to {n_predict} new tokens",
            tokens.len()
        );
        let mut raw: Vec<u8> = Vec::new();
        let mut last_index = batch.n_tokens() - 1;
        let mut generated = 0usize;
        let max_chars = (user.chars().count() * 4).max(240);
        for _ in 0..n_predict {
            let token = sampler.sample(&ctx, last_index);
            sampler.accept(token);
            if vocab.is_eog(token) {
                break;
            }
            raw.extend_from_slice(&vocab.token_to_piece(token, false, None));
            generated += 1;

            // Phones should not generate forever: stop early when the output
            // repeats itself or grows far beyond a plausible translation.
            if generated % 32 == 0 {
                let partial = String::from_utf8_lossy(&raw);
                if partial.chars().count() > max_chars || looks_degenerate(&partial) {
                    eprintln!(
                        "[lector] translate: stopping early after {generated} tokens ({})",
                        if partial.chars().count() > max_chars { "too long" } else { "repetition" }
                    );
                    break;
                }
            }

            batch.clear();
            batch
                .add(token, pos, &[0], true)
                .map_err(|e| TranslateError::Embedded(format!("batch add failed: {e}")))?;
            ctx.decode(&mut batch)
                .map_err(|e| TranslateError::Embedded(format!("token decode failed: {e}")))?;
            pos += 1;
            last_index = 0;
        }
        eprintln!("[lector] translate: generated {generated} tokens");

        let text = String::from_utf8_lossy(&raw);
        let cleaned = crate::translate::clean_translation(&text);
        if cleaned.is_empty() {
            return Err(TranslateError::EmptyOutput);
        }
        Ok(cleaned)
    }
}

/// True when the tail of the generated text repeats the same short phrase,
/// which is what a small model does when it gets stuck in a loop.
fn looks_degenerate(text: &str) -> bool {
    let tail: String = {
        let chars: Vec<char> = text.chars().collect();
        let skip = chars.len().saturating_sub(400);
        chars[skip..].iter().collect()
    };
    let words: Vec<String> = tail
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() < 16 {
        return false;
    }
    let mut worst = 0usize;
    for window in words.windows(4) {
        let needle = window.join(" ");
        let mut count = 0usize;
        let mut start = 0usize;
        while let Some(found) = words[start..].windows(4).position(|w| w.join(" ") == needle) {
            count += 1;
            start += found + 1;
            if start + 4 > words.len() {
                break;
            }
        }
        worst = worst.max(count);
    }
    worst >= 5
}

impl Translator for EmbeddedLlamaTranslator {
    fn model_id(&self) -> String {
        // The prompt revision is part of the record key, so changing the
        // prompt invalidates cached translations made by the old one.
        format!("{}@{}", self.model_id, crate::translate::PROMPT_REVISION)
    }

    fn translate(&self, request: &TranslateRequest) -> Result<String, TranslateError> {
        let (system, user) = request.messages();
        self.generate(&system, &user)
    }
}
