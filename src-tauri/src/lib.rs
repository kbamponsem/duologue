mod export;
mod ingest;
mod model;
mod models;
mod ocr_glm;
mod ocr;
mod pipeline;
mod recognition;
mod state;
mod store;
mod translate;

use crate::export::build_bilingual_epub;
use crate::ingest::ingest_bytes;
use crate::model::Book;
use crate::models::{CatalogModel, ModelEntry};
use crate::pipeline::chunker::ChunkConfig;
use crate::pipeline::{
    run_pipeline, translate_one, PipelineEvent, PipelineOptions, PipelineSummary, Progress,
};
use crate::state::AppState;
use crate::store::{
    delete_book as remove_book, list_books, load_book, save_book, TranslationRecord, TranslationStatus,
    TranslationStore,
};
use crate::translate::{create_translator, BackendKind, TranslatorSettings};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Debug, Clone, Serialize)]
struct ParagraphEvent {
    book_id: String,
    record: TranslationRecord,
}

#[derive(Debug, Clone, Serialize)]
struct ErrorEvent {
    book_id: String,
    message: String,
}

#[derive(Debug, Clone, Serialize)]
struct BookSummary {
    id: String,
    title: String,
    subtitle: Option<String>,
    author: Option<String>,
    source_format: model::SourceFormat,
    source_lang: String,
    created_at: u64,
    chapter_count: usize,
    paragraph_count: usize,
    word_count: usize,
    translated_count: usize,
    target_lang: String,
    cover_data_url: Option<String>,
    capture_complete: bool,
}

#[derive(Debug, Clone, Serialize)]
struct RuntimeInfo {
    embedded_llm: bool,
    ocr: bool,
    data_dir: String,
    version: String,
}

#[derive(Debug, Clone, Serialize)]
struct CatalogResponse {
    models: Vec<ModelEntry>,
    warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
struct ModelProgress {
    id: String,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    /// `downloading` | `done` | `cancelled` | `error`
    status: String,
    message: Option<String>,
    path: Option<String>,
}

/// Bundled model catalog merged with an optional remote catalog (newer models
/// can be published as JSON without shipping a new app build) and custom
/// downloads already installed on the device.
#[tauri::command]
async fn get_model_catalog(
    state: State<'_, AppState>,
    extra_url: Option<String>,
) -> Result<CatalogResponse, String> {
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut warnings = Vec::new();
        let mut extra = Vec::new();
        if let Some(url) = extra_url
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
        {
            match models::fetch_catalog(&url) {
                Ok(list) => extra = list,
                Err(err) => warnings.push(format!("Could not load catalog URL: {err}")),
            }
        }
        let entries = models::catalog_with(&data_dir, &extra);
        CatalogResponse { models: entries, warnings }
    })
    .await
    .map_err(|e| e.to_string())
}

/// Starts a background GGUF download. Progress is emitted on
/// `models:progress`, including a final event with status `done`,
/// `cancelled` or `error`.
#[tauri::command]
fn download_model(
    app: AppHandle,
    state: State<'_, AppState>,
    model: CatalogModel,
) -> Result<(), String> {
    models::validate_model(&model).map_err(|e| e.to_string())?;
    let id = models::sanitize_id(&model.id);
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut jobs = state
            .model_jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if jobs.contains_key(&id) {
            return Err(format!("model '{id}' is already downloading"));
        }
        jobs.insert(id.clone(), cancel.clone());
    }

    let data_dir = state.data_dir.clone();
    let app_handle = app.clone();
    let mut model = model;
    model.id = id.clone();

    std::thread::spawn(move || {
        let emit_handle = app_handle.clone();
        let emit_id = id.clone();
        let mut on_progress = |downloaded: u64, total: Option<u64>| {
            let _ = emit_handle.emit(
                "models:progress",
                &ModelProgress {
                    id: emit_id.clone(),
                    downloaded_bytes: downloaded,
                    total_bytes: total,
                    status: "downloading".to_string(),
                    message: None,
                    path: None,
                },
            );
        };
        let outcome = models::download_model(&data_dir, &model, &cancel, &mut on_progress);
        let payload = match outcome {
            Ok(record) => {
                let path = models::models_dir(&data_dir)
                    .join(&record.file_name)
                    .to_string_lossy()
                    .to_string();
                ModelProgress {
                    id: id.clone(),
                    downloaded_bytes: record.model.size_bytes,
                    total_bytes: Some(record.model.size_bytes),
                    status: "done".to_string(),
                    message: None,
                    path: Some(path),
                }
            }
            Err(models::ModelError::Cancelled) => ModelProgress {
                id: id.clone(),
                downloaded_bytes: 0,
                total_bytes: None,
                status: "cancelled".to_string(),
                message: None,
                path: None,
            },
            Err(err) => ModelProgress {
                id: id.clone(),
                downloaded_bytes: 0,
                total_bytes: None,
                status: "error".to_string(),
                message: Some(err.to_string()),
                path: None,
            },
        };
        // Release the job slot before announcing the terminal event so clients
        // can immediately resume or delete the model without a race.
        let state = app_handle.state::<AppState>();
        state
            .model_jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&id);
        let _ = app_handle.emit("models:progress", &payload);
    });

    Ok(())
}

#[tauri::command]
fn cancel_model_download(state: State<'_, AppState>, id: String) {
    let id = models::sanitize_id(&id);
    if let Some(flag) = state
        .model_jobs
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&id)
    {
        flag.store(true, Ordering::Relaxed);
    }
}

