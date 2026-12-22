# Running LLMs on phones — strategy and build notes

## Strategy (2026)

**One engine, both mobile platforms: llama.cpp linked in-process through Rust (`llama-cpp-2`).**

- GGUF weights are shared with desktop and with `llama-server`, so the model downloaded on a phone is the same file used for desktop development.
- The Rust core owns the model lifecycle, prompt formatting (the GGUF's own Jinja chat template is applied by llama.cpp), sampling and cleanup. The Vue layer only selects a model and starts translation.
- Acceleration: **Metal on iOS/macOS** (`--features embedded-llm,metal`); **Vulkan/OpenCL on Android** (`--features embedded-llm,vulkan`) or CPU-only by default. The Android build uses the NDK toolchain through `llama-cpp-sys-2`.
- Why not the alternatives as the primary path:
  - *MLX Swift*: Apple-only; good later optional performance tier on iOS behind the same `Translator` trait.
  - *MediaPipe LLM Inference / Gemini Nano / ML Kit*: platform- and model-specific, limited model choice; useful as optional platform adapters, not as the shared FR⇄EN strategy.
  - *llama-server / Ollama*: cannot run on phones; kept only for desktop development (`llama_http` backend).

Relevant files:

- `src-tauri/src/translate/mod.rs` — `Translator` trait, `TranslatorSettings`, backend selection, output cleanup.
- `src-tauri/src/translate/embedded.rs` — `EmbeddedLlamaTranslator` (feature `embedded-llm`): model cache, context creation, batched prefill, sampling loop, chat template.
- `src-tauri/src/translate/server.rs` — OpenAI-compatible `/v1/chat/completions` client (desktop).
- `src-tauri/src/translate/mock.rs` — deterministic placeholder for tests and browser preview.
- `src-tauri/src/models.rs` — catalog, download manager, installed records.
- `src-tauri/Cargo.toml` — features `embedded-llm`, `metal`, `vulkan`, `opencl`.

## What the embedded backend does

1. `LlamaBackend::init()` once per process (singleton).
2. `LlamaModel::load_from_file(path, gpu_layers)` once per model path + layer count; engines are cached in a process-wide map for reuse across jobs.
3. Per call: build system/user messages → apply the model's chat template → tokenize → prefill in 512-token batches → sample up to `max_tokens` (greedy when temperature is 0) stopping at EOG → detokenize → clean quoting/labels.
4. Prompts are bounded by the chunker (`max_unit_chars = 1200`). If the tokenized prompt plus reserve exceeds `context_tokens` (default 4096), the call fails with a clear message telling you to reduce the chunk size rather than silently truncating.
5. Inference is serialised with a mutex.

## Build prerequisites

- Rust + the mobile targets: `rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android` (Android) and `rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios` (iOS).
- **CMake** (required by `llama-cpp-sys-2`) and a C/C++ compiler.
- Android: Android SDK, NDK (`ANDROID_HOME`, `NDK_HOME`), JDK 17, and `cargo-ndk` (already installed here).
- iOS: Xcode + CocoaPods (per Tauri docs).

> Local troubleshooting: if `cmake` is not installed globally you can keep it inside the project without touching the system: `python3 -m pip install --target .tools/py cmake`, then add `.tools/py/cmake/data/bin` to `PATH`. On machines where the default macOS CLT SDK is newer than the toolchain, point the linker at a matching Xcode SDK with `SDKROOT=/Applications/Xcode.app/Contents/Developer/Platforms/MacOSX.platform/Developer/SDKs/<version>.sdk`. Both variables are only needed for the embedded (C/C++) build.

## Commands

```bash
# Android — default build (no embedded llama.cpp; embedded backend reports "not built")
pnpm tauri android init --ci
pnpm tauri android build --debug --apk

# Android — with in-process llama.cpp (CPU by default; add vulkan for GPU)
pnpm tauri android build --debug --apk --features embedded-llm,vulkan

# Desktop (macOS) with embedded llama.cpp on Metal
pnpm tauri dev --features embedded-llm,metal

# iOS (requires Xcode project init: pnpm tauri ios init)
pnpm tauri ios dev --features embedded-llm,metal
```

On-device installation during development:

```bash
adb devices                      # emulator-5554 when the AVD is booted
adb install -r src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk
adb logcat | grep -iE "book_reader|lector|RustStdout|AndroidRuntime"
```

(Use the exact APK path printed by the build; with `--split-per-abi` it is under `…/apk/aarch64/debug/`.)

## Model choice by device

Only models that load in the bundled llama.cpp 0.1.161 runtime are listed (architectures `hunyuan-dense`,
`gemma3`, `qwen35`; tokenizers `gpt2`, `llama`):

| Device | RAM | Suggested model |
|---|---|---|
| Most modern phones | 4–6 GB | Hy-MT3 1.8B Q4 (1.35 GB, Apache 2.0, recommended) or Hy-MT2 1.8B Q4 (1.13 GB) |
| Alternative 2B | 4–6 GB | Index-Translate 2B Q4 (1.3 GB, Apache 2.0, 150 languages) |
| Flagship phones | 8 GB+ | TranslateGemma 4B Q4 (2.5 GB) |
| Tablets / desktop | 10 GB+ | the same models with Q8 or larger checkpoints |

**Not compatible with this runtime (removed from the catalog):**

- **PLaMo 3 Translate (0.8B / 2B / 8B)**: the GGUF declares the `plamo3` tokenizer; llama.cpp 0.1.161 only
  knows `llama`, `gpt2`, `plamo2`, ... and fails with `error loading model vocabulary: unknown tokenizer:
  'plamo3'`. The Rust loader receives a null model, reported as "could not load GGUF model ...: null result
  from llama cpp". Upgrading `llama-cpp-2`/llama.cpp to a version with PLaMo 3 vocabulary support should make
  them load again.
- **Hy-MT2 1.8B 1.25-bit**: custom 1.25-bit tensor layout is rejected by stock llama.cpp
  (`tensor ... has offset ..., expected ...`).

Use `--features embedded-llm` without a GPU feature on Android if Vulkan proves unstable on a device; the CPU path is the compatibility baseline. `gpu_layers = 999` offloads everything on Metal; set `0` for CPU-only.

## Model download manager

- `get_model_catalog(extra_url)` returns bundled models + optional remote catalog JSON + installed custom models, with `installed`, `path`, `installed_at` flags.
- `download_model(model)` streams to `<data>/models/<file>.gguf.part` (128 KiB chunks), emits `models:progress` roughly every 250 ms, verifies the byte count against `Content-Length`, and renames to `.gguf` only on success. Cancellation removes the `.part` file.
- `cancel_model_download(id)`, `delete_model(id)`.
- TLS uses `reqwest` + `rustls` with the `ring` provider and Mozilla's root bundle (`webpki-roots`) applied through `use_preconfigured_tls`. This is intentional: reqwest's default platform verifier needs a JNI/Kotlin bootstrap component on Android (`rustls-platform-verifier`), which this app does not ship — with a self-contained config the same download code works on desktop, Android and iOS. Trade-off: user-installed corporate CAs are not trusted for model downloads.
- Verified in this environment: Android debug APK with `--features embedded-llm` compiles llama.cpp for `aarch64-linux-android` via the NDK + CMake, installs on the `arm64-v8a` emulator, downloads models from Hugging Face over HTTPS, and Hy-MT3 1.8B Q4_K_M translates a French book on-device.
- Models are kept out of the app bundle and are downloaded on demand; 1–2.5 GB downloads should default to Wi-Fi on phones (add a network check before downloading on mobile data).

## Text recognition (image → book)

All text recognition is native Rust in `src-tauri/src/ocr.rs`; the frontend only sends image data URLs to `ocr_page` / `ocr_cover` (or the GLM variants).

- **Recognition engine (`src-tauri/src/recognition/`):** one module shared by OCR and translation. `page.rs` wraps PP-OCRv5 mobile (DB detector `det.onnx` + Latin recogniser `rec.onnx` + `latin_dict.txt`) through `pure-onnx-ocr` (tract-onnx, no native runtime), merges same-baseline fragments, filters the body-text column, drops bottom page numbers, classifies centered/large-font titles with alignment and `imageproc` Otsu ink-density bold detection, and groups paragraphs. `cover.rs` extracts cover titles; `text.rs` handles NFC and language-aware dehyphenation (`hyphenation`, `unicode-segmentation`); `language.rs` wraps `lingua` for language recognition; `mod.rs` exposes the `RecognitionEngine` facade (`recognize_page`, `recognize_cover`, `detect_language`, `language_confidence`).
### Spread capture pipeline

```
camera photo of an open book
  → decode + EXIF orientation
  → crop bottom band of the left half and right half (in memory)
  → PP-OCRv5 reads each band, looking for a printed page number
  → both halves have a page number?
      yes → split_x = midpoint of the two number positions (clamped to 30–70% width)
            physically crop the original image into two JPEG images:
              left page  [0 .. split_x]
              right page [split_x .. width]
            order the two crops by printed page number
      no  → keep the original image as one page
  → queue one pending page rectangle per crop (page number badge shown immediately)
  → OCR each crop, then capture_page stores its printed page_number
  → backend auto-sorts pages by printed number, renumbers "Page 1..N",
    remaps translation memory and keeps page content in book order
```

- **OCR pipeline (`src-tauri/src/ocr/`):** decodes data URLs with EXIF orientation, calls the recognition engine, maps recognized blocks into the book model and provides thumbnails/GLM resizing. Before capture OCR, `split_capture_pages` checks the bottom band of both image halves for printed page numbers; when two are found the photo is split into two page images and ordered by those numbers. `capture_page` stores each page's printed number, backfills missing numbers from existing thumbnails, and auto-sorts pages. Drag-and-drop reorder remaps translation memory. Title blocks carry `title: true`, alignment and bold styling; the translation pipeline skips them and the reader renders them as displayed.
- **Translation validation:** `pipeline/validate.rs` uses `recognition::engine().detect_language(...)` instead of hard-coded stopword lists.
- **Dependencies:** `image` (decode/resize/EXIF/thumbnail), `pure-onnx-ocr` (PP-OCRv5), `lingua` (language recognition), `hyphenation`, `unicode-segmentation`, `unicode-normalization`, `imageproc` (Otsu ink coverage). No Tesseract, OpenCV, Python, ONNX Runtime, Tesseract.js, or TensorFlow.js at runtime.
- **Translation concurrency:** `start_translation` and `translate_paragraph` are async Tauri commands that run `run_pipeline` / `translate_one` on Tauri's blocking pool, so the reader remains responsive while paragraphs arrive through events.
- **Fallback:** `ocr_glm` (`ocr_glm.rs`) is the optional GLM-OCR 0.9B model running through llama.cpp mtmd, downloaded from Setup → Model; its output is post-processed by the same Rust functions. GLM-OCR is optional; PP-OCRv5 is the default engine.
- **Live capture flow:** `CaptureSheet.vue` queues photos, shows a soft blurred placeholder per pending page, stores pages through `capture_page`, allows two-step removal of captured pages (`capture_remove_page` remaps translations), and supports finishing with cover-only/partial captures.

## Security and reliability notes

- Only download models from sources you trust: GGUF files are loaded in-process by llama.cpp. The bundled catalog points at official Tencent / Preferred Networks / IndexTeam repos and the widely used `mradermacher` TranslateGemma quantisation.
- Downloaded models are not checksum-verified yet; add SHA-256 values to the catalog before public distribution.
- Long translations on phones need thermal/battery-aware scheduling: the pipeline checkpoints per chunk, so a job can be paused and resumed. Background execution while the app is suspended is OS-limited (especially iOS).
- The default build does not compile llama.cpp; the Models UI still works and tells the user to rebuild with the feature when they try to use an embedded model.
