# Pipeline: volume, chunking and translation memory

This document explains how a whole book is translated without ever asking a small phone model to translate more than it can hold, and how progress survives interruptions.

## 1. Why not one-shot? Numbers

A 300-page novel is roughly 80,000–100,000 words. That is about **110k–140k tokens** of source text, plus a similar amount of output tokens.

- A phone-sized translator runs with **2k–4k tokens of context** (and sometimes less once the chat template and output budget are reserved). The whole book does not fit by a factor of ~50.
- Quality degrades on long inputs for 1–4B models: omissions, summarising, drifting language, loops. Translation quality is best per paragraph/segment with a little context.
- Output cost is linear: one-shotting would also make every retry redo the entire book, and a single failure/cancel would lose everything.

So the pipeline works at three granularities:

| Granularity | What it is | Why |
|---|---|---|
| **Paragraph** | A paragraph from the source document, with a stable id (`p-000123`) | The natural semantic unit; stored in the translation memory |
| **Unit** | One model call: a sentence block of at most 4 sentences (and under `max_unit_chars`), stored as a part (`part/parts`) of its paragraph | Keeps prompts short and focused even when a paragraph is long |
| **Chunk** | Up to 8 consecutive units / 6000 source chars inside one chapter | Checkpoint + persistence granularity; progress can be saved and resumed here |

## 2. Chunker (`src-tauri/src/pipeline/chunker.rs`)

Defaults (`ChunkConfig`):

```rust
max_unit_chars: 1200,      // one model call (character cap)
max_sentences_per_unit: 4, // at most 4 sentences per model call
max_chunk_chars: 6000,     // checkpoint chunk soft budget
max_units_per_chunk: 8,
context_chars: 400,        // tail of the previous paragraph passed as context
```

Algorithm:

1. Chapters are never mixed: each chapter is chunked on its own.
2. Each paragraph is split into **sentence blocks** by `split_paragraph_blocks`:
   - split into sentences (`split_sentences`, with abbreviation and initial handling: `Dr.`, `Mrs.`, `J. K.`),
   - greedily pack sentences into blocks of at most `max_sentences_per_unit` (default 4) and at most `max_unit_chars`,
   - headings stay a single unit; only a single sentence longer than the character budget falls back to word-boundary splitting,
   - blocks share the paragraph id and are reassembled (`join(" ")`) before storage/export.
3. Every unit carries `context`: the last `context_chars` characters of the **previous unit/paragraph in the same chapter** (source text). It is context only — the prompt says explicitly not to translate it.
4. Units are packed into chunks up to 8 units or 6000 chars.
5. A paragraph split across chunks is reassembled from its parts (`join(" ")`) before anything is stored: translation memory and export only ever see complete paragraphs.

Properties covered by unit tests: sentence boundaries never break abbreviations; long paragraphs lose no words and every part stays under budget; chunks never cross chapters; context is propagated; oversized paragraphs are split and reassembled exactly `parts` times.

## 3. Prompting (`pipeline/prompt.rs`)

The prompt is deliberately minimal so small translation models do not echo prompt scaffolding
into the output:

- **System message:** "You are a translation engine. Translate the text the user sends from
  {source} into {target}. Convey the same meaning, tone and names. Do not add, omit or explain
  anything. Reply with only the {target} translation: no title, no notes, no quotation marks."
  Optionally one line for a heading and glossary terms (`source = target`).
- **User message:** the text to translate and nothing else.

Book titles, chapter names and the previous paragraph (`context`) are **not** sent. Earlier
iterations put `[Chapter: …]`, `[Previous paragraph — context only, do not translate]` and
`[Text to translate]` labels in the user message; Hy-MT2/Hy-MT3 and similar models echoed those
labels and the context paragraph back into translations. The chunker still computes `context` so a
per-model prompt profile can opt back in, but the default prompt does not use it.

Defensive cleanup still runs on every model response (`translate::clean_translation` plus
`pipeline::sanitize_output`):

