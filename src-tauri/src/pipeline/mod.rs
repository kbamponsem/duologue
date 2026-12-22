pub mod chunker;
pub mod prompt;
pub mod validate;

use crate::model::{hash_text, now_secs, Book, Paragraph};
use crate::pipeline::chunker::{chunk_book, context_before, split_paragraph_blocks, tail_chars, ChunkConfig};
use crate::pipeline::validate::validate_translation;
use crate::store::{TranslationRecord, TranslationStatus, TranslationStore};
use crate::translate::{clean_translation, TranslateError, TranslateRequest, Translator};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use thiserror::Error;

#[derive(Debug, Clone)]
pub struct PipelineOptions {
    pub source_lang: String,
    pub target_lang: String,
    pub glossary: Vec<(String, String)>,
    pub chunk: ChunkConfig,
    /// Limit this run to one chapter (captured pages are chapters).
    pub chapter_index: Option<usize>,
}

impl PipelineOptions {
    #[allow(dead_code)]
    pub fn new(source_lang: &str, target_lang: &str) -> Self {
        Self {
            source_lang: source_lang.to_string(),
            target_lang: target_lang.to_string(),
            glossary: Vec::new(),
            chunk: ChunkConfig::default(),
            chapter_index: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Progress {
    pub book_id: String,
    pub target_lang: String,
    pub total_units: usize,
    pub completed_units: usize,
    pub translated_paragraphs: usize,
    pub cached_paragraphs: usize,
    pub flagged_paragraphs: usize,
    /// 0-based chapter index currently being worked on.
    pub chapter_index: usize,
    pub chapter_count: usize,
    pub current_paragraph_id: Option<String>,
    pub status: String,
    pub message: Option<String>,
    pub elapsed_ms: u64,
    pub eta_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineSummary {
    pub book_id: String,
    pub target_lang: String,
    pub total_units: usize,
    pub completed_units: usize,
    pub translated_paragraphs: usize,
    pub cached_paragraphs: usize,
    pub flagged_paragraphs: usize,
    pub cancelled: bool,
    pub elapsed_secs: f64,
}

pub enum PipelineEvent {
    Progress(Progress),
    Paragraph(TranslationRecord),
}

#[derive(Debug, Error)]
pub enum PipelineError {
    #[error("translation failed for {paragraph_id}: {source}")]
    Translator {
        paragraph_id: String,
        #[source]
        source: TranslateError,
    },
}

fn build_request(
    book: &Book,
    paragraph: &Paragraph,
    unit_text: &str,
    context: Option<String>,
    heading: bool,
    opts: &PipelineOptions,
) -> TranslateRequest {
    TranslateRequest {
        source_lang: opts.source_lang.clone(),
        target_lang: opts.target_lang.clone(),
        text: unit_text.to_string(),
        context,
        book_title: Some(book.title.clone()),
        chapter_title: book
            .chapter_of_paragraph(&paragraph.id)
            .and_then(|c| c.title.clone()),
        heading,
        glossary: opts.glossary.clone(),
    }
}

/// Removes artefacts some models add around the translation: prompt labels
/// (handled by `clean_translation`) and a leading chapter/book/title line
/// copied from the source (for example "La Montagne\n\nThe mountain...").
fn sanitize_output(book: &Book, paragraph: &Paragraph, raw: &str) -> String {
    let mut text = clean_translation(raw);
    let norm = |value: &str| value.trim().trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();

    for _ in 0..3 {
        let Some((first, rest)) = text.split_once('\n') else {
            break;
        };
        let first_norm = norm(first);
        if first_norm.is_empty() || rest.trim().is_empty() {
            break;
        }
        let chapter_title = book
            .chapter_of_paragraph(&paragraph.id)
            .and_then(|c| c.title.as_deref())
            .map(norm)
            .unwrap_or_default();
        let source_first_line = paragraph.text.lines().next().unwrap_or("").trim();
        let echoes_title = first_norm == norm(source_first_line)
            || first_norm == norm(&book.title)
            || (!chapter_title.is_empty() && first_norm == chapter_title);
        if echoes_title && !paragraph.is_title() {
            text = rest.trim().to_string();
        } else {
            break;
        }
    }
    text
}

fn finalize_record(
    book: &Book,
    paragraph: &Paragraph,
    text: &str,
    translator: &dyn Translator,
    opts: &PipelineOptions,
) -> TranslationRecord {
    let text = sanitize_output(book, paragraph, text);
    let text = text.as_str();
    let warnings = validate_translation(&paragraph.text, text, &opts.target_lang);
    let status = if warnings.is_empty() {
        TranslationStatus::Ok
    } else {
        TranslationStatus::NeedsReview
    };
    TranslationRecord {
        paragraph_id: paragraph.id.clone(),
        text: text.trim().to_string(),
        source_hash: hash_text(&paragraph.text),
        target_lang: opts.target_lang.clone(),
        model: translator.model_id(),
        status,
        warnings,
        updated_at: now_secs(),
    }
}

/// Translates one paragraph on demand (used by the reader's per-paragraph
/// button and by PDF/image page-level actions).
pub fn translate_one(
    book: &Book,
    paragraph: &Paragraph,
    translator: &dyn Translator,
    opts: &PipelineOptions,
) -> Result<TranslationRecord, TranslateError> {
    if paragraph.is_title() {
        return Err(TranslateError::Config("title elements are not translated".into()));
    }
    let blocks = if paragraph.heading {
        vec![paragraph.text.trim().to_string()]
    } else {
        split_paragraph_blocks(
            &paragraph.text,
            opts.chunk.max_unit_chars,
            opts.chunk.max_sentences_per_unit,
        )
    };
    let mut context = context_before(book, &paragraph.id, opts.chunk.context_chars);
    let mut outputs: Vec<String> = Vec::with_capacity(blocks.len());
    for block in &blocks {
        let request = build_request(book, paragraph, block, context, paragraph.heading, opts);
        let output = translator.translate(&request)?;
        let trimmed = output.trim().to_string();
        if !trimmed.is_empty() {
            outputs.push(trimmed);
        }
        context = tail_chars(block, opts.chunk.context_chars);
    }
    let text = outputs.join(" ");
    Ok(finalize_record(book, paragraph, &text, translator, opts))
}

fn make_progress(
    book: &Book,
    opts: &PipelineOptions,
    total_units: usize,
    completed_units: usize,
    translated_paragraphs: usize,
    cached_paragraphs: usize,
    flagged_paragraphs: usize,
    chapter_index: usize,
    current_paragraph_id: Option<String>,
    status: &str,
    elapsed_ms: u64,
) -> Progress {
    let eta_ms = if completed_units > 0 && completed_units < total_units && status == "translating" {
        Some(elapsed_ms.saturating_mul((total_units - completed_units) as u64) / completed_units as u64)
    } else {
        None
    };
    Progress {
        book_id: book.id.clone(),
        target_lang: opts.target_lang.clone(),
        total_units,
        completed_units,
        translated_paragraphs,
        cached_paragraphs,
        flagged_paragraphs,
        chapter_index,
        chapter_count: book.chapters.len(),
        current_paragraph_id,
        status: status.to_string(),
        message: None,
        elapsed_ms,
        eta_ms,
    }
}

/// Runs the full translation pipeline over a book.
///
/// * Translation memory is consulted per paragraph; up-to-date entries are
///   skipped, so calling this again resumes where a previous run stopped.
/// * Work is processed chunk by chunk; `on_checkpoint` is called after each
///   chunk so the caller can persist progress.
/// * `cancel` is polled between units; cancelling returns a summary with
///   `cancelled = true` and keeps every completed paragraph.
/// * Every finished paragraph is emitted immediately via `PipelineEvent::Paragraph`.
#[allow(clippy::too_many_arguments)]
pub fn run_pipeline(
    book: &Book,
    store: &mut TranslationStore,
    translator: &dyn Translator,
    opts: &PipelineOptions,
    cancel: &AtomicBool,
    on_event: &mut dyn FnMut(PipelineEvent),
    on_checkpoint: &mut dyn FnMut(&TranslationStore),
) -> Result<PipelineSummary, PipelineError> {
    let started = Instant::now();
    let mut chunks = chunk_book(book, &opts.chunk);
    if let Some(index) = opts.chapter_index {
        chunks.retain(|chunk| chunk.chapter_index == index);
    }
    let total_units: usize = chunks.iter().map(|c| c.units.len()).sum();

    let mut completed_units = 0usize;
    let mut translated_paragraphs = 0usize;
    let mut cached_paragraphs = 0usize;
    let mut flagged_paragraphs = 0usize;
    let mut cancelled = false;

    let mut cached_seen: HashSet<String> = HashSet::new();
    // paragraph_id -> one slot per part
    let mut pending: HashMap<String, Vec<Option<String>>> = HashMap::new();
    let mut last_chapter = 0usize;

    on_event(PipelineEvent::Progress(make_progress(
        book, opts, total_units, 0, 0, 0, 0, 0, None, "translating", 0,
    )));

    'outer: for chunk in &chunks {
        last_chapter = chunk.chapter_index;
        for unit in &chunk.units {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break 'outer;
            }
            let Some(paragraph) = book.find_paragraph(&unit.paragraph_id) else {
                completed_units += 1;
                continue;
            };

            // Fast path: an up-to-date translation from the same translator and
            // prompt revision already exists in memory.
            let model_id = translator.model_id();
            if store.reusable(paragraph, &opts.target_lang, &model_id).is_some() {
                completed_units += 1;
                if cached_seen.insert(unit.paragraph_id.clone()) {
                    cached_paragraphs += 1;
                }
            } else {
                let request = build_request(
                    book,
                    paragraph,
                    &unit.text,
                    unit.context.clone(),
                    unit.heading,
                    opts,
                );
                let result = translator.translate(&request);
                let output = match result {
                    Ok(text) => text.trim().to_string(),
                    Err(source) => {
                        on_checkpoint(store);
                        return Err(PipelineError::Translator {
                            paragraph_id: unit.paragraph_id.clone(),
                            source,
                        });
                    }
                };

                let slots = pending
                    .entry(unit.paragraph_id.clone())
                    .or_insert_with(|| vec![None; unit.parts.max(1)]);
                if slots.len() < unit.parts {
                    slots.resize(unit.parts, None);
                }
                let slot_count = slots.len();
                slots[unit.part.min(slot_count - 1)] = Some(output);
                completed_units += 1;

                let all_parts_done = slots.iter().all(|p| p.is_some());
                if all_parts_done {
                    if let Some(parts) = pending.remove(&unit.paragraph_id) {
                        let text = parts
                            .into_iter()
                            .flatten()
                            .map(|p| p.trim().to_string())
                            .filter(|p| !p.is_empty())
                            .collect::<Vec<_>>()
                            .join(" ");
                        let record = finalize_record(book, paragraph, &text, translator, opts);
                        if record.status == TranslationStatus::NeedsReview {
                            flagged_paragraphs += 1;
                        }
                        translated_paragraphs += 1;
                        store.put(record.clone());
                        on_event(PipelineEvent::Paragraph(record));
                    }
                }
            }

            on_event(PipelineEvent::Progress(make_progress(
                book,
                opts,
                total_units,
                completed_units,
                translated_paragraphs,
                cached_paragraphs,
                flagged_paragraphs,
                chunk.chapter_index,
                Some(unit.paragraph_id.clone()),
                "translating",
                started.elapsed().as_millis() as u64,
            )));
        }

        // Persist after each chunk.
        on_checkpoint(store);
    }

    // Persist anything assembled in the last (possibly cancelled) chunk.
    let _ = last_chapter;
    on_checkpoint(store);

    let elapsed_secs = started.elapsed().as_secs_f64();
    let status = if cancelled { "cancelled" } else { "done" };
    on_event(PipelineEvent::Progress(make_progress(
        book,
        opts,
        total_units,
        completed_units,
        translated_paragraphs,
        cached_paragraphs,
        flagged_paragraphs,
        last_chapter,
        None,
        status,
        started.elapsed().as_millis() as u64,
    )));

    Ok(PipelineSummary {
        book_id: book.id.clone(),
        target_lang: opts.target_lang.clone(),
        total_units,
        completed_units,
        translated_paragraphs,
        cached_paragraphs,
        flagged_paragraphs,
        cancelled,
        elapsed_secs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Chapter, SourceFormat};
    use crate::translate::{TranslateError, Translator};
    use std::sync::atomic::AtomicBool;

    struct FakeTranslator {
        fail_on: Option<String>,
    }

    impl Translator for FakeTranslator {
        fn model_id(&self) -> String {
            "fake-fr-en".to_string()
        }
        fn translate(&self, request: &TranslateRequest) -> Result<String, TranslateError> {
            if self.fail_on.as_deref() == Some(request.text.as_str()) {
                return Err(TranslateError::Http("boom".into()));
            }
            if request.target_lang == "fr" {
                Ok(format!(
                    "Ceci est la traduction française de : {}",
                    request.text
                ))
            } else {
                Ok(format!(
                    "This is the English translation of the passage. It conveys the same meaning clearly in English."
                ))
            }
        }
    }

    fn sample_book(paragraphs: Vec<&str>) -> Book {
        let mut chapters = vec![Chapter {
            id: String::new(),
            title: Some("Chapitre un".into()),
            thumbnail_data_url: None,
            page_number: None,
            page_number_checked: false,
            paragraphs: paragraphs
                .into_iter()
                .map(|t| Paragraph { id: String::new(), text: t.to_string(), heading: false,
                    ..Default::default()
})
                .collect(),
        }];
        Book::assign_ids(&mut chapters);
        Book {
            id: "book-test".into(),
            title: "Titre".into(),
            subtitle: None,
            author: None,
            source_format: SourceFormat::Text,
            source_lang: "en".into(),
            target_lang: None,
            created_at: 0,
            chapters,
            cover_data_url: None,
            capture_complete: false,
        }
    }

    #[test]
    fn pipeline_translates_emits_and_caches() {
        let book = sample_book(vec![
            "The first paragraph of the chapter is here.",
            "The second paragraph continues the story.",
            "The third paragraph closes the chapter.",
        ]);
        let opts = PipelineOptions::new("en", "fr");
        let translator = FakeTranslator { fail_on: None };
        let mut store = TranslationStore::new(&book.id, "fr");
        let cancel = AtomicBool::new(false);

        let mut paragraph_events = 0usize;
        let mut progress_events = 0usize;
        let mut checkpoints = 0usize;
        let mut got_third = false;

        let summary = run_pipeline(
            &book,
            &mut store,
            &translator,
            &opts,
            &cancel,
            &mut |event| match event {
                PipelineEvent::Paragraph(record) => {
                    paragraph_events += 1;
                    if record.paragraph_id == "p-000003" {
                        got_third = true;
                    }
                }
                PipelineEvent::Progress(_) => progress_events += 1,
            },
            &mut |_| checkpoints += 1,
        )
        .unwrap();

        assert_eq!(summary.translated_paragraphs, 3);
        assert_eq!(summary.cached_paragraphs, 0);
        assert_eq!(summary.flagged_paragraphs, 0);
        assert!(paragraph_events == 3 && progress_events >= 4 && checkpoints >= 1);
        assert!(got_third);
        assert_eq!(store.entries.len(), 3);
        // Pending per-paragraph buffers must be empty after a full run.
        assert!(store.reusable(&book.chapters[0].paragraphs[1], "fr", &translator.model_id()).is_some());

        // Second run: everything comes from translation memory.
        let summary2 = run_pipeline(
            &book,
            &mut store,
            &translator,
            &opts,
            &cancel,
            &mut |_| {},
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(summary2.translated_paragraphs, 0);
        assert_eq!(summary2.cached_paragraphs, 3);
        assert!(!summary2.cancelled);
    }

    #[test]
    fn pipeline_resumes_after_failure() {
        let book = sample_book(vec![
            "The first paragraph of the chapter is here.",
            "The second paragraph continues the story.",
            "The third paragraph closes the chapter.",
        ]);
        let opts = PipelineOptions::new("en", "fr");
        let mut store = TranslationStore::new(&book.id, "fr");
        let cancel = AtomicBool::new(false);

        let failing = FakeTranslator {
            fail_on: Some("The third paragraph closes the chapter.".into()),
        };
        let err = run_pipeline(
            &book,
            &mut store,
            &failing,
            &opts,
            &cancel,
            &mut |_| {},
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(err, PipelineError::Translator { .. }));
        assert_eq!(store.entries.len(), 2);

        // Resume with a working translator: only the missing paragraph is translated.
        let working = FakeTranslator { fail_on: None };
        let summary = run_pipeline(
            &book,
            &mut store,
            &working,
            &opts,
            &cancel,
            &mut |_| {},
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(summary.translated_paragraphs, 1);
        assert_eq!(summary.cached_paragraphs, 2);
        assert_eq!(store.entries.len(), 3);
    }

    #[test]
    fn pipeline_cancels_between_units() {
        let book = sample_book(vec![
            "The first paragraph of the chapter is here.",
            "The second paragraph continues the story.",
            "The third paragraph closes the chapter.",
        ]);
        let opts = PipelineOptions::new("en", "fr");
        let translator = FakeTranslator { fail_on: None };
        let mut store = TranslationStore::new(&book.id, "fr");
        let cancel = AtomicBool::new(false);

        let summary = run_pipeline(
            &book,
            &mut store,
            &translator,
            &opts,
            &cancel,
            &mut |event| {
                if let PipelineEvent::Paragraph(record) = event {
                    if record.paragraph_id == "p-000001" {
                        cancel.store(true, Ordering::Relaxed);
                    }
                }
            },
            &mut |_| {},
        )
        .unwrap();
        assert!(summary.cancelled);
        assert_eq!(store.entries.len(), 1);
    }

    #[test]
    fn long_paragraph_is_split_and_reassembled() {
        let sentence = "This is a sentence that is repeated to make a very long paragraph for testing. ";
        let long: String = sentence.repeat(12);
        let book = sample_book(vec![&long]);
        let opts = PipelineOptions {
            source_lang: "en".into(),
            target_lang: "fr".into(),
            glossary: vec![],
            chunk: ChunkConfig {
                max_unit_chars: 200,
                max_sentences_per_unit: 4,
                max_chunk_chars: 1000,
                max_units_per_chunk: 3,
                context_chars: 100,
            },
            chapter_index: None,
        };
        let translator = FakeTranslator { fail_on: None };
        let mut store = TranslationStore::new(&book.id, "fr");
        let cancel = AtomicBool::new(false);
        let summary = run_pipeline(
            &book,
            &mut store,
            &translator,
            &opts,
            &cancel,
            &mut |_| {},
            &mut |_| {},
        )
        .unwrap();
        // One paragraph, several units.
        assert_eq!(summary.translated_paragraphs, 1);
        assert!(summary.completed_units > 1);
        let record = store.entries.get("p-000001").unwrap();
        let occurrences = record.text.matches("traduction française").count();
        assert_eq!(occurrences, summary.completed_units);
    }

    #[test]
    fn sanitize_strips_echoed_chapter_title_and_prompt_labels() {
        let book = sample_book(vec!["La montagne se réveillait lentement sous un ciel pâle."]);
        let paragraph = &book.chapters[0].paragraphs[0];
        let cleaned = sanitize_output(
            &book,
            paragraph,
            "Chapitre un\n\nThe mountain was slowly waking under a pale sky.",
        );
        assert_eq!(cleaned, "The mountain was slowly waking under a pale sky.");
        let cleaned = sanitize_output(
            &book,
            paragraph,
            "[Chapter: Chapitre un]\n[Text to translate]\nThe mountain was slowly waking.",
        );
        assert_eq!(cleaned, "The mountain was slowly waking.");
    }

    #[test]
    fn records_from_another_prompt_or_model_are_not_reused() {
        let book = sample_book(vec!["The first paragraph of the chapter is here."]);
        let opts = PipelineOptions::new("en", "fr");
        let translator = FakeTranslator { fail_on: None };
        let mut store = TranslationStore::new(&book.id, "fr");
        let cancel = AtomicBool::new(false);
        run_pipeline(&book, &mut store, &translator, &opts, &cancel, &mut |_| {}, &mut |_| {}).unwrap();
        // Simulate a record produced by an older prompt revision.
        let paragraph = &book.chapters[0].paragraphs[0];
        let record = store.entries.get_mut(&paragraph.id).unwrap();
        record.model = "fake-fr-en@p2".into();
        assert!(store.reusable(paragraph, "fr", &translator.model_id()).is_none());
        let summary = run_pipeline(&book, &mut store, &translator, &opts, &cancel, &mut |_| {}, &mut |_| {}).unwrap();
        assert_eq!(summary.translated_paragraphs, 1);
        assert_eq!(summary.cached_paragraphs, 0);
    }

    #[test]
    fn pipeline_can_be_scoped_to_one_chapter() {
        let mut chapters = vec![
            Chapter {
                id: String::new(),
                title: Some("One".into()),
                thumbnail_data_url: None,
                page_number: None,
                page_number_checked: false,
                paragraphs: vec![Paragraph { id: String::new(), text: "First page text.".into(), ..Default::default() }],
            },
            Chapter {
                id: String::new(),
                title: Some("Two".into()),
                thumbnail_data_url: None,
                page_number: None,
                page_number_checked: false,
                paragraphs: vec![Paragraph { id: String::new(), text: "Second page text.".into(), ..Default::default() }],
            },
        ];
        Book::assign_ids(&mut chapters);
        let book = Book {
            id: "book-scope".into(),
            title: "Titre".into(),
            subtitle: None,
            author: None,
            source_format: SourceFormat::Image,
            source_lang: "en".into(),
            target_lang: None,
            created_at: 0,
            chapters,
            cover_data_url: None,
            capture_complete: false,
        };
        let mut opts = PipelineOptions::new("en", "fr");
        opts.chapter_index = Some(1);
        let translator = FakeTranslator { fail_on: None };
        let mut store = TranslationStore::new(&book.id, "fr");
        let cancel = AtomicBool::new(false);
        let summary = run_pipeline(&book, &mut store, &translator, &opts, &cancel, &mut |_| {}, &mut |_| {}).unwrap();
        assert_eq!(summary.total_units, 1);
        assert_eq!(summary.translated_paragraphs, 1);
        assert!(store.entries.contains_key("p-000002"));
        assert!(!store.entries.contains_key("p-000001"));
    }

    #[test]
    fn translate_one_works_for_french_to_english() {
        let book = sample_book(vec![
            "La première phrase du chapitre est ici.",
            "La deuxième phrase continue l'histoire.",
        ]);
        let opts = PipelineOptions::new("fr", "en");
        let translator = FakeTranslator { fail_on: None };
        let record =
            translate_one(&book, &book.chapters[0].paragraphs[1], &translator, &opts).unwrap();
        assert!(record.text.starts_with("This is the English translation"));
        assert_eq!(record.target_lang, "en");
        assert_eq!(record.status, TranslationStatus::Ok);
    }
}
