//! GLM-OCR (0.9B vision-language OCR model) running in-process through
//! llama.cpp's multimodal support. The model is a pair of GGUF files: the
//! language decoder (`GLM-OCR-Q8_0.gguf`, ~950 MB) and the vision projector
//! (`mmproj-GLM-OCR-Q8_0.gguf`, ~484 MB). They are downloaded on demand into
//! the app's models directory, like the translation models.

use crate::models::ModelError;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;


pub const OCR_MODEL_ID: &str = "glm-ocr";
pub const MODEL_FILE: &str = "GLM-OCR-Q8_0.gguf";
pub const MMPROJ_FILE: &str = "mmproj-GLM-OCR-Q8_0.gguf";
pub const MODEL_URL: &str =
    "https://huggingface.co/ggml-org/GLM-OCR-GGUF/resolve/main/GLM-OCR-Q8_0.gguf?download=true";
pub const MMPROJ_URL: &str =
    "https://huggingface.co/ggml-org/GLM-OCR-GGUF/resolve/main/mmproj-GLM-OCR-Q8_0.gguf?download=true";
pub const MODEL_BYTES: u64 = 950_433_408;
pub const MMPROJ_BYTES: u64 = 484_403_648;
pub const TOTAL_BYTES: u64 = MODEL_BYTES + MMPROJ_BYTES;

#[derive(Debug, Clone, Serialize)]
pub struct OcrEngineStatus {
    /// True when this build can run GLM-OCR (compiled with `embedded-llm`).
    pub available: bool,
    /// True when both GGUF files are present in the models directory.
    pub installed: bool,
    pub id: String,
    pub name: String,
    pub description: String,
    pub license: String,
    pub quant: String,
    pub total_bytes: u64,
    pub model_path: Option<String>,
    pub mmproj_path: Option<String>,
}

pub fn paths(data_dir: &Path) -> (PathBuf, PathBuf) {
    let dir = crate::models::models_dir(data_dir);
    (dir.join(MODEL_FILE), dir.join(MMPROJ_FILE))
}

pub fn is_installed(data_dir: &Path) -> bool {
    let (model, mmproj) = paths(data_dir);
    let good = |path: &Path| fs::metadata(path).map(|m| m.len() > 10_000_000).unwrap_or(false);
    good(&model) && good(&mmproj)
}

pub fn status(data_dir: &Path) -> OcrEngineStatus {
    let (model, mmproj) = paths(data_dir);
    let installed = is_installed(data_dir);
    OcrEngineStatus {
        available: cfg!(feature = "embedded-llm"),
        installed,
        id: OCR_MODEL_ID.to_string(),
        name: "GLM-OCR".to_string(),
        description:
            "Reads photographed book covers and pages on this device (layout and accents included).".to_string(),
        license: "MIT".to_string(),
        quant: "Q8_0".to_string(),
        total_bytes: TOTAL_BYTES,
        model_path: installed.then(|| model.to_string_lossy().to_string()),
        mmproj_path: installed.then(|| mmproj.to_string_lossy().to_string()),
    }
}