- keep only what follows the last `[Text to translate]` marker and drop lines starting with the
  old prompt labels;
- strip surrounding quotes and labels such as `French:`;
- strip a leading line that just repeats the chapter title, book title or the first source line
  (for example `La Montagne\n\nThe mountain…`);
- strip whitespace and reject empty output.

The prompt revision lives in `translate::PROMPT_REVISION` (currently `p3`) and is appended to the
translator's model id (`hy-mt3-1.8b-q4@p3`). Translation memory records store that id, so changing
the prompt or model automatically invalidates older cached translations instead of silently
reusing them. The Translation status sheet offers "Translate everything again" to force a fresh
run.

> Model-specific templates: the embedded and server backends apply each GGUF's own Jinja chat
> template to the system/user messages. Some models (for example TranslateGemma) prefer a fixed
> translation template; a per-model prompt profile can be added without touching the chunker.

## 4. Translation memory and resume (`store.rs`)

Each book + target language has a JSON translation memory:

```
<data>/books/<book_id>/translations-<lang>.json
{
  "book_id": "...", "target_lang": "en",
  "entries": {
    "p-000123": {
      "paragraph_id": "p-000123",
      "text": "…translated text…",
      "source_hash": "<hash of source paragraph>",
      "target_lang": "en",
      "model": "plamo-3-translate-2b-q4",
      "status": "ok" | "needs_review",
      "warnings": [],
      "updated_at": 0
    }
  }
}
```

- An entry is reused when its `source_hash` matches the current source paragraph, the target language matches, the `model` field equals the current translator id (including the prompt revision) and `status == "ok"`. Captured pages appended later therefore keep the translations of earlier pages, while a prompt or model change triggers a clean re-translation.
- The pipeline checks the memory per paragraph: up-to-date paragraphs are skipped (counted as *from memory*), changed/new ones are translated. Running translation again resumes; re-importing a book gives the same chapter/paragraph ids so translations are found again.
- A checkpoint (`translations-<lang>.json` write) happens after every chunk and when a run fails or is cancelled. A paragraph split into several parts is only stored once **all** parts are translated, so an interrupted paragraph never leaves a half translation in the memory.
- `force` ("Re-translate all") clears records for that target language before starting.

## 5. Orchestrator (`pipeline/mod.rs`)

`run_pipeline(book, store, translator, options, cancel, on_event, on_checkpoint)`:

- iterates chunks → units; checks the cancel flag between units;
- skips reusable paragraphs, otherwise calls `translator.translate(request)`;
- accumulates parts, finalises the paragraph, validates it, inserts into the memory and emits `PipelineEvent::Paragraph(record)` immediately (the reader updates as each paragraph finishes);
- emits `PipelineEvent::Progress { total_units, completed_units, translated_paragraphs, cached_paragraphs, flagged_paragraphs, chapter_index/chapter_count, current_paragraph_id, elapsed_ms, eta_ms }`;
- on translator error: saves a checkpoint and returns `PipelineError::Translator { paragraph_id, source }` → Tauri emits `translation:error`; resuming starts from the unfinished paragraph;
- the embedded backend stops generation early when the output grows past four times the source length or repeats the same four-word phrase five times, so a looping model cannot keep a phone busy for minutes;
- at the end: emits `done` / `cancelled` summary and persists once more.

Concurrency is deliberately 1: a single phone model has one context; parallel calls would just thrash memory. Throughput work should go into KV-cache prefix reuse and batch/background scheduling before parallel requests.

## 6. Validation (`pipeline/validate.rs`)

Every finished paragraph gets cheap, language-pair-aware guardrails (warnings are stored and shown; they do not discard output):

- empty output, output identical to the source;
- length ratio > 3× (commentary/repetition) or < 0.35× (omission);
- repeated 4-word shingle ≥ 5 times (generation loop);
- prompt echo: output containing `[Text to translate]`, `[Previous paragraph`, `[Chapter:` or "do not translate";
- wrong-language check: for target `fr`, flag output that is clearly English (stopword overlap + French diacritics); for target `en`, flag output that is clearly French.

