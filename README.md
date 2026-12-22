# Duologue — Local Bilingual Book Translator

A local-first **multilingual** book translator built with **Vue 3 + TypeScript + Rust (Tauri 2)** for desktop and mobile (Android / iOS).

Import an **EPUB, PDF, text file or photos of a physical book**, the app splits it into chapters and paragraphs, translates every paragraph **on-device** with a small translation-specialised LLM (GGUF via llama.cpp), shows each original paragraph with its translation directly underneath as a preview, and exports the result as a **bilingual EPUB 3** (original paragraph followed by the translated paragraph) to read in Google Play Books or any other EPUB reader.

For a physical copy there is a progressive capture flow: photograph the cover first, then photograph pages one at a time; each page is read by the bundled on-device OCR engine and appended to the growing book, which can be translated and previewed while you are still capturing.

```
EPUB / PDF / TXT / image
        │  ingest (EPUB spine, PDF text layer, OCR via PP-OCRv5, Markdown)
        ▼
   Book { chapters → paragraphs with stable ids }
        │  chunker: paragraph units → sentence-boundary splits → checkpoint chunks
        ▼
   pipeline (resume, cancel, progress, validation) ──► translation memory (JSON per book/lang)
        │
        ├─► MockTranslator            (tests / UI preview)
        ├─► LlamaServerTranslator     (local llama-server over HTTP, desktop dev)
        └─► EmbeddedLlamaTranslator   (in-process llama.cpp via llama-cpp-2, phones)
        ▼
   Bilingual EPUB 3 export
```

## Screenshots

| Library | Reader | Translation status | Capture a book |
|---|---|---|---|
| ![Library](screenshots/01-library.png) | ![Reader](screenshots/02-reader.png) | ![Translation status](screenshots/03-translation-status.png) | ![Capture a book](screenshots/04-capture.png) |

## Quick start

```bash
pnpm install

# Desktop app (native Rust pipeline, downloads, real models)
pnpm tauri dev

# Browser preview only (mock translator, in-memory library, sample books)
pnpm dev
```

> The browser preview runs the same Vue app against `src/browserBackend.ts`, which mirrors the Tauri command/event API with an in-memory library, a mock translator and two sample books. EPUB/PDF parsing, OCR, model downloads and llama.cpp inference need the native app. A wasm build of the Rust core is not wired yet.

### Tests

```bash
pnpm verify                    # design check + TypeScript type check + Rust tests
pnpm check:design              # design.md tokens / four-tab shell / legacy-class guard
pnpm build                     # vue-tsc type check + Vite production build
pnpm test:rust                 # cargo test: chunking, prompts, validation, pipeline, EPUB round-trip, catalog
```

## What is implemented

| Area | Status |
|---|---|
| EPUB parsing (spine documents → chapters, headings, paragraphs) | done |
| PDF text-layer extraction (one chapter per page, de-hyphenation) | done; scanned PDFs return a clear "no text layer" error |
| Image → OCR (recognition engine: PP-OCRv5 via `pure-onnx-ocr`, `lingua` language recognition, `hyphenation` text cleanup; optional GLM-OCR 0.9B) | done on desktop and Android; recognition engine lives in `src-tauri/src/recognition/`, OCR glue in `src-tauri/src/ocr/`; GLM-OCR is downloaded from Setup → Model and remains optional |
| Physical-copy capture (cover first, then pages one at a time, read along) | done: `capture_start`, `capture_cover`, `capture_page`, `capture_finish` + Capture sheet; unfinished captures can be resumed from the Library |
| TXT / Markdown import | done |
| Paragraph-aware chunking for whole books | done (`docs/PIPELINE.md`): paragraphs are translated as sentence blocks of at most 4 sentences and reassembled per paragraph |
| Per-book translation languages | done: each book stores its own source/target pair (Import, Capture, or Setup → Languages when a book is open); changing it does not affect other books |
| Translation pipeline with cancellation, progress, ETA, resume, translation memory | done |
| Output validation (same-language, loops, omissions, wrong language) → `needs_review` | done |
| Bilingual EPUB 3 export | done |
| Model catalog + GGUF download with progress/cancel + "Use" switcher | done (bundled catalog, remote catalog URL, custom GGUF URL) |
| Embedded llama.cpp runtime (`llama-cpp-2`) | feature-gated (`embedded-llm`), see `docs/MOBILE.md` |
| Browser preview fallback | done (mock only) |
| Multilingual translation | done: paragraph translation works with any language pair supported by the selected model (books never translate into their own language) |

## Capturing a physical book