/// Downloads (or resumes) both GLM-OCR files, reporting progress as the sum
/// of both files. `on_progress` receives (downloaded_bytes, Some(total)).
pub fn download(
    data_dir: &Path,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<(), ModelError> {
    let files = [
        (MODEL_URL, MODEL_FILE, MODEL_BYTES),
        (MMPROJ_URL, MMPROJ_FILE, MMPROJ_BYTES),
    ];
    let mut completed: u64 = 0;
    for (url, name, expected) in files {
        let path = crate::models::models_dir(data_dir).join(name);
        let existing = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        // Resume uses the `.part` file; a finished file of the right size is skipped.
        if existing >= expected.saturating_sub(1024) {
            completed += existing.min(expected);
            on_progress(completed, Some(TOTAL_BYTES));
            continue;
        }
        let base = completed;
        let mut report = |done: u64, _total: Option<u64>| {
            on_progress(base + done.min(expected), Some(TOTAL_BYTES));
        };
        crate::models::download_file(data_dir, url, name, cancel, &mut report)?;
        completed += expected;
        on_progress(completed, Some(TOTAL_BYTES));
    }
    Ok(())
}

pub fn delete(data_dir: &Path) -> Result<(), ModelError> {
    let (model, mmproj) = paths(data_dir);
    for path in [model, mmproj] {
        for candidate in [path.clone(), PathBuf::from(format!("{}.part", path.to_string_lossy()))] {
            if candidate.exists() {
                fs::remove_file(candidate)?;
            }
        }
    }
    Ok(())
}

/* ---------- Inference (embedded llama.cpp with mtmd) ---------- */

#[cfg(feature = "embedded-llm")]
mod engine {
    use super::*;
    use llama_cpp_2::context::params::LlamaContextParams;
    use llama_cpp_2::llama_batch::LlamaBatch;
    use llama_cpp_2::model::params::LlamaModelParams;
    use llama_cpp_2::model::{LlamaChatMessage, LlamaModel};
    use llama_cpp_2::mtmd::{
        mtmd_default_marker, MtmdBitmap, MtmdContext, MtmdContextParams, MtmdInputText,
    };
    use llama_cpp_2::sampling::LlamaSampler;
    use std::ffi::CString;
    use std::num::NonZeroU32;
    use std::sync::{Mutex, OnceLock};

    struct GlmEngine {
        model: LlamaModel,
        mtmd: MtmdContext,
        threads: i32,
    }

    static ENGINE: OnceLock<Mutex<Option<GlmEngine>>> = OnceLock::new();
    static OCR_LOCK: Mutex<()> = Mutex::new(());

    fn engine_for(data_dir: &Path) -> Result<&'static Mutex<Option<GlmEngine>>, String> {
        let slot = ENGINE.get_or_init(|| Mutex::new(None));
        let mut guard = slot.lock().unwrap_or_else(|p| p.into_inner());
        if guard.is_none() {
            let (model_path, mmproj_path) = paths(data_dir);
            if !is_installed(data_dir) {
                return Err("the GLM-OCR model is not downloaded yet".into());
            }
            let backend = crate::translate::embedded::backend().map_err(|e| e.to_string())?;
            let threads = std::thread::available_parallelism()
                .map(|n| n.get().min(6) as i32)
                .unwrap_or(4)
                .max(1);
            let params = LlamaModelParams::default().with_n_gpu_layers(0);
            let model = LlamaModel::load_from_file(
                backend,
                &model_path,
                &params,
            )
            .map_err(|e| format!("could not load the GLM-OCR model: {e}"))?;
            let mtmd_params = MtmdContextParams {
                use_gpu: false,
                print_timings: false,
                n_threads: threads,
                media_marker: CString::new(mtmd_default_marker()).map_err(|e| e.to_string())?,
                image_min_tokens: -1,
                image_max_tokens: -1,
            };
            let mtmd = MtmdContext::init_from_file(
                &mmproj_path.to_string_lossy(),
                &model,
                &mtmd_params,
            )
            .map_err(|e| format!("could not load the GLM-OCR vision projector: {e}"))?;
            if !mtmd.support_vision() {
                return Err("this model does not accept images".into());
            }
            *guard = Some(GlmEngine { model, mtmd, threads });
        }
        drop(guard);
        Ok(slot)
    }

    /// Runs GLM-OCR on encoded image bytes (JPEG/PNG/WebP/...) and returns the
    /// recognised text. The prompt is GLM-OCR's documented "Text Recognition:"
    /// task; decoding is greedy (temperature 0), as recommended for OCR.
    pub fn recognize(data_dir: &Path, image_bytes: &[u8]) -> Result<String, String> {
        let _lock = OCR_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let slot = engine_for(data_dir)?;
        let mut guard = slot.lock().unwrap_or_else(|p| p.into_inner());
        let engine = guard.as_mut().ok_or_else(|| "the GLM-OCR model is not loaded".to_string())?;
        let backend = crate::translate::embedded::backend().map_err(|e| e.to_string())?;
        let model = &engine.model;

        // Build the chat prompt with the media marker, then tokenize the
        // image + text into multimodal chunks.
        let content = format!("{}Text Recognition:", mtmd_default_marker());
        let message = LlamaChatMessage::new("user".into(), content)
            .map_err(|e| format!("invalid OCR prompt: {e}"))?;
        let prompt = match model.chat_template(None) {
            Ok(template) => model
                .apply_chat_template(&template, &[message], true)
                .map_err(|e| format!("could not apply the chat template: {e}"))?,
            Err(_) => format!(
                "<|user|>\n{}Text Recognition:<|assistant|>\n",
                mtmd_default_marker()
            ),
        };
        let bitmap = MtmdBitmap::from_buffer(&engine.mtmd, image_bytes, false)
            .map_err(|e| format!("the image could not be prepared for OCR: {e}"))?;
        let chunks = engine
            .mtmd
            .tokenize(
                MtmdInputText {
                    text: prompt,
                    add_special: false,
                    parse_special: true,
                },
                &[&bitmap],
            )
            .map_err(|e| format!("the image could not be tokenized for OCR: {e}"))?;
        if chunks.is_empty() {
            return Err("the OCR prompt produced no tokens".into());
        }
        let prompt_tokens = chunks.total_tokens();
        const MAX_NEW: usize = 1400;
        let needed = (prompt_tokens + MAX_NEW + 64) as u32;
        let n_ctx = needed.next_power_of_two().clamp(4096, 8192);
        if prompt_tokens + 16 >= n_ctx as usize {
            return Err(format!(
                "the image is too large to read in one piece ({prompt_tokens} tokens vs context {n_ctx})"
            ));
        }
        let context_params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(n_ctx))
            .with_n_batch(512)
            .with_n_threads(engine.threads)
            .with_n_threads_batch(engine.threads)
            .with_offload_kqv(true);
        let mut ctx = model
            .new_context(backend, context_params)
            .map_err(|e| format!("could not create the OCR context: {e}"))?;

        let n_past = chunks
            .eval_chunks(&mut engine.mtmd, &mut ctx, 0, 0, 512, true)
            .map_err(|e| format!("OCR image evaluation failed: {e}"))?;

        let vocab = model.vocab();
        let mut sampler = LlamaSampler::greedy();
        let mut raw: Vec<u8> = Vec::new();
        let mut pos = n_past;
        let mut batch = LlamaBatch::new(1, 1);
        // After eval_chunks the logits of the last prompt position are the
        // current output (-1 selects the most recent logits).
        for _ in 0..MAX_NEW {
            let token = sampler.sample(&ctx, -1);
            sampler.accept(token);
            if vocab.is_eog(token) {
                break;
            }
            raw.extend_from_slice(&vocab.token_to_piece(token, false, None));
            batch.clear();
            batch
                .add(token, pos, &[0], true)
                .map_err(|e| format!("OCR batch add failed: {e}"))?;
            ctx.decode(&mut batch)
                .map_err(|e| format!("OCR decode failed: {e}"))?;
            pos += 1;
        }
        Ok(String::from_utf8_lossy(&raw).trim().to_string())
    }
}

#[cfg(feature = "embedded-llm")]
pub use engine::recognize;

#[cfg(not(feature = "embedded-llm"))]
pub fn recognize(_data_dir: &Path, _image_bytes: &[u8]) -> Result<String, String> {
    Err("GLM-OCR needs a build with the embedded llama.cpp runtime".into())
}

#[cfg(all(test, feature = "embedded-llm"))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs GLM-OCR model files and GLM_OCR_DATA_DIR / GLM_OCR_IMAGE"]
    fn glm_probe() {
        let dir = std::env::var("GLM_OCR_DATA_DIR").expect("GLM_OCR_DATA_DIR");
        let image = std::env::var("GLM_OCR_IMAGE").expect("GLM_OCR_IMAGE");
        let bytes = fs::read(&image).expect("image file");
        let started = std::time::Instant::now();
        let text = recognize(Path::new(&dir), &bytes).expect("GLM-OCR should read the image");
        eprintln!("GLM_OCR_MS={} \n{text}", started.elapsed().as_millis());
        assert!(!text.trim().is_empty());
    }
}