#[tauri::command]
fn delete_model(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let id = models::sanitize_id(&id);
    if state
        .model_jobs
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains_key(&id)
    {
        return Err("cancel the download before deleting this model".into());
    }
    models::delete_model(&state.data_dir, &id).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_ocr_status(state: State<'_, AppState>) -> ocr_glm::OcrEngineStatus {
    ocr_glm::status(&state.data_dir)
}

#[tauri::command]
fn get_ocr_engines(state: State<'_, AppState>) -> Vec<ocr::OcrEngineInfo> {
    ocr::page_engines(&state.data_dir)
}

/// Starts downloading the GLM-OCR model pair (decoder + vision projector) in
/// the background. Progress is reported on `models:progress` with id `glm-ocr`.
#[tauri::command]
fn download_ocr_model(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let id = ocr_glm::OCR_MODEL_ID.to_string();
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut jobs = state.model_jobs.lock().unwrap_or_else(|p| p.into_inner());
        if jobs.contains_key(&id) {
            return Err("the GLM-OCR model is already downloading".into());
        }
        jobs.insert(id.clone(), cancel.clone());
    }
    let data_dir = state.data_dir.clone();
    let app_handle = app.clone();
    std::thread::spawn(move || {
        let emit_handle = app_handle.clone();
        let emit_id = id.clone();
        let mut on_progress = |downloaded: u64, total: Option<u64>| {
            let _ = emit_handle.emit(
                "models:progress",
                &ModelProgress {
                    id: emit_id.clone(),
                    downloaded_bytes: downloaded,
                    total_bytes: total,
                    status: "downloading".to_string(),
                    message: None,
                    path: None,
                },
            );
        };
        let outcome = ocr_glm::download(&data_dir, &cancel, &mut on_progress);
        let payload = match outcome {
            Ok(()) => {
                let (model, _) = ocr_glm::paths(&data_dir);
                ModelProgress {
                    id: id.clone(),
                    downloaded_bytes: ocr_glm::TOTAL_BYTES,
                    total_bytes: Some(ocr_glm::TOTAL_BYTES),
                    status: "done".to_string(),
                    message: None,
                    path: Some(model.to_string_lossy().to_string()),
                }
            }
            Err(models::ModelError::Cancelled) => ModelProgress {
                id: id.clone(),
                downloaded_bytes: 0,
                total_bytes: Some(ocr_glm::TOTAL_BYTES),
                status: "cancelled".to_string(),
                message: None,
                path: None,
            },
            Err(err) => ModelProgress {
                id: id.clone(),
                downloaded_bytes: 0,
                total_bytes: Some(ocr_glm::TOTAL_BYTES),
                status: "error".to_string(),
                message: Some(err.to_string()),
                path: None,
            },
        };
        let state = app_handle.state::<AppState>();
        state
            .model_jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&id);
        let _ = app_handle.emit("models:progress", &payload);
    });
    Ok(())
}

#[tauri::command]
fn delete_ocr_model(state: State<'_, AppState>) -> Result<(), String> {
    if state
        .model_jobs
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains_key(ocr_glm::OCR_MODEL_ID)
    {
        return Err("cancel the download before deleting the model".into());
    }
    ocr_glm::delete(&state.data_dir).map_err(|e| e.to_string())
}

/// Page OCR with PP-OCRv5 (`pure-onnx-ocr`) and language-aware post-processing.
#[tauri::command]
async fn ocr_page(
    state: State<'_, AppState>,
    data_base64: String,
    source_lang: String,
) -> Result<ocr::PageOcrResult, String> {
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || ocr::ocr_page(&data_dir, &data_base64, &source_lang))
        .await
        .map_err(|e| e.to_string())?
}

/// Cover OCR with PP-OCRv5 and title/subtitle extraction.
#[tauri::command]
async fn ocr_cover(
    state: State<'_, AppState>,
    data_base64: String,
    source_lang: String,
) -> Result<ocr::CoverOcrResult, String> {
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || ocr::ocr_cover(&data_dir, &data_base64, &source_lang))
        .await
        .map_err(|e| e.to_string())?
}