1. In the Library choose **Capture a physical book** (also offered in the empty state).
2. **Cover**: tap *Photograph the cover* (opens the camera on phones) or *Choose an image*. The photo becomes the book cover in the library, the Reader header preview and the exported EPUB. The title is shown with a skeleton loader while the cover is read on-device; the first text block fills **Title** and the next fills **Subtitle** (both fields stay editable).
3. **Pages**: the Pages section is a grid of page rectangles with an **Add page** rectangle (opens the camera), **Choose an image**, and a per-page × remove button (two-tap confirm). Photos of two facing pages are split automatically when both halves show a printed page number, and the two pages are added in page-number order. Printed page numbers read from the bottom of each photo (centre, left or right) are stored with the page. New pages are auto-sorted into book order by printed page number, and old captured pages are backfilled from their thumbnails. Drag a page (or its grip handle on touch) to reorder pages manually; page numbers and translation memory are remapped automatically. Each photo is read in the background in native Rust while you keep photographing, and its rectangle fills in with the page thumbnail. A page that cannot be read shows an error and a Remove action.
   - **PP-OCRv5 (built-in page OCR):** the default page reader is PaddleOCR PP-OCRv5 mobile (DB text-line detection + Latin/French SVTR recognition, ~4.6 MB + ~7.5 MB models) through the pure-Rust `pure-onnx-ocr` library (tract-onnx runtime, no C/C++ or ONNX Runtime shared library). Detection post-processing, polygon unclip, perspective cropping, CTC decoding and dictionary handling come from the crate; the app only groups lines into paragraphs, filters out non-page objects outside the body-text column (for example a laptop keyboard in the photo), and runs the French post-processing.
   - **Cover OCR:** PP-OCRv5 reads the cover lines; the largest-font lines become the title and the lines below them become the subtitle. Vertical publisher/spine logos are ignored.
   - **GLM-OCR (optional):** download the 1.4 GB GLM-OCR model in **Setup → Model → Page reading**. When installed, it appears in the capture sheet's dynamically populated **Page reading** selector; PP-OCRv5 remains the default. Engine labels/availability come from the backend `get_ocr_engines` command.
   - **Recognition engine (`src-tauri/src/recognition/`):** one shared module used by the OCR and translation pipelines. Page OCR uses `pure-onnx-ocr` (PP-OCRv5); language recognition uses `lingua`; text cleanup uses `unicode-normalization` + `unicode-segmentation` + `hyphenation`; bold-title recognition uses `imageproc` Otsu ink density. Pages ignore bottom page numbers, classify centered/large-font titles with their alignment/bold styling, and mark them as title elements (`title: true`) skipped by the translation pipeline.
4. Translation runs as a background job: `start_translation` and `translate_paragraph` are async Tauri commands that run `run_pipeline` / `translate_one` on the blocking pool, so the reader stays usable while paragraphs stream in via `translation:paragraph` events. Starting from the browser preview uses an awaited async loop.
5. Translation is append-safe: paragraph ids are assigned in reading order, so pages translated earlier keep their translations when new pages are added. The Translation status sheet then offers **Translate new paragraphs** for the additions, and **Save bilingual book** exports the EPUB (cover included) for Google Play Books or any other reader.

The capture lives in the library storage from the first photo, so closing the app never loses captured pages. The built-in OCR for pages and covers is PP-OCRv5 running in pure Rust; GLM-OCR is an optional engine.

## Reading and library

- **Reader:** the Reading screen is immersive and modelled on Google Play Books: its own top bar (back to Library, title and chapter, a **Pages** link for captured books that opens the page-rectangle sheet, view switch, translation status), a bottom bar with a chapter scrubber, "Page X of Y" and percent read, Contents and Aa buttons. Swipe left/right on touch (and tap left/right edges) to turn pages/chapters; there are no previous/next chapter buttons. Desktop keeps subtle edge chevrons. Tapping the middle toggles the bars; scroll down hides the bars. Aa opens reading settings with theme circles, a text-size slider, line spacing, typeface and justification.
- **Contents & status:** Contents lists chapters with translation state and an "Add pages" action for captured books. The Translate/status sheet lets you **Translate this page** (or chapter) or **Translate whole book**, and offers Pause, Stop, Try again, Restart translation, and Save bilingual book. Title elements are skipped by translation. "Restart translation" throws away saved translations for the book and starts again from the first paragraph with the current model and prompt, also while a job is running.
- **Library options:** every book row has a three-dot options button with "Remove from library" (two-step confirm). Removing deletes the book and its translation memory; a book that is actively translating must be stopped first.

## Models

Open **Setup → Model** to download and switch translation models. The bundled catalog lists translation-specialised GGUF models that load in the bundled llama.cpp runtime and support many languages:

| Model | Quant / size | Licence | Notes |
|---|---|---|---|
| **Hy-MT3 1.8B** (`tencent/Hy-MT3-1.8B-GGUF`) | Q4_K_M · 1.35 GB | Apache-2.0 | Recommended default; 102 languages |
| **Hy-MT2 1.8B** (`tencent/Hy-MT2-1.8B-GGUF`) | Q4_K_M · 1.13 GB | Apache-2.0 | Previous generation, 33 languages |
| **TranslateGemma 4B** (`mradermacher/translategemma-4b-it-GGUF`) | Q4_K_M · 2.5 GB | Gemma Terms of Use | Flagship phones with 8 GB+ RAM |
| **Index-Translate 2B** (`IndexTeam/Index-Translate-2B-GGUF`) | Q4_K_M · 1.3 GB | Apache-2.0 | Alternative, 150 languages |