Flagged paragraphs get `status: "needs_review"` — highlighted in the reader with their warnings, counted in progress and excluded from the exported EPUB (only `ok` translations are exported). A retry/escalation step can be layered on top later.

## 7. Bilingual EPUB export (`export.rs`) — the primary output

The saved bilingual EPUB is what readers actually use (in Google Play Books or any other EPUB
reader); the in-app Reader is a preview of the same paragraph pairs. It is produced from the
"Save bilingual book" button in the Translation status sheet.

`build_bilingual_epub(book, store, target_lang)` writes an EPUB 3:

```
mimetype (stored, first)
META-INF/container.xml
OEBPS/content.opf, nav.xhtml, style.css
OEBPS/chapter-001.xhtml …
```

Each chapter XHTML contains, per paragraph:

```html
<p class="original"  lang="fr" xml:lang="fr">…original paragraph…</p>
<p class="translated" lang="en" xml:lang="en">…translated paragraph…</p>
```

Headings stay headings (`h2`/`h3` pairs). The chapter title is not duplicated when the first paragraph already is that heading. The round-trip test exports a bilingual EPUB, re-ingests it and asserts that the interleaved paragraph sequence comes back intact.

## 8. Ingestion notes

- **EPUB**: `META-INF/container.xml` → OPF → spine order; block elements (`p`, `h1`–`h6`, `li`, `blockquote`) become paragraphs; nested block elements are not duplicated; DTD entities are allowed so EPUB 2 files parse.
- **PDF**: `pdf-extract`, one chapter per page, blank-line separated blocks joined with end-of-line de-hyphenation. Scanned PDFs (no text layer) return a clear error rather than an empty book.
- **Image**: page and cover OCR are native Rust PP-OCRv5 (`src-tauri/src/recognition/page.rs` using `pure-onnx-ocr` with embedded detection + Latin/French recognition models); post-processing is language-aware and generic (`recognition/text.rs` uses `unicode-normalization`, `unicode-segmentation` and `hyphenation`, and `recognition/language.rs` uses `lingua` for language recognition used by validation). The frontend sends the image data URL to `ocr_page` / `ocr_cover` and receives structured text/lines. One image = one page; recognised lines are filtered to the body-text column and grouped into paragraphs in reading order (see `docs/MOBILE.md`). Translation commands are async (`tauri::async_runtime::spawn_blocking`) so reading stays responsive while the pipeline runs in the background.
- **Physical-copy capture**: `capture_start` creates a book with a stable `cap-…` id; `capture_cover` stores the cover; `capture_details` saves the title and optional subtitle (filled from cover OCR and editable in the Capture sheet); `capture_page` appends one OCR'd photo as chapter "Page N"; `capture_finish` marks the capture complete. Finishing needs a cover **or** at least one page, and pages can be added later from Contents → Add pages. Because paragraph ids (`p-000001…`) are assigned in reading order, appending pages keeps every existing id valid, so the translation memory entries for earlier pages are reused automatically. After new pages are added, "Translate new paragraphs" runs the pipeline again and only the missing paragraphs are translated. Captured covers are embedded in the exported EPUB (`properties="cover-image"`, plus a cover page in the spine); the EPUB title is "Title: Subtitle" when a subtitle exists.
- **Text/Markdown**: `#` headings start chapters; blank lines split paragraphs; wrapped lines are joined.

## 9. Limits and follow-ups

- No document-level glossary extraction yet (the prompt supports a glossary, the UI passes an empty list).
- No KV-cache reuse between paragraphs yet; every paragraph re-prefills the system prompt. For long books this is the next throughput win in the embedded backend.
- Very short headings (e.g. "I") are translated as short units; context comes from the previous paragraph.
- Bilingual export skips `needs_review` paragraphs; any retry logic should run before export.