/// GLM-OCR page recognition + Rust post-processing.
#[tauri::command]
async fn ocr_page_glm(
    state: State<'_, AppState>,
    data_base64: String,
    source_lang: String,
) -> Result<ocr::PageOcrResult, String> {
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = ocr::resize_for_glm(&data_base64, 1600)?;
        let text = ocr_glm::recognize(&data_dir, &bytes)?;
        Ok::<_, String>(ocr::ocr_page_from_text(&text, &source_lang))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// GLM-OCR cover recognition + Rust post-processing and title parsing.
#[tauri::command]
async fn ocr_cover_glm(
    state: State<'_, AppState>,
    data_base64: String,
    source_lang: String,
) -> Result<ocr::CoverOcrResult, String> {
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = ocr::resize_for_glm(&data_base64, 1600)?;
        let text = ocr_glm::recognize(&data_dir, &bytes)?;
        Ok::<_, String>(ocr::ocr_cover_from_text(&text, &source_lang))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_runtime_info(state: State<'_, AppState>) -> RuntimeInfo {
    RuntimeInfo {
        embedded_llm: cfg!(feature = "embedded-llm"),
        // Text recognition (PP-OCRv5 + bundled models) is compiled into every build.
        ocr: true,
        data_dir: state.data_dir.to_string_lossy().to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

#[tauri::command]
fn import_book(
    state: State<'_, AppState>,
    file_name: String,
    data_base64: String,
    source_lang: Option<String>,
    ocr_text: Option<String>,
    ocr_blocks: Option<Vec<ocr::OcrBlock>>,
) -> Result<Book, String> {
    let payload = data_base64
        .split_once("base64,")
        .map(|(_, b)| b)
        .unwrap_or(&data_base64);
    let bytes = BASE64
        .decode(payload.trim())
        .map_err(|e| format!("invalid file payload: {e}"))?;
    if bytes.is_empty() {
        return Err("the selected file is empty".into());
    }
    let default_source = state
        .settings
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .source_lang
        .clone();
    let source_lang = source_lang.unwrap_or(default_source);
    let is_image = matches!(
        std::path::Path::new(&file_name)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "tif" | "tiff" | "bmp" | "heic")
    );
    let book = if is_image {
        match (ocr_blocks, ocr_text) {
            (Some(blocks), _) if !blocks.is_empty() => {
                ingest::ingest_ocr_blocks(&file_name, blocks, &source_lang).map_err(|e| e.to_string())?
            }
            (_, Some(text)) => {
                ingest::ingest_ocr_text(&file_name, &text, &source_lang).map_err(|e| e.to_string())?
            }
            _ => ingest_bytes(&file_name, &bytes, &source_lang).map_err(|e| e.to_string())?,
        }
    } else {
        ingest_bytes(&file_name, &bytes, &source_lang).map_err(|e| e.to_string())?
    };
    save_book(&state.data_dir, &book).map_err(|e| e.to_string())?;
    Ok(book)
}

fn opposite_lang(lang: &str) -> String {
    if lang == "fr" { "en".to_string() } else { "fr".to_string() }
}

/// Effective target language for a book: its own saved choice first, then the
/// caller's request, then the global default, never the book's own language.
fn effective_target_for(book: &model::Book, requested: Option<&str>, configured: &str) -> String {
    let candidate = book
        .target_lang
        .as_deref()
        .filter(|lang| *lang == "fr" || *lang == "en")
        .or(requested.filter(|lang| *lang == "fr" || *lang == "en"))
        .unwrap_or(configured);
    if candidate == book.source_lang {
        opposite_lang(&book.source_lang)
    } else {
        candidate.to_string()
    }
}

/// Sets the translation pair (book language -> translate into) for one book.
/// The choice is stored on the book, not globally.
#[tauri::command]
fn set_book_languages(
    state: State<'_, AppState>,
    book_id: String,
    source_lang: String,
    target_lang: String,
) -> Result<Book, String> {
    if !matches!(source_lang.as_str(), "fr" | "en") || !matches!(target_lang.as_str(), "fr" | "en") {
        return Err("Unsupported language. Choose French or English.".into());
    }
    if source_lang == target_lang {
        return Err("Books are not translated into their own language.".into());
    }
    if state
        .jobs
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains_key(&book_id)
    {
        return Err("Stop translating this book before changing its languages.".into());
    }
    let mut book = load_book(&state.data_dir, &book_id).map_err(|e| e.to_string())?;
    book.source_lang = source_lang;
    book.target_lang = Some(target_lang);
    save_book(&state.data_dir, &book).map_err(|e| e.to_string())?;
    Ok(book)
}

#[tauri::command]
fn list_library(state: State<'_, AppState>) -> Result<Vec<BookSummary>, String> {
    let configured_target = state
        .settings
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .target_lang
        .clone();
    let books = list_books(&state.data_dir).map_err(|e| e.to_string())?;
    let mut summaries = Vec::with_capacity(books.len());
    for book in books {
        // Per-book translation pair (falls back to the global default for
        // books created before target_lang was stored).
        let target_lang = effective_target_for(&book, None, &configured_target);
        let translated_count = TranslationStore::load(&state.data_dir, &book.id, &target_lang)
            .map(|s| s.translated_count(&book))
            .unwrap_or(0);
        summaries.push(BookSummary {
            id: book.id.clone(),
            title: book.title.clone(),
            subtitle: book.subtitle.clone(),
            author: book.author.clone(),
            source_format: book.source_format,
            source_lang: book.source_lang.clone(),
            created_at: book.created_at,
            chapter_count: book.chapters.len(),
            paragraph_count: book.paragraph_count(),
            word_count: book.word_count(),
            translated_count,
            target_lang: target_lang.clone(),
            cover_data_url: book.cover_data_url.clone(),
            capture_complete: book.capture_complete,
        });
    }
    Ok(summaries)
}

/// Removes a book and its saved translations from the library. A book that is
/// currently being translated must be stopped first.
#[tauri::command]
fn delete_book(state: State<'_, AppState>, book_id: String) -> Result<(), String> {
    if state
        .jobs
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains_key(&book_id)
    {
        return Err("Stop translating this book before removing it from the library.".into());
    }
    remove_book(&state.data_dir, &book_id).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_book(state: State<'_, AppState>, book_id: String) -> Result<Book, String> {
    load_book(&state.data_dir, &book_id).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_translations(
    state: State<'_, AppState>,
    book_id: String,
    target_lang: String,
) -> Result<TranslationStore, String> {
    TranslationStore::load(&state.data_dir, &book_id, &target_lang).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> TranslatorSettings {
    state
        .settings
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
}

#[tauri::command]
fn save_settings(
    state: State<'_, AppState>,
    settings: TranslatorSettings,
) -> Result<TranslatorSettings, String> {
    state.save_settings(settings)
}

/// Validates configuration and immediately (re)starts a background translation
/// job for the whole book. Progress arrives through Tauri events:
/// `translation:progress`, `translation:paragraph`, `translation:done`, `translation:error`.
#[tauri::command]
async fn start_translation(
    app: AppHandle,
    state: State<'_, AppState>,
    book_id: String,
    target_lang: Option<String>,
    force: Option<bool>,
    chapter_index: Option<usize>,
) -> Result<(), String> {
    let book = load_book(&state.data_dir, &book_id).map_err(|e| e.to_string())?;
    if let Some(index) = chapter_index {
        if index >= book.chapters.len() {
            return Err("that page is no longer in the book".into());
        }
    }
    let mut settings = state
        .settings
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    settings = settings.normalized();
    settings.validate().map_err(|e| e.to_string())?;
    let configured_target = settings.target_lang.clone();
    let target_lang = effective_target_for(&book, target_lang.as_deref(), &configured_target);
    settings.target_lang = target_lang.clone();
    if book.target_lang.as_deref() != Some(target_lang.as_str()) {
        let mut stored = book.clone();
        stored.target_lang = Some(target_lang.clone());
        let _ = save_book(&state.data_dir, &stored);
    }

    // Cancel any job already running for this book, then register the new one.
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut jobs = state.jobs.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(previous) = jobs.insert(book_id.clone(), cancel.clone()) {
            previous.store(true, Ordering::Relaxed);
        }
    }

    let data_dir = state.data_dir.clone();
    let app_handle = app.clone();
    let force = force.unwrap_or(false);

    // Run the blocking model work on Tauri's blocking pool so neither the
    // command handler nor the UI thread is held while pages translate.
    let _ = tauri::async_runtime::spawn_blocking(move || {
        let job_key = book_id.clone();
        let outcome: Result<(), String> = (|| {
            let translator = create_translator(&settings).map_err(|e| e.to_string())?;
            let opts = PipelineOptions {
                source_lang: book.source_lang.clone(),
                target_lang: target_lang.clone(),
                glossary: Vec::new(),
                chunk: ChunkConfig::default(),
                chapter_index,
            };

            let mut store = TranslationStore::load(&data_dir, &book.id, &target_lang)
                .map_err(|e| e.to_string())?;
            if force {
                // Re-translate everything for this target language.
                store.entries.retain(|_, r| r.target_lang != target_lang);
            }

            let app_events = app_handle.clone();
            let app_paragraph = app_handle.clone();
            let app_checkpoint = app_handle.clone();

            let summary = run_pipeline(
                &book,
                &mut store,
                translator.as_ref(),
                &opts,
                &cancel,
                &mut |event| match event {
                    PipelineEvent::Progress(progress) => {
                        let _ = app_events.emit("translation:progress", &progress);
                    }
                    PipelineEvent::Paragraph(record) => {
                        let _ = app_paragraph.emit(
                            "translation:paragraph",
                            &ParagraphEvent { book_id: book.id.clone(), record },
                        );
                    }
                },
                &mut |checkpoint| {
                    let mut to_save = checkpoint.clone();
                    let _ = to_save.save(&data_dir);
                    let _ = &app_checkpoint;
                },
            )
            .map_err(|e| e.to_string())?;

            store.save(&data_dir).map_err(|e| e.to_string())?;
            app_handle
                .emit("translation:done", &summary)
                .map_err(|e| e.to_string())?;
            Ok(())
        })();

        if let Err(message) = outcome {
            let _ = app_handle.emit(
                "translation:error",
                &ErrorEvent { book_id: job_key.clone(), message },
            );
        }
        let state = app_handle.state::<AppState>();
        state
            .jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&job_key);
    });

    Ok(())
}

#[tauri::command]
fn cancel_translation(state: State<'_, AppState>, book_id: String) {
    let jobs = state.jobs.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(flag) = jobs.get(&book_id) {
        flag.store(true, Ordering::Relaxed);
    }
}

/// Translates a single paragraph in the background (per-paragraph reader
/// button) so the reading view stays responsive.
#[tauri::command]
async fn translate_paragraph(
    app: AppHandle,
    state: State<'_, AppState>,
    book_id: String,
    paragraph_id: String,
    target_lang: Option<String>,
    force: Option<bool>,
) -> Result<TranslationRecord, String> {
    let data_dir = state.data_dir.clone();
    let mut settings = state
        .settings
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    settings = settings.normalized();
    tauri::async_runtime::spawn_blocking(move || {
        let book = load_book(&data_dir, &book_id).map_err(|e| e.to_string())?;
        let paragraph = book
            .find_paragraph(&paragraph_id)
            .cloned()
            .ok_or_else(|| format!("paragraph {paragraph_id} not found"))?;

        let configured_target = settings.target_lang.clone();
        let target_lang = effective_target_for(&book, target_lang.as_deref(), &configured_target);
        settings.target_lang = target_lang.clone();

        let mut store = TranslationStore::load(&data_dir, &book_id, &target_lang)
            .map_err(|e| e.to_string())?;
        let translator = create_translator(&settings).map_err(|e| e.to_string())?;
        if !force.unwrap_or(false) {
            if let Some(existing) = store.reusable(&paragraph, &target_lang, &translator.model_id()) {
                return Ok(existing.clone());
            }
        }

        let opts = PipelineOptions {
            source_lang: book.source_lang.clone(),
            target_lang: target_lang.clone(),
            glossary: Vec::new(),
            chunk: ChunkConfig::default(),
            chapter_index: None,
        };
        let record = translate_one(&book, &paragraph, translator.as_ref(), &opts)
            .map_err(|e| e.to_string())?;
        store.put(record.clone());
        store.save(&data_dir).map_err(|e| e.to_string())?;
        let _ = app.emit(
            "translation:paragraph",
            &ParagraphEvent { book_id: book.id.clone(), record: record.clone() },
        );
        Ok(record)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Marks a translated paragraph as reviewed: clears its review warnings and
/// stores it as an accepted (`ok`) translation.
#[tauri::command]
async fn confirm_translation(
    app: AppHandle,
    state: State<'_, AppState>,
    book_id: String,
    paragraph_id: String,
    target_lang: Option<String>,
) -> Result<TranslationRecord, String> {
    let data_dir = state.data_dir.clone();
    let settings = state
        .settings
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
        .normalized();
    tauri::async_runtime::spawn_blocking(move || {
        let book = load_book(&data_dir, &book_id).map_err(|e| e.to_string())?;
        let target = effective_target_for(&book, target_lang.as_deref(), &settings.target_lang);
        let mut store = TranslationStore::load(&data_dir, &book_id, &target)
            .map_err(|e| e.to_string())?;
        let record = store
            .entries
            .get_mut(&paragraph_id)
            .ok_or_else(|| "There is no translation to confirm for this paragraph.".to_string())?;
        record.status = TranslationStatus::Ok;
        record.warnings.clear();
        record.updated_at = model::now_secs();
        let record = record.clone();
        store.put(record.clone());
        store.save(&data_dir).map_err(|e| e.to_string())?;
        let _ = app.emit(
            "translation:paragraph",
            &ParagraphEvent { book_id: book.id.clone(), record: record.clone() },
        );
        Ok(record)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Builds the bilingual EPUB (original paragraph followed by translated
/// paragraph) and writes it under `<app data>/exports/`. Returns the file path.
/* ---------- Physical-copy capture ---------- */

fn decode_capture_image(data_base64: &str) -> Result<Vec<u8>, String> {
    let payload = data_base64
        .split_once("base64,")
        .map(|(_, b)| b)
        .unwrap_or(data_base64);
    let bytes = BASE64
        .decode(payload.trim())
        .map_err(|_| "The photo could not be read. Try taking it again.".to_string())?;
    if bytes.is_empty() {
        return Err("The photo is empty. Try taking it again.".into());
    }
    Ok(bytes)
}

/// Starts a progressive capture session for a physical book. Pages are added
/// one photo at a time with `capture_page` and become chapters of this book.
#[tauri::command]
fn capture_start(
    state: State<'_, AppState>,
    source_lang: Option<String>,
    target_lang: Option<String>,
) -> Result<Book, String> {
    let (default_source, default_target) = {
        let settings = state.settings.lock().unwrap_or_else(|p| p.into_inner());
        (settings.source_lang.clone(), settings.target_lang.clone())
    };
    let source_lang = source_lang.unwrap_or(default_source);
    let target_lang = target_lang
        .filter(|lang| matches!(lang.as_str(), "fr" | "en") && *lang != source_lang)
        .or_else(|| {
            (default_target != source_lang && matches!(default_target.as_str(), "fr" | "en"))
                .then_some(default_target)
        })
        .unwrap_or_else(|| opposite_lang(&source_lang));
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let book = Book {
        id: format!("cap-{}", model::hash_text(&format!("capture:{stamp}:{}", std::process::id()))),
        title: "Captured book".to_string(),
        subtitle: None,
        author: None,
        source_format: model::SourceFormat::Image,
        source_lang,
        target_lang: Some(target_lang),
        created_at: model::now_secs(),
        chapters: Vec::new(),
        cover_data_url: None,
        capture_complete: false,
    };
    save_book(&state.data_dir, &book).map_err(|e| e.to_string())?;
    Ok(book)
}

/// Stores the photographed cover as the book's cover (shown in the library,
/// the reader preview and the exported EPUB). When the frontend already
/// recognised text on the cover it is passed as `ocr_text`; the first
/// paragraph becomes the book title and the remaining text the subtitle.
/// Without `ocr_text` the built-in fallback engine is used.
#[tauri::command]
fn capture_cover(
    state: State<'_, AppState>,
    book_id: String,
    data_base64: String,
    mime: Option<String>,
    ocr_text: Option<String>,
) -> Result<Book, String> {
    let bytes = decode_capture_image(&data_base64)?;
    let mime = mime.unwrap_or_else(|| "image/jpeg".to_string());
    let mime = if mime.starts_with("image/") { mime } else { "image/jpeg".to_string() };
    let mut book = load_book(&state.data_dir, &book_id).map_err(|e| e.to_string())?;
    book.cover_data_url = Some(format!("data:{mime};base64,{}", BASE64.encode(&bytes)));
    // Cover OCR happens in the frontend right after the image is stored; the
    // title/subtitle then arrive via capture_details. Only use ocr_text here
    // when a caller explicitly supplies it, so storing a cover is instant.
    if let Some(text) = ocr_text {
        let (title, subtitle) = ingest::image::split_cover_title(&text);
        if !title.is_empty() {
            book.title = title;
            book.subtitle = subtitle;
        }
    }
    save_book(&state.data_dir, &book).map_err(|e| e.to_string())?;
    Ok(book)
}

/// Updates the book title and optional subtitle (typed by the reader or
/// filled from cover OCR).
#[tauri::command]
fn capture_details(
    state: State<'_, AppState>,
    book_id: String,
    title: String,
    subtitle: Option<String>,
) -> Result<Book, String> {
    let mut book = load_book(&state.data_dir, &book_id).map_err(|e| e.to_string())?;
    let title = model::normalize_ws(&title);
    if title.is_empty() {
        return Err("Give the book a title first.".into());
    }
    book.title = title.chars().take(120).collect();
    book.subtitle = subtitle
        .map(|s| model::normalize_ws(&s))
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(160).collect());
    save_book(&state.data_dir, &book).map_err(|e| e.to_string())?;
    Ok(book)
}

/// Detects a two-page spread in one photo and returns the split page images
/// (or the original image for a single-page photo).
#[tauri::command]
async fn split_capture_pages(data_base64: String) -> Result<Vec<ocr::CapturePageImage>, String> {
    tauri::async_runtime::spawn_blocking(move || ocr::split_capture_pages(&data_base64))
        .await
        .map_err(|e| e.to_string())?
}

/// Recognises one photographed page and appends it as the next chapter
/// ("Page N"). `ocr_blocks` carries structured layout/title metadata from the
/// device OCR; `ocr_text` is plain text; when both are absent the built-in
/// engine reads the image. Existing
/// paragraph ids stay stable because ids are assigned in reading order, so
/// translations already made remain valid.
#[tauri::command]
async fn capture_page(
    state: State<'_, AppState>,
    book_id: String,
    data_base64: String,
    ocr_text: Option<String>,
    ocr_blocks: Option<Vec<ocr::OcrBlock>>,
    page_number: Option<u32>,
) -> Result<Book, String> {
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        capture_page_sync(&data_dir, book_id, data_base64, ocr_text, ocr_blocks, page_number)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn capture_page_sync(
    data_dir: &std::path::Path,
    book_id: String,
    data_base64: String,
    ocr_text: Option<String>,
    ocr_blocks: Option<Vec<ocr::OcrBlock>>,
    page_number: Option<u32>,
) -> Result<Book, String> {
    let bytes = decode_capture_image(&data_base64)?;
    let mut book = load_book(data_dir, &book_id).map_err(|e| e.to_string())?;
    let paragraphs: Vec<model::Paragraph> = match ocr_blocks {
        Some(blocks) if !blocks.is_empty() => blocks
            .into_iter()
            .map(ocr::paragraph_from_block)
            .filter(|p| !p.text.trim().is_empty())
            .collect(),
        _ => match ocr_text {
            Some(text) => ingest::image::paragraphs_from_ocr(&text)
                .into_iter()
                .map(|text| model::Paragraph { id: String::new(), text, ..Default::default() })
                .collect(),
            None => ingest::image::recognize_blocks(&bytes, &book.source_lang)
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(ocr::paragraph_from_block)
                .collect(),
        },
    };
    if paragraphs.is_empty() {
        return Err("no text was recognised in the image".into());
    }
    let thumbnail = ocr::thumbnail_data_url(&bytes);
    let resolved_page_number = if book.source_format == model::SourceFormat::Image {
        page_number.or_else(|| ocr::detect_page_number_from_bytes(&bytes))
    } else {
        page_number
    };
    book.chapters.push(model::Chapter {
        id: String::new(),
        title: Some(format!("Page {}", book.chapters.len() + 1)),
        thumbnail_data_url: thumbnail,
        page_number: resolved_page_number,
        page_number_checked: true,
        paragraphs,
        ..Default::default()
    });
    if book.source_format == model::SourceFormat::Image {
        // Backfill printed page numbers for pages captured before this field
        // existed by reading the bottom band of their stored thumbnails.
        for chapter in book.chapters.iter_mut() {
            if chapter.page_number.is_none() && !chapter.page_number_checked {
                if let Some(url) = &chapter.thumbnail_data_url {
                    if let Some(number) = ocr::detect_page_number_from_data_url(url) {
                        chapter.page_number = Some(number);
                    }
                }
                chapter.page_number_checked = true;
            }
        }
        let order = numbered_page_order(&book.chapters);
        let identity = order.iter().enumerate().all(|(index, &chapter)| index == chapter);
        if identity {
            Book::assign_ids(&mut book.chapters);
        } else {
            apply_chapter_order(data_dir, &mut book, order)?;
        }
    } else {
        Book::assign_ids(&mut book.chapters);
    }
    book.capture_complete = false;
    save_book(data_dir, &book).map_err(|e| e.to_string())?;
    Ok(book)
}

/// Removes one captured page (chapter) from a book, renumbers the remaining
/// pages ("Page 1", "Page 2", ...) and remaps the translation memory so the
/// translations of later pages stay attached to their paragraphs.
#[tauri::command]
fn capture_remove_page(
    state: State<'_, AppState>,
    book_id: String,
    chapter_id: String,
) -> Result<Book, String> {
    if state
        .jobs
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains_key(&book_id)
    {
        return Err("Stop translating this book before removing a page.".into());
    }
    let mut book = load_book(&state.data_dir, &book_id).map_err(|e| e.to_string())?;
    let position = book
        .chapters
        .iter()
        .position(|c| c.id == chapter_id)
        .ok_or_else(|| "this page is no longer in the capture".to_string())?;
    let removed_ids: HashSet<String> = book.chapters[position]
        .paragraphs
        .iter()
        .map(|p| p.id.clone())
        .collect();
    let old_ids: Vec<String> = book
        .chapters
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != position)
        .flat_map(|(_, chapter)| chapter.paragraphs.iter().map(|p| p.id.clone()))
        .collect();
    book.chapters.remove(position);
    if book.source_format == model::SourceFormat::Image {
        for (index, chapter) in book.chapters.iter_mut().enumerate() {
            chapter.title = Some(format!("Page {}", index + 1));
        }
    }
    Book::assign_ids(&mut book.chapters);
    let new_ids: Vec<String> = book
        .chapters
        .iter()
        .flat_map(|chapter| chapter.paragraphs.iter().map(|p| p.id.clone()))
        .collect();
    let id_map: HashMap<String, String> = old_ids.into_iter().zip(new_ids).collect();
    remap_translations(&state.data_dir, &book_id, &id_map, &removed_ids)
        .map_err(|e| e.to_string())?;
    save_book(&state.data_dir, &book).map_err(|e| e.to_string())?;
    Ok(book)
}

/// Computes the chapter order with numbered pages sorted by their printed
/// page number, leaving unnumbered pages in their existing slots.
fn numbered_page_order(chapters: &[model::Chapter]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..chapters.len()).collect();
    let slots: Vec<usize> = chapters
        .iter()
        .enumerate()
        .filter(|(_, chapter)| chapter.page_number.is_some())
        .map(|(index, _)| index)
        .collect();
    let mut seen_numbers = HashSet::new();
    if slots.iter().any(|&index| !seen_numbers.insert(chapters[index].page_number.unwrap_or(0))) {
        // Duplicate folios usually mean an OCR misread; don't reshuffle the book.
        return order;
    }
    let mut sorted = slots.clone();
    sorted.sort_by_key(|&index| chapters[index].page_number.unwrap_or(u32::MAX));
    for (slot, chapter_index) in slots.into_iter().zip(sorted) {
        order[slot] = chapter_index;
    }
    order
}

/// Applies a permutation of chapters, renumbers captured pages "Page 1..N"
/// and remaps translation memory so translations follow their page.
fn apply_chapter_order(
    data_dir: &std::path::Path,
    book: &mut Book,
    order: Vec<usize>,
) -> Result<(), String> {
    let count = book.chapters.len();
    if order.len() != count {
        return Err("the page order does not match the captured pages".into());
    }
    let mut seen = HashSet::new();
    for index in &order {
        if *index >= count || !seen.insert(*index) {
            return Err("a page appears twice in the new order".into());
        }
    }
    let old_ids_by_chapter: Vec<Vec<String>> = book
        .chapters
        .iter()
        .map(|chapter| chapter.paragraphs.iter().map(|p| p.id.clone()).collect())
        .collect();
    let reordered: Vec<model::Chapter> = order.iter().map(|index| book.chapters[*index].clone()).collect();
    let old_ids_in_new_order: Vec<&Vec<String>> = order.iter().map(|index| &old_ids_by_chapter[*index]).collect();
    book.chapters = reordered;
    if book.source_format == model::SourceFormat::Image {
        for (index, chapter) in book.chapters.iter_mut().enumerate() {
            chapter.title = Some(format!("Page {}", index + 1));
        }
    }
    Book::assign_ids(&mut book.chapters);
    let mut id_map: HashMap<String, String> = HashMap::new();
    for (chapter, old_ids) in book.chapters.iter().zip(old_ids_in_new_order) {
        for (old_id, paragraph) in old_ids.iter().zip(chapter.paragraphs.iter()) {
            if !old_id.is_empty() {
                id_map.insert(old_id.clone(), paragraph.id.clone());
            }
        }
    }
    remap_translations(data_dir, &book.id, &id_map, &HashSet::new()).map_err(|e| e.to_string())?;
    Ok(())
}

/// Reorders captured pages to match `chapter_ids` (the complete set of
/// current chapter ids in the desired order), renumbers them "Page 1..N" and
/// remaps translation memory so translations follow their page.
fn reorder_book_pages(
    data_dir: &std::path::Path,
    book: &mut Book,
    chapter_ids: &[String],
) -> Result<(), String> {
    if chapter_ids.len() != book.chapters.len() {
        return Err("the page order does not match the captured pages".into());
    }
    let mut index_by_id: HashMap<&str, usize> = HashMap::new();
    for (index, chapter) in book.chapters.iter().enumerate() {
        index_by_id.insert(chapter.id.as_str(), index);
    }
    let mut order: Vec<usize> = Vec::with_capacity(chapter_ids.len());
    for id in chapter_ids {
        let Some(&index) = index_by_id.get(id.as_str()) else {
            return Err("a page in the new order is no longer in the capture".into());
        };
        order.push(index);
    }
    apply_chapter_order(data_dir, book, order)
}

/// Reorders captured pages (chapters) in a capture book. Blocked while a
/// translation job is running so the job never writes against moving ids.
#[tauri::command]
fn capture_reorder_pages(
    state: State<'_, AppState>,
    book_id: String,
    chapter_ids: Vec<String>,
) -> Result<Book, String> {
    if state
        .jobs
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains_key(&book_id)
    {
        return Err("Stop translating this book before reordering pages.".into());
    }
    let mut book = load_book(&state.data_dir, &book_id).map_err(|e| e.to_string())?;
    reorder_book_pages(&state.data_dir, &mut book, &chapter_ids)?;
    save_book(&state.data_dir, &book).map_err(|e| e.to_string())?;
    Ok(book)
}

/// After removing a page, paragraph ids shift because ids follow reading
/// order. Move every saved translation (for every target language) to the new
/// id and drop records that belonged to the removed page.
fn remap_translations(
    data_dir: &std::path::Path,
    book_id: &str,
    id_map: &HashMap<String, String>,
    removed_ids: &HashSet<String>,
) -> Result<(), store::StoreError> {
    let dir = store::book_dir(data_dir, book_id);
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(target_lang) = name
            .strip_prefix("translations-")
            .and_then(|rest| rest.strip_suffix(".json"))
        else {
            continue;
        };
        let mut store = TranslationStore::load(data_dir, book_id, target_lang)?;
        let previous = std::mem::take(&mut store.entries);
        for (old_id, mut record) in previous {
            if removed_ids.contains(&old_id) {
                continue;
            }
            if let Some(new_id) = id_map.get(&old_id) {
                record.paragraph_id = new_id.clone();
                store.entries.insert(new_id.clone(), record);
            } else {
                store.entries.insert(old_id, record);
            }
        }
        store.save(data_dir)?;
    }
    Ok(())
}

/// Marks a capture session as finished so it stops offering "Continue capturing".
#[tauri::command]
fn capture_finish(state: State<'_, AppState>, book_id: String) -> Result<Book, String> {
    let mut book = load_book(&state.data_dir, &book_id).map_err(|e| e.to_string())?;
    // An OR gate: a cover on its own, or at least one page, is enough to
    // finish now; more pages can be added later.
    if book.chapters.is_empty() && book.cover_data_url.is_none() {
        return Err("Capture a cover or at least one page before finishing.".into());
    }
    book.capture_complete = true;
    save_book(&state.data_dir, &book).map_err(|e| e.to_string())?;
    Ok(book)
}

#[tauri::command]
fn export_bilingual_epub(
    state: State<'_, AppState>,
    book_id: String,
    target_lang: String,
) -> Result<String, String> {
    let book = load_book(&state.data_dir, &book_id).map_err(|e| e.to_string())?;
    let store = TranslationStore::load(&state.data_dir, &book_id, &target_lang)
        .map_err(|e| e.to_string())?;
    let bytes = build_bilingual_epub(&book, &store, &target_lang).map_err(|e| e.to_string())?;
    let exports_dir = state.data_dir.join("exports");
    std::fs::create_dir_all(&exports_dir).map_err(|e| e.to_string())?;
    let safe_title: String = book
        .title
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(40)
        .collect();
    let file_name = format!(
        "{}-bilingual-{}.epub",
        if safe_title.is_empty() { book_id.clone() } else { safe_title },
        target_lang
    );
    let path: PathBuf = exports_dir.join(file_name);
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

#[cfg(test)]
mod export_tests {
    use super::*;
    use crate::model::{build_book, Chapter, Paragraph, SourceFormat};
    use crate::store::{TranslationRecord, TranslationStatus};

    #[test]
    fn exported_epub_round_trips_through_the_ingest_pipeline() {
        let mut chapters = vec![Chapter {
            id: String::new(),
            title: Some("Chapter One".into()),
            thumbnail_data_url: None,
            page_number: None,
            page_number_checked: false,
            paragraphs: vec![
                Paragraph { id: String::new(), text: "Chapter One".into(), heading: true,
                    ..Default::default()
},
                Paragraph { id: String::new(), text: "It was a bright cold day in April.".into(), heading: false,
                    ..Default::default()
},
            ],
        }];
        Book::assign_ids(&mut chapters);
        let mut book = build_book("Nineteen Eighty-Four", None, SourceFormat::Text, "en", chapters, b"src");
        // 1x1 transparent PNG as a captured cover.
        book.cover_data_url = Some(
            "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII="
                .to_string(),
        );

        let mut store = TranslationStore::new(&book.id, "fr");
        for paragraph in &book.chapters[0].paragraphs {
            store.put(TranslationRecord {
                paragraph_id: paragraph.id.clone(),
                text: format!("FR: {}", paragraph.text),
                source_hash: model::hash_text(&paragraph.text),
                target_lang: "fr".into(),
                model: "test".into(),
                status: TranslationStatus::Ok,
                warnings: vec![],
                updated_at: 0,
            });
        }

        let epub = build_bilingual_epub(&book, &store, "fr").unwrap();
        assert_eq!(&epub[..4], b"PK\x03\x04");

        let ingested = ingest_bytes("out.epub", &epub, "en").unwrap();
        assert_eq!(ingested.title, "Nineteen Eighty-Four");
        assert!(
            ingested.cover_data_url.as_deref().unwrap_or("").starts_with("data:image/png;base64,"),
            "the exported EPUB should carry the cover image"
        );
        let texts: Vec<(bool, String)> = ingested.chapters[0]
            .paragraphs
            .iter()
            .map(|p| (p.heading, p.text.clone()))
            .collect();
        assert_eq!(
            texts,
            vec![
                (true, "Chapter One".to_string()),
                (true, "FR: Chapter One".to_string()),
                (false, "It was a bright cold day in April.".to_string()),
                (false, "FR: It was a bright cold day in April.".to_string()),
            ]
        );
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .map_err(|e| format!("could not resolve app data directory: {e}"))?;
            std::fs::create_dir_all(&data_dir)?;
            app.manage(AppState::new(data_dir));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_runtime_info,
            import_book,
            list_library,
            get_book,
            delete_book,
            get_translations,
            get_settings,
            save_settings,
            start_translation,
            cancel_translation,
            translate_paragraph,
            confirm_translation,
            export_bilingual_epub,
            get_model_catalog,
            download_model,
            cancel_model_download,
            delete_model,
            get_ocr_status,
            get_ocr_engines,
            download_ocr_model,
            delete_ocr_model,
            ocr_page,
            ocr_cover,
            ocr_page_glm,
            ocr_cover_glm,
            set_book_languages,
            capture_start,
            capture_cover,
            capture_details,
            capture_page,
            split_capture_pages,
            capture_remove_page,
            capture_reorder_pages,
            capture_finish
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

// Keep otherwise-unused exports referenced so `cargo build` stays warning-free
// while the scaffold is being extended.
#[allow(dead_code)]
fn _typecheck(_: BackendKind, _: &TranslationStatus, _: &PipelineSummary, _: &Progress) {}

#[cfg(test)]
mod page_removal_tests {
    use super::*;
    use crate::model::{build_book, Chapter, Paragraph, SourceFormat};
    use crate::store::{TranslationRecord, TranslationStatus};

    #[test]
    fn per_book_target_language_overrides_the_global_default() {
        let mut chapters = vec![Chapter {
            id: String::new(),
            title: None,
            thumbnail_data_url: None,
            page_number: None,
            page_number_checked: false,
            paragraphs: vec![Paragraph { id: String::new(), text: "Hello.".into(), heading: false,
                ..Default::default()
}],
        }];
        Book::assign_ids(&mut chapters);
        let mut book = build_book("English book", None, SourceFormat::Text, "en", chapters, b"en");
        // No explicit choice: the global target (en) would be the same language,
        // so it flips to French.
        assert_eq!(effective_target_for(&book, None, "en"), "fr");
        // Explicit per-book choice wins over a different global default.
        book.target_lang = Some("fr".into());
        assert_eq!(effective_target_for(&book, None, "en"), "fr");
        // A source change that would collide with the book target flips safely.
        book.source_lang = "fr".into();
        assert_eq!(effective_target_for(&book, None, "en"), "en");
        // Caller request wins over the stored per-book choice.
        book.source_lang = "en".into();
        assert_eq!(effective_target_for(&book, Some("fr"), "en"), "fr");
    }

    #[test]
    fn remapping_translations_moves_later_pages_and_drops_the_removed_page() {
        let dir = std::env::temp_dir().join(format!(
            "brt-remove-page-{}-{}",
            std::process::id(),
            model::now_secs()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut chapters: Vec<Chapter> = (0..3)
            .map(|index| Chapter {
                id: String::new(),
                title: Some(format!("Page {}", index + 1)),
                thumbnail_data_url: None,
                page_number: None,
                page_number_checked: false,
                paragraphs: vec![Paragraph {
                    id: String::new(),
                    text: format!("Texte de la page {}", index + 1),
                    heading: false,
                    ..Default::default()
}],
            })
            .collect();
        Book::assign_ids(&mut chapters);
        let old_ids: Vec<String> = chapters
            .iter()
            .flat_map(|c| c.paragraphs.iter().map(|p| p.id.clone()))
            .collect();
        let mut book = build_book("Capture", None, SourceFormat::Image, "fr", chapters, b"capture");
        book.id = "cap-test".into();
        save_book(&dir, &book).unwrap();
        let mut store = TranslationStore::new("cap-test", "en");
        for (index, id) in old_ids.iter().enumerate() {
            store.put(TranslationRecord {
                paragraph_id: id.clone(),
                text: format!("Page {} translated", index + 1),
                source_hash: model::hash_text(&format!("Texte de la page {}", index + 1)),
                target_lang: "en".into(),
                model: "test".into(),
                status: TranslationStatus::Ok,
                warnings: vec![],
                updated_at: 0,
            });
        }
        store.save(&dir).unwrap();

        // Remove the middle chapter (p-000002) and shift the last chapter to p-000002.
        let mut map = HashMap::new();
        map.insert(old_ids[2].clone(), old_ids[1].clone());
        let removed: HashSet<String> = [old_ids[1].clone()].into_iter().collect();
        remap_translations(&dir, "cap-test", &map, &removed).unwrap();

        let after = TranslationStore::load(&dir, "cap-test", "en").unwrap();
        assert_eq!(after.entries.len(), 2);
        assert_eq!(after.entries.get(&old_ids[0]).unwrap().text, "Page 1 translated");
        // The removed middle page's record is gone and page 3 now lives at its id.
        assert!(!after.entries.contains_key(&old_ids[2]));
        let moved = after.entries.get(&old_ids[1]).unwrap();
        assert_eq!(moved.paragraph_id, old_ids[1]);
        assert_eq!(moved.text, "Page 3 translated");
        std::fs::remove_dir_all(dir).ok();
    }
    #[test]
    fn printed_page_numbers_auto_sort_new_and_existing_pages() {
        let chapter = |number: Option<u32>| Chapter { page_number: number, ..Default::default() };
        let chapters = vec![
            chapter(Some(13)),
            chapter(Some(14)),
            chapter(Some(15)),
            chapter(Some(17)),
            chapter(Some(18)),
            chapter(Some(16)),
        ];
        let order = numbered_page_order(&chapters);
        let numbers: Vec<Option<u32>> = order.into_iter().map(|index| chapters[index].page_number).collect();
        assert_eq!(numbers, vec![Some(13), Some(14), Some(15), Some(16), Some(17), Some(18)]);
        // A page with no number stays in its slot while numbered pages sort.
        let mixed = vec![chapter(Some(2)), chapter(None), chapter(Some(1))];
        let order = numbered_page_order(&mixed);
        assert_eq!(order, vec![2, 1, 0]);
        // Duplicate folios (likely a misread) leave the order untouched.
        let duplicate = vec![chapter(Some(16)), chapter(Some(16))];
        assert_eq!(numbered_page_order(&duplicate), vec![0, 1]);
    }

    #[test]
    fn reordering_pages_renumbers_and_keeps_translations_with_their_pages() {
        let dir = std::env::temp_dir().join(format!(
            "brt-reorder-page-{}-{}",
            std::process::id(),
            model::now_secs()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut chapters: Vec<Chapter> = (0..3)
            .map(|index| Chapter {
                id: String::new(),
                title: Some(format!("Page {}", index + 1)),
                thumbnail_data_url: None,
                page_number: None,
                page_number_checked: false,
                paragraphs: vec![Paragraph {
                    id: String::new(),
                    text: format!("Texte de la page {}", index + 1),
                    heading: false,
                    ..Default::default()
                }],
            })
            .collect();
        Book::assign_ids(&mut chapters);
        let old_ids: Vec<String> = chapters
            .iter()
            .flat_map(|c| c.paragraphs.iter().map(|p| p.id.clone()))
            .collect();
        let mut book = build_book("Capture", None, SourceFormat::Image, "fr", chapters, b"capture");
        book.id = "cap-reorder".into();
        save_book(&dir, &book).unwrap();
        let mut store = TranslationStore::new("cap-reorder", "en");
        for (index, id) in old_ids.iter().enumerate() {
            store.put(TranslationRecord {
                paragraph_id: id.clone(),
                text: format!("Page {} translated", index + 1),
                source_hash: model::hash_text(&format!("Texte de la page {}", index + 1)),
                target_lang: "en".into(),
                model: "test".into(),
                status: TranslationStatus::Ok,
                warnings: vec![],
                updated_at: 0,
            });
        }
        store.save(&dir).unwrap();

        let chapter_ids: Vec<String> = book.chapters.iter().map(|c| c.id.clone()).collect();
        reorder_book_pages(&dir, &mut book, &[chapter_ids[2].clone(), chapter_ids[0].clone(), chapter_ids[1].clone()]).unwrap();
        let titles: Vec<Option<String>> = book.chapters.iter().map(|c| c.title.clone()).collect();
        assert_eq!(titles, vec![Some("Page 1".into()), Some("Page 2".into()), Some("Page 3".into())]);
        let texts: Vec<&str> = book.chapters.iter().map(|c| c.paragraphs[0].text.as_str()).collect();
        assert_eq!(texts, vec!["Texte de la page 3", "Texte de la page 1", "Texte de la page 2"]);
        assert_eq!(book.chapters[0].paragraphs[0].id, "p-000001");
        let after = TranslationStore::load(&dir, "cap-reorder", "en").unwrap();
        assert_eq!(after.entries.get("p-000001").unwrap().text, "Page 3 translated");
        assert_eq!(after.entries.get("p-000002").unwrap().text, "Page 1 translated");
        assert_eq!(after.entries.get("p-000003").unwrap().text, "Page 2 translated");
        std::fs::remove_dir_all(&dir).ok();
    }

}