Downloads go to `<app data>/models/<file>.gguf` (written as `.part` and renamed when complete). The **Models** panel also accepts:

- a **remote catalog URL** — a JSON file `{"models":[{"id","name","url",…}]}` merged into the bundled list, so newer models can be published without an app update;
- a **direct GGUF URL** for any model the embedded runtime supports.

Selecting **Use** sets the backend to `embedded_llama`, the model path and the model id. Check each model's licence before shipping.

For desktop development without the embedded runtime, start a local OpenAI-compatible server and choose the **Local llama-server (HTTP)** backend in Translation settings:

```bash
llama-server -m plamo-3-translate-2b-Q4_K_M.gguf --port 8080
```

## On-device LLM (phones)

The phone strategy is **llama.cpp in-process via the Rust crate `llama-cpp-2`** — the same GGUF weights and prompt/template path as the desktop server, compiled into the Tauri library:

- **iOS**: Metal (`--features embedded-llm,metal`); MLX Swift is a possible later performance upgrade behind the same `Translator` trait.
- **Android**: NDK build, CPU by default or Vulkan/OpenCL (`--features embedded-llm,vulkan`).
- Current builds without the feature still expose the whole model manager, catalog and download UI and report clearly that llama.cpp is not compiled in.

See `docs/MOBILE.md` for build commands, prerequisites, memory tiers and remaining mobile work (native OCR adapter, model download over mobile data, background limits).

## Tests and design guard

```bash
pnpm check:design
pnpm build
pnpm test:rust
```

`cargo test` covers the chunker, prompt builder, validation, pipeline (caching, resume, cancel, long-paragraph reassembly), EPUB round-trip, model catalog and storage. The UI contract lives in `design.md` and is checked by `pnpm check:design`.

## Where data lives

`<app data>/` (e.g. `~/Library/Application Support/com.bookreader.translator/` on macOS):

```
settings.json                      translator settings
books/<book_id>/book.json          normalized book (chapters, paragraphs, ids)
books/<book_id>/translations-<lang>.json   translation memory (per-paragraph records)
models/<file>.gguf                 downloaded models
models-installed.json              installed model metadata
exports/<book>-bilingual-<lang>.epub       exported bilingual books
```

The bilingual view is reconstructed from the translation store, so re-opening a book shows original + translation pairs immediately. The last viewed chapter per book is stored in `localStorage`.

## UI and the bilingual output

The main output of Duologue is a **bilingual EPUB 3** that you read in a normal books app such as
Google Play Books: every original paragraph is followed by its translated paragraph. The in-app
Reader is a preview of that book, not a full reading app.

The interface follows `design.md` (v2): a reading room with a shelf at the door.

- **Library** — the shelf: a two-column list on desktop, one column on phones. Each row has a cover
  (the EPUB cover when present, otherwise a typeset cover), title, author, language direction in
  words and a translation progress line. The book in progress is promoted to a taller
  "Continue reading" row. "Add a book" opens a sheet with "Start translating" and "Save without
  translating". Search appears once the shelf holds more than six books.
- **Reading** — the room, opened by choosing a book. A slim header holds the view control
  (Both, Original, Translation), the Aa reading-settings button, the contents button and the
  translation status button. The paper surface has a running head ("French, translated into
  English"), a chapter title and justified prose; each translation sits under its original,
  indented one em in the translation ink. Flagged paragraphs carry a dotted underline and a
  "Flagged for review. Tap to see why." line. On phones the top and bottom bars hide while
  reading. The last chapter and scroll position are restored per book.
- **Translation status sheet** — opened from the ring in the top bar (or the status button in the
  reader header). It shows the current chapter, paragraphs done, estimated time, reused and
  flagged counts, Pause / Resume, "Stop translating" with a confirm step, and **Save bilingual
  book**, which writes the EPUB and shows its path.
- **Setup sheet** — behind the Setup button, not a destination: Languages, Translator (Built in,
  Local server, Mock for testing), Model list with per-row download progress (Pause, Resume,
  Cancel) and radio selection, "Get more models" sub-sheet for a custom catalogue URL or a direct
  model file URL, Generation, and About. Changes save as fields change; a small "Saved" line
  appears for two seconds.
- **Reading settings sheet** — text size stepper, line spacing, typeface (Newsreader or Hanken
  Grotesk), theme (Paper, Linen, Slate, Ink) and the Justify text switch. Changes apply live.

`design.md` is the UI contract (light and dark tokens, reader themes, typography, shell, copy
rules, anti-patterns). `scripts/check-design.mjs` verifies the tokens, reader themes, the
two-destination shell, banned legacy classes and copy rules.

Fonts (Newsreader and Hanken Grotesk variable WOFF2) are bundled under `public/fonts/`. The shell
follows the system light or dark scheme; `?theme=light` or `?theme=dark` forces one for previews.
Deep links: `#library`, `#read/<bookId>`, `#setup/<section>`.

## License

MIT — see [LICENSE](LICENSE).
