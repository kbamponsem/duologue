import type {
  Book,
  BookSummary,
  CatalogModel,
  CatalogResponse,
  Chapter,
  Paragraph,
  PipelineSummary,
  Progress,
  RuntimeInfo,
  TranslationRecord,
  TranslationStore,
  TranslatorSettings,
} from "./types";

/**
 * In-browser fallback backend.
 *
 * The Tauri (native) app calls into the Rust pipeline. When the same Vue app
 * is opened with `pnpm dev` in a normal browser there is no Tauri IPC, so this
 * module mirrors the command/event API with an in-memory library, the mock
 * translator and a seeded sample book. It is a development preview only:
 * EPUB/PDF parsing, OCR and the embedded llama.cpp backend require the native
 * (or a future wasm) core.
 */

type Listener = (payload: unknown) => void;
const listeners = new Map<string, Set<Listener>>();

function emit(name: string, payload: unknown) {
  for (const listener of listeners.get(name) ?? []) listener(payload);
}

export function browserListen<T>(name: string, handler: (payload: T) => void): () => void {
  const set = listeners.get(name) ?? new Set<Listener>();
  set.add(handler as Listener);
  listeners.set(name, set);
  return () => set.delete(handler as Listener);
}

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
const nowSecs = () => Math.floor(Date.now() / 1000);

const textEncoder = new TextEncoder();

/**
 * Same 16-hex-char key as Rust's `hash_text`: the first 8 bytes of SHA-256,
 * computed with the browser's Web Crypto implementation (`crypto.subtle`).
 */
async function hashText(text: string): Promise<string> {
  if (!globalThis.crypto?.subtle) {
    throw new Error("Web Crypto (crypto.subtle) is unavailable; the browser preview needs a secure context (https or localhost).");
  }
  const digest = await crypto.subtle.digest("SHA-256", textEncoder.encode(text));
  return Array.from(new Uint8Array(digest, 0, 8))
    .map((byte) => byte.toString(16).padStart(2, "0"))
    .join("");
}

function assignIds(chapters: Chapter[]): Chapter[] {
  const out = chapters.filter((c) => c.paragraphs.length > 0);
  let p = 0;
  out.forEach((chapter, ci) => {
    chapter.id = `ch-${String(ci + 1).padStart(3, "0")}`;
    chapter.paragraphs = chapter.paragraphs
      .filter((para) => para.text.trim().length > 0)
      .map((para) => ({ ...para, id: `p-${String(++p).padStart(6, "0")}` }));
  });
  return out.filter((c) => c.paragraphs.length > 0);
}

function para(text: string, heading = false): Paragraph {
  return { id: "", text: text.trim(), heading };
}

interface Seed {
  key: string;
  title: string;
  author: string;
  source_lang: string;
  chapters: { title: string | null; paragraphs: Paragraph[] }[];
}

const SEEDS: Seed[] = [
  {
    key: "sample-fr",
    title: "Lettres de mon moulin (extrait)",
    author: "Alphonse Daudet",
    source_lang: "fr",
    chapters: [
      {
        title: "Installation",
        paragraphs: [
          para("Installation", true),
          para(
            "C'est de là que je vous écris, ma porte grande ouverte, au bon soleil. Un joli vent frais souffle du côté de la mer.",
          ),
          para(
            "Le moulin est plein de vie : les lapins viennent boire au bassin, et les oiseaux chantent dans les pins.",
          ),
        ],
      },
      {
        title: "Le secrétaire",
        paragraphs: [
          para("Le secrétaire", true),
          para(
            "Quand le vent se lève, le moulin tourne lentement et les ailes font un bruit doux qui ressemble à une chanson.",
          ),
          para(
            "Alors je ferme mon livre, je regarde la colline, et je me dis que le bonheur tient parfois dans une matinée tranquille.",
          ),
        ],
      },
    ],
  },
  {
    key: "sample-en",
    title: "The Amateur Emigrant (excerpt)",
    author: "Robert Louis Stevenson",
    source_lang: "en",
    chapters: [
      {
        title: "Across the Plains",
        paragraphs: [
          para("Across the Plains", true),
          para(
            "The train ran steadily through the flat country, and the passengers settled into the long patience of a journey.",
          ),
          para(
            "At every station a little crowd gathered on the platform, waving at people they would never see again.",
          ),
          para(
            "By evening the lamps were lit in the fields, and the carriage grew quiet, each traveller alone with the rhythm of the wheels.",
          ),
        ],
      },
    ],
  },
];

interface BrowserState {
  settings: TranslatorSettings;
  books: Map<string, Book>;
  stores: Map<string, TranslationStore>;
  jobs: Map<string, { cancel: boolean }>;
  seeded: boolean;
}

const state: BrowserState = {
  settings: {
    backend: "mock",
    source_lang: "fr",
    target_lang: "en",
    model_id: "mock-dev",
    server_url: "http://127.0.0.1:8080",
    server_model: "local",
    model_path: "",
    temperature: 0,
    max_tokens: 1024,
    context_tokens: 4096,
    gpu_layers: 999,
    request_timeout_secs: 300,
    enable_thinking: false,
  },
  books: new Map(),
  stores: new Map(),
  jobs: new Map(),
  seeded: false,
};

async function seedBooks(): Promise<void> {
  if (state.seeded) return;
  state.seeded = true;
  for (const [index, seed] of SEEDS.entries()) {
    const chapters = assignIds(
      seed.chapters.map((c) => ({
        id: "",
        title: c.title,
        paragraphs: c.paragraphs.map((p) => ({ ...p })),
      })),
    );
    const book: Book = {
      id: await hashText(`browser:${seed.key}:${chapters.flatMap((c) => c.paragraphs.map((p) => p.text)).join("|")}`),
      title: seed.title,
      author: seed.author,
      source_format: "text",
      source_lang: seed.source_lang,
      created_at: nowSecs() - index * 3600,
      chapters,
      cover_data_url: null,
      capture_complete: false,
    };
    state.books.set(book.id, book);
  }
}

export function browserRuntimeInfo(): RuntimeInfo {
  return {
    embedded_llm: false,
    ocr: true,
    data_dir: "browser memory (not persisted)",
    version: "browser-preview",
  };
}

export function browserGetSettings(): TranslatorSettings {
  return { ...state.settings };
}

export function browserSaveSettings(settings: TranslatorSettings): TranslatorSettings {
  if (settings.target_lang === settings.source_lang) {
    settings = {
      ...settings,
      target_lang: settings.source_lang === "fr" ? "en" : "fr",
    };
  }
  state.settings = { ...settings };
  return { ...state.settings };
}

export async function browserListLibrary(): Promise<BookSummary[]> {
  await seedBooks();
  const books = [...state.books.values()].sort((a, b) => b.created_at - a.created_at);
  const summaries: BookSummary[] = [];
  for (const book of books) {
    const target =
      state.settings.target_lang === book.source_lang
        ? book.source_lang === "fr"
          ? "en"
          : "fr"
        : state.settings.target_lang;
    const store = state.stores.get(`${book.id}:${target}`);
    const paragraphs = book.chapters.flatMap((c) => c.paragraphs);
    let translated = 0;
    if (store) {
      const hashes = await Promise.all(paragraphs.map((p) => hashText(p.text)));
      paragraphs.forEach((p, index) => {
        const record = store.entries[p.id];
        if (record?.status === "ok" && record.source_hash === hashes[index] && record.model === state.settings.model_id) {
          translated += 1;
        }
      });
    }
    summaries.push({
      id: book.id,
      title: book.title,
      author: book.author,
      source_format: book.source_format,
      source_lang: book.source_lang,
      created_at: book.created_at,
      chapter_count: book.chapters.length,
      paragraph_count: paragraphs.length,
      word_count: paragraphs.reduce((n, p) => n + p.text.split(/\s+/).filter(Boolean).length, 0),
      translated_count: translated,
      target_lang: target,
      cover_data_url: null,
      capture_complete: !!book.capture_complete,
    });
  }
  return summaries;
}

export async function browserDeleteBook(bookId: string): Promise<void> {
  if (!state.books.has(bookId)) throw new Error("This book is not in the library.");
  state.books.delete(bookId);
  state.stores.delete(bookId);
}

export async function browserGetBook(bookId: string): Promise<Book> {
  await seedBooks();
  const book = state.books.get(bookId);
  if (!book) throw new Error(`book ${bookId} not found`);
  return book;
}

function storeFor(bookId: string, targetLang: string): TranslationStore {
  const key = `${bookId}:${targetLang}`;
  let store = state.stores.get(key);
  if (!store) {
    store = { book_id: bookId, target_lang: targetLang, entries: {}, updated_at: nowSecs() };
    state.stores.set(key, store);
  }
  return store;
}

export function browserGetTranslations(bookId: string, targetLang: string): TranslationStore {
  return storeFor(bookId, targetLang);
}

function pseudoTranslate(text: string, targetLang: string): TranslationRecord["text"] {
  const sample = text.trim();
  if (targetLang === "en") {
    return `[en mock] This is the English translation of: ${sample}`;
  }
  if (targetLang === "fr") {
    return `[fr mock] Ceci est la traduction française de : ${sample}`;
  }
  return `[${targetLang} mock] ${sample}`;
}

function parseTextToChapters(text: string): Chapter[] {
  const chapters: Chapter[] = [];
  let title: string | null = null;
  let paragraphs: Paragraph[] = [];
  let buffer: string[] = [];

  const flush = () => {
    const joined = buffer.join(" ").replace(/\s+/g, " ").trim();
    buffer = [];
    if (joined) paragraphs.push(para(joined));
  };

  for (const raw of text.replace(/\r/g, "").split("\n")) {
    const line = raw.trim();
    if (line.startsWith("#")) {
      flush();
      if (paragraphs.length > 0 || title !== null) {
        chapters.push({ id: "", title, paragraphs });
        paragraphs = [];
      }
      const heading = line.replace(/^#+\s*/, "").trim();
      title = heading;
      if (heading) paragraphs.push(para(heading, true));
    } else if (!line) {
      flush();
    } else {
      buffer.push(line);
    }
  }
  flush();
  if (paragraphs.length > 0 || title !== null) chapters.push({ id: "", title, paragraphs });
  return chapters;
}

function decodeBase64(base64: string): Uint8Array {
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

export async function browserImportBook(
  fileName: string,
  dataBase64: string,
  sourceLang: string,
  ocrText: string | null = null,
  ocrBlocks: import("./api").OcrBlock[] | null = null,
): Promise<Book> {
  const lower = fileName.toLowerCase();
  const payload = dataBase64.includes("base64,") ? dataBase64.split("base64,")[1] : dataBase64;
  if ((ocrText !== null || (ocrBlocks?.length ?? 0) > 0) && /\.(png|jpe?g|webp|tiff?|bmp|heic)$/.test(lower)) {
    const paragraphs: Paragraph[] = ocrBlocks?.length
      ? ocrBlocks
          .filter((block) => block.text.trim().length > 0)
          .map((block) => ({
            id: "",
            text: block.text,
            heading: block.title,
            title: block.title,
            align: (block.align as Paragraph["align"]) ?? "left",
            bold: block.bold,
          }))
      : splitOcrParagraphs(ocrText ?? "").map((text) => ({ id: "", text, heading: false }));
    if (paragraphs.length === 0) throw new Error("No text was recognised in the image.");
    const stem = fileName.replace(/\.[^.]+$/, "").replace(/[-_]/g, " ");
    const book: Book = {
      id: await hashText(`image:${ocrText ?? JSON.stringify(ocrBlocks)}`),
      title: stem || "Untitled",
      subtitle: null,
      author: null,
      source_format: "image",
      source_lang: sourceLang,
      created_at: nowSecs(),
      chapters: assignIds([
        {
          id: "",
          title: "Page 1",
          paragraphs,
        },
      ]),
      cover_data_url: null,
      capture_complete: false,
    };
    state.books.set(book.id, book);
    return book;
  }
  if (lower.endsWith(".txt") || lower.endsWith(".md") || lower.endsWith(".markdown")) {
    const text = new TextDecoder().decode(decodeBase64(payload));
    const chapters = assignIds(parseTextToChapters(text));
    if (chapters.length === 0) throw new Error("The text file is empty.");
    const stem = fileName.replace(/\.[^.]+$/, "").replace(/[-_]/g, " ");
    const book: Book = {
      id: await hashText(`text:${text}`),
      title: stem || "Untitled",
      author: null,
      source_format: "text",
      source_lang: sourceLang,
      created_at: nowSecs(),
      chapters,
      cover_data_url: null,
      capture_complete: false,
    };
    state.books.set(book.id, book);
    return book;
  }
  if (lower.endsWith(".epub") || lower.endsWith(".pdf") || /\.(png|jpe?g|webp|tiff?|bmp|heic)$/.test(lower)) {
    throw new Error(
      "EPUB, PDF and image OCR need the native pipeline (Rust + Tauri). In browser preview only .txt/.md files and the sample books work.",
    );
  }
  throw new Error("Unsupported file type in browser preview. Use .txt/.md or the sample books.");
}

async function translateRecord(
  paragraph: Paragraph,
  targetLang: string,
  modelId: string,
): Promise<TranslationRecord> {
  await sleep(140);
  const text = pseudoTranslate(paragraph.text, targetLang);
  return {
    paragraph_id: paragraph.id,
    text,
    source_hash: await hashText(paragraph.text),
    target_lang: targetLang,
    model: modelId || "mock-dev",
    status: "ok",
    warnings: [],
    updated_at: nowSecs(),
  };
}

export async function browserStartTranslation(
  bookId: string,
  targetLang?: string,
  chapterIndex: number | null = null,
): Promise<void> {
  const book = await browserGetBook(bookId);
  const target = targetLang ?? state.settings.target_lang;
  if (chapterIndex !== null && (chapterIndex < 0 || chapterIndex >= book.chapters.length)) {
    throw new Error("that page is no longer in the book");
  }
  const job = { cancel: false };
  const previous = state.jobs.get(bookId);
  if (previous) previous.cancel = true;
  state.jobs.set(bookId, job);

  const scopedChapters = chapterIndex === null ? book.chapters : [book.chapters[chapterIndex]];
  const paragraphs = scopedChapters
    .flatMap((c) => c.paragraphs.map((p) => ({ chapter: c, paragraph: p })))
    .filter(({ paragraph }) => !paragraph.heading && !paragraph.title);
  const store = storeFor(bookId, target);
  void (async () => {
    const total = paragraphs.length;
    let completed = 0;
    let translated = 0;
    let cached = 0;
    const emitProgress = (status: string, current: string | null, chapterIndex: number) => {
      const progress: Progress = {
        book_id: bookId,
        target_lang: target,
        total_units: total,
        completed_units: completed,
        translated_paragraphs: translated,
        cached_paragraphs: cached,
        flagged_paragraphs: 0,
        chapter_index: chapterIndex,
        chapter_count: book.chapters.length,
        current_paragraph_id: current,
        status,
        message: null,
        elapsed_ms: completed * 140,
        eta_ms: completed > 0 && completed < total ? (total - completed) * 140 : null,
      };
      emit("translation:progress", progress);
    };
    try {
      emitProgress("translating", null, 0);
      for (let i = 0; i < paragraphs.length; i++) {
        if (job.cancel) break;
        const { chapter, paragraph } = paragraphs[i];
        const chapterIndex = book.chapters.findIndex((c) => c.id === chapter.id);
        const existing = store.entries[paragraph.id];
        if (
          existing &&
          existing.status === "ok" &&
          existing.model === state.settings.model_id &&
          existing.source_hash === (await hashText(paragraph.text))
        ) {
          cached += 1;
          completed += 1;
        } else {
          const record = await translateRecord(paragraph, target, state.settings.model_id);
          store.entries[paragraph.id] = record;
          translated += 1;
          completed += 1;
          emit("translation:paragraph", { book_id: bookId, record });
        }
        emitProgress("translating", paragraph.id, Math.max(chapterIndex, 0));
      }
      store.updated_at = nowSecs();
      const summary: PipelineSummary = {
        book_id: bookId,
        target_lang: target,
        total_units: total,
        completed_units: completed,
        translated_paragraphs: translated,
        cached_paragraphs: cached,
        flagged_paragraphs: 0,
        cancelled: job.cancel,
        elapsed_secs: (completed * 140) / 1000,
      };
      emitProgress(job.cancel ? "cancelled" : "done", null, book.chapters.length - 1);
      emit("translation:done", summary);
    } catch (error) {
      emit("translation:error", {
        book_id: bookId,
        message: error instanceof Error ? error.message : String(error),
      });
    } finally {
      if (state.jobs.get(bookId) === job) state.jobs.delete(bookId);
    }
  })();
}

export function browserCancelTranslation(bookId: string): void {
  const job = state.jobs.get(bookId);
  if (job) job.cancel = true;
}

export async function browserTranslateParagraph(
  bookId: string,
  paragraphId: string,
  targetLang?: string,
  force = false,
): Promise<TranslationRecord> {
  const book = await browserGetBook(bookId);
  const target = targetLang ?? state.settings.target_lang;
  const paragraph = book.chapters.flatMap((c) => c.paragraphs).find((p) => p.id === paragraphId);
  if (!paragraph) throw new Error(`paragraph ${paragraphId} not found`);
  const store = storeFor(bookId, target);
  const existing = store.entries[paragraphId];
  if (
    !force &&
    existing &&
    existing.status === "ok" &&
    existing.model === state.settings.model_id &&
    existing.source_hash === (await hashText(paragraph.text))
  ) {
    return existing;
  }
  const record = await translateRecord(paragraph, target, state.settings.model_id);
  store.entries[paragraphId] = record;
  store.updated_at = nowSecs();
  emit("translation:paragraph", { book_id: bookId, record });
  return record;
}

export async function browserConfirmTranslation(
  bookId: string,
  paragraphId: string,
  targetLang?: string,
): Promise<TranslationRecord> {
  const target = targetLang ?? state.settings.target_lang;
  const store = storeFor(bookId, target);
  const existing = store.entries[paragraphId];
  if (!existing) throw new Error("There is no translation to confirm for this paragraph.");
  existing.status = "ok";
  existing.warnings = [];
  existing.updated_at = nowSecs();
  store.updated_at = nowSecs();
  const record = { ...existing };
  emit("translation:paragraph", { book_id: bookId, record });
  return record;
}

export async function browserExportBilingualEpub(bookId: string, targetLang: string): Promise<string> {
  const book = await browserGetBook(bookId);
  const store = storeFor(bookId, targetLang);
  const escape = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  const sections = book.chapters
    .map((chapter) => {
      const body = chapter.paragraphs
        .map((p) => {
          const translation = store.entries[p.id];
          const tag = p.heading || p.title ? "h2" : "p";
          const original = `<${tag} class="original">${escape(p.text)}</${tag}>`;
          const translated =
            translation && translation.target_lang === targetLang
              ? `<${tag} class="translated">${escape(translation.text)}</${tag}>`
              : "";
          return original + translated;
        })
        .join("\n");
      return `<section><h1>${escape(chapter.title ?? "Chapter")}</h1>\n${body}</section>`;
    })
    .join("\n");
  const html = `<!doctype html><html lang="${book.source_lang}"><head><meta charset="utf-8"><title>${escape(book.title)} — bilingual</title><style>body{font-family:Georgia,serif;line-height:1.55;margin:5% 6%}.original{margin:.9em 0 .25em}.translated{color:#1f3a5f;margin:0 0 1.1em;padding-left:.8em;border-left:3px solid #c9d6e6}</style></head><body>${sections}</body></html>`;
  const fileName = `${book.title.replace(/[^a-z0-9]+/gi, "-").replace(/^-|-$/g, "") || "book"}-bilingual-${targetLang}.html`;
  const blob = new Blob([html], { type: "text/html" });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = fileName;
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
  return `Browser download: ${fileName} (native builds export EPUB 3)`;
}


// ---------- Model catalog (preview only) ----------

const PREVIEW_MODELS: CatalogModel[] = [
  {
    id: "hy-mt3-1.8b-q4",
    name: "Hy-MT3 1.8B (Q4_K_M)",
    family: "Hy-MT3",
    description: "Tencent's latest 1.8B translation model, covering 102 languages with strong instruction following. Apache 2.0 licence.",
    url: "https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF/resolve/main/Hy-MT3-1.8B-Q4_K_M.gguf",
    file_name: "Hy-MT3-1.8B-Q4_K_M.gguf",
    size_bytes: 1_348_000_000,
    quant: "Q4_K_M",
    languages: ["fr", "en"],
    license: "Apache 2.0",
    min_ram_gb: 4,
    tier: "phone",
    recommended: true,
  },
  {
    id: "translategemma-4b-q4",
    name: "TranslateGemma 4B (Q4_K_M)",
    family: "TranslateGemma",
    description: "Google's 4B translation model. Strong literary quality on flagship phones and tablets with 8 GB of memory or more.",
    url: "https://huggingface.co/mradermacher/translategemma-4b-it-GGUF/resolve/main/translategemma-4b-it.Q4_K_M.gguf",
    file_name: "translategemma-4b-it.Q4_K_M.gguf",
    size_bytes: 2_490_000_000,
    quant: "Q4_K_M",
    languages: ["fr", "en"],
    license: "Gemma Terms of Use",
    min_ram_gb: 8,
    tier: "flagship",
    recommended: false,
  },
];

export function browserGetModelCatalog(): CatalogResponse {
  return {
    models: PREVIEW_MODELS.map((model) => ({
      ...model,
      installed: false,
      path: null,
      installed_at: null,
      custom: false,
    })),
    warnings: [],
  };
}

export async function browserDownloadModel(): Promise<void> {
  throw new Error("Model downloads need the native app (Tauri). Browser preview only shows the catalog.");
}

export function browserCancelModelDownload(_id: string): void {
  // nothing to cancel in preview mode
}

export async function browserDeleteModel(): Promise<void> {
  throw new Error("Models can only be deleted in the native app.");
}

// ---------- Physical-copy capture (preview uses sample page text) ----------

const MOCK_CAPTURE_PAGES: string[][] = [
  [
    "La montagne se réveillait lentement sous un ciel encore pâle. Les premiers randonneurs suivaient le sentier qui montait vers le refuge.",
    "Le guide s'arrêta pour montrer un aigle qui tournait au-dessus de la vallée. Personne ne parla pendant un long moment.",
  ],
  [
    "Quand ils atteignirent le sommet, le soleil perça enfin les nuages et la neige brillait comme du verre.",
    "En bas, les villages semblaient dormir encore dans la brume du matin.",
  ],
  [
    "Ils restèrent là jusqu'au soir, partageant le pain et le fromage, heureux d'avoir trouvé un peu de calme loin de la ville.",
  ],
];

export async function browserSetBookLanguages(
  bookId: string,
  sourceLang: string,
  targetLang: string,
): Promise<Book> {
  if (!["fr", "en"].includes(sourceLang) || !["fr", "en"].includes(targetLang)) {
    throw new Error("Unsupported language. Choose French or English.");
  }
  if (sourceLang === targetLang) {
    throw new Error("Books are not translated into their own language.");
  }
  const book = await browserGetBook(bookId);
  book.source_lang = sourceLang;
  book.target_lang = targetLang;
  return { ...book, chapters: book.chapters.map((c) => ({ ...c, paragraphs: [...c.paragraphs] })) };
}

export async function browserCaptureStart(sourceLang: string, targetLang = "en"): Promise<Book> {
  await seedBooks();
  const book: Book = {
    id: await hashText(`capture:${Date.now()}:${Math.random()}`),
    title: "Captured book",
    author: null,
    source_format: "image",
    source_lang: sourceLang,
    target_lang: sourceLang === targetLang ? (sourceLang === "fr" ? "en" : "fr") : targetLang,
    created_at: nowSecs(),
    chapters: [],
    cover_data_url: null,
    capture_complete: false,
  };
  state.books.set(book.id, book);
  return { ...book };
}

export async function browserCaptureCover(bookId: string, base64: string, mime: string): Promise<Book> {
  const book = await browserGetBook(bookId);
  book.cover_data_url = `data:${mime.startsWith("image/") ? mime : "image/jpeg"};base64,${base64}`;
  return { ...book, chapters: book.chapters.map((c) => ({ ...c, paragraphs: [...c.paragraphs] })) };
}

export async function browserCaptureDetails(
  bookId: string,
  title: string,
  subtitle: string | null,
): Promise<Book> {
  const book = await browserGetBook(bookId);
  const nextTitle = title.trim();
  if (!nextTitle) throw new Error("Give the book a title first.");
  book.title = nextTitle;
  const nextSubtitle = subtitle?.trim();
  book.subtitle = nextSubtitle ? nextSubtitle : null;
  return { ...book, chapters: book.chapters.map((c) => ({ ...c, paragraphs: [...c.paragraphs] })) };
}

function splitOcrParagraphs(text: string): string[] {
  const blocks = text
    .replace(/\r/g, "")
    .split(/\n\s*\n/)
    .map((block) =>
      block
        .split("\n")
        .map((line) => line.trim())
        .filter(Boolean)
        .join(" "),
    )
    .filter(Boolean);
  return blocks;
}

export async function browserCapturePage(
  bookId: string,
  _base64: string,
  ocrText: string | null = null,
  ocrBlocks: import("./api").OcrBlock[] | null = null,
  pageNumber: number | null = null,
): Promise<Book> {
  const book = await browserGetBook(bookId);
  const index = book.chapters.length;
  const recognised = ocrText !== null ? splitOcrParagraphs(ocrText) : [];
  if (ocrText !== null && recognised.length === 0 && !(ocrBlocks && ocrBlocks.length > 0)) {
    throw new Error("No text was recognised in the image.");
  }
  const pageParagraphs: Paragraph[] =
    ocrBlocks && ocrBlocks.length > 0
      ? ocrBlocks
          .filter((block) => block.text.trim().length > 0)
          .map((block) => ({
            id: "",
            text: block.text,
            heading: block.title,
            title: block.title,
            align: (block.align as Paragraph["align"]) ?? "left",
            bold: block.bold,
          }))
      : (ocrText !== null ? recognised : MOCK_CAPTURE_PAGES[index % MOCK_CAPTURE_PAGES.length]).map(
          (text) => ({ id: "", text, heading: false }),
        );
  const chapters: Chapter[] = [
    ...book.chapters.map((chapter) => ({
      ...chapter,
      paragraphs: chapter.paragraphs.map((paragraph) => ({ ...paragraph })),
    })),
    {
      id: "",
      title: `Page ${index + 1}`,
      page_number: pageNumber ?? null,
      paragraphs: pageParagraphs,
    },
  ];
  book.chapters = assignIds(chapters);
  book.capture_complete = false;
  return { ...book, chapters: book.chapters.map((c) => ({ ...c, paragraphs: [...c.paragraphs] })) };
}

export async function browserCaptureRemovePage(bookId: string, chapterId: string): Promise<Book> {
  const book = await browserGetBook(bookId);
  const position = book.chapters.findIndex((chapter) => chapter.id === chapterId);
  if (position < 0) throw new Error("This page is no longer in the capture.");
  const removedIds = new Set(book.chapters[position].paragraphs.map((p) => p.id));
  const oldIds = book.chapters
    .filter((_, index) => index !== position)
    .flatMap((chapter) => chapter.paragraphs.map((p) => p.id));
  const chapters = book.chapters
    .filter((_, index) => index !== position)
    .map((chapter) => ({ ...chapter, paragraphs: chapter.paragraphs.map((p) => ({ ...p })) }));
  if (book.source_format === "image") {
    chapters.forEach((chapter, index) => {
      chapter.title = `Page ${index + 1}`;
    });
  }
  const assigned = assignIds(chapters);
  const newIds = assigned.flatMap((chapter) => chapter.paragraphs.map((p) => p.id));
  const idMap = new Map<string, string>();
  oldIds.forEach((oldId, index) => {
    if (newIds[index]) idMap.set(oldId, newIds[index]);
  });
  for (const [key, store] of state.stores) {
    if (!key.startsWith(`${bookId}:`)) continue;
    const entries: typeof store.entries = {};
    for (const [oldId, record] of Object.entries(store.entries)) {
      if (removedIds.has(oldId)) continue;
      const newId = idMap.get(oldId) ?? oldId;
      entries[newId] = { ...record, paragraph_id: newId };
    }
    store.entries = entries;
  }
  book.chapters = assigned;
  return { ...book, chapters: book.chapters.map((c) => ({ ...c, paragraphs: [...c.paragraphs] })) };
}

export async function browserCaptureReorderPages(bookId: string, chapterIds: string[]): Promise<Book> {
  const book = await browserGetBook(bookId);
  if (chapterIds.length !== book.chapters.length) {
    throw new Error("The page order does not match the captured pages.");
  }
  const byId = new Map(book.chapters.map((chapter) => [chapter.id, chapter]));
  const seen = new Set<string>();
  const ordered: Chapter[] = chapterIds.map((id) => {
    const chapter = byId.get(id);
    if (!chapter || seen.has(id)) throw new Error("A page in the new order is no longer in the capture.");
    seen.add(id);
    return { ...chapter, paragraphs: chapter.paragraphs.map((p) => ({ ...p })) };
  });
  if (book.source_format === "image") {
    ordered.forEach((chapter, index) => {
      chapter.title = `Page ${index + 1}`;
    });
  }
  const oldIdsByChapter = new Map<string, string[]>();
  for (const chapter of book.chapters) {
    oldIdsByChapter.set(chapter.id, chapter.paragraphs.map((p) => p.id));
  }
  const assigned = assignIds(ordered);
  const idMap = new Map<string, string>();
  assigned.forEach((chapter, index) => {
    const oldIds = oldIdsByChapter.get(chapterIds[index]) ?? [];
    chapter.paragraphs.forEach((paragraph, paragraphIndex) => {
      const oldId = oldIds[paragraphIndex];
      if (oldId) idMap.set(oldId, paragraph.id);
    });
  });
  for (const [key, store] of state.stores) {
    if (!key.startsWith(`${bookId}:`)) continue;
    const entries: typeof store.entries = {};
    for (const [oldId, record] of Object.entries(store.entries)) {
      const newId = idMap.get(oldId) ?? oldId;
      entries[newId] = { ...record, paragraph_id: newId };
    }
    store.entries = entries;
  }
  book.chapters = assigned;
  return { ...book, chapters: book.chapters.map((c) => ({ ...c, paragraphs: [...c.paragraphs] })) };
}

export async function browserCaptureFinish(bookId: string): Promise<Book> {
  const book = await browserGetBook(bookId);
  if (book.chapters.length === 0 && !book.cover_data_url) {
    throw new Error("Capture a cover or at least one page before finishing.");
  }
  book.capture_complete = true;
  return { ...book, chapters: book.chapters.map((c) => ({ ...c, paragraphs: [...c.paragraphs] })) };
}

// ---------- GLM-OCR (native only) ----------

export async function browserGetOcrEngines(): Promise<import("./types").OcrEngineInfo[]> {
  const glm = await browserGetOcrStatus();
  return [
    {
      id: "ppocr",
      name: "PP-OCRv5",
      description: "Built-in PaddleOCR PP-OCRv5 mobile detection + Latin/French recognition on this device.",
      available: true,
      installed: true,
      default: true,
      backend: "ppocr",
    },
    {
      id: glm.id,
      name: glm.name,
      description: glm.description,
      available: glm.available,
      installed: glm.installed,
      default: false,
      backend: "glm",
    },
  ];
}

export async function browserGetOcrStatus(): Promise<import("./types").OcrEngineStatus> {
  return {
    available: false,
    installed: false,
    id: "glm-ocr",
    name: "GLM-OCR",
    description: "Reads photographed book covers and pages on this device (layout and accents included).",
    license: "MIT",
    quant: "Q8_0",
    total_bytes: 1434837056,
    model_path: null,
    mmproj_path: null,
  };
}

export async function browserDownloadOcrModel(): Promise<void> {
  throw new Error("The GLM-OCR model can only be downloaded in the installed app.");
}

export async function browserDeleteOcrModel(): Promise<void> {
  throw new Error("The GLM-OCR model can only be deleted in the installed app.");
}

export async function browserOcrImageGlm(_dataBase64: string): Promise<string> {
  throw new Error("GLM-OCR needs the installed app.");
}

// ---------- Preview OCR fallbacks (browser has no native OCR) ----------

function mockPageText(): string {
  return MOCK_CAPTURE_PAGES[0].join("\n\n");
}

export async function browserOcrPage(_dataBase64: string, _sourceLang: string): Promise<import("./api").PageOcrResult> {
  const text = mockPageText();
  return {
    text,
    confidence: 95,
    psm: 0,
    blocks: splitOcrParagraphs(text).map((block) => ({ text: block, title: false, align: "left", bold: false })),
    page_number: null,
  };
}

export async function browserOcrCover(_dataBase64: string, _sourceLang: string): Promise<import("./api").CoverOcrResult> {
  const text = "La Montagne\nCarnet de voyage";
  return {
    title: "La Montagne",
    subtitle: "Carnet de voyage",
    text,
    lines: [
      { text: "La Montagne", confidence: 95, bbox: [0, 0, 0, 0] },
      { text: "Carnet de voyage", confidence: 95, bbox: [0, 0, 0, 0] },
    ],
    variant: "color",
    psm: 6,
    confidence: 95,
    roi: "mock",
  };
}

export async function browserOcrPageGlm(dataBase64: string, sourceLang: string) {
  return browserOcrPage(dataBase64, sourceLang);
}

export async function browserOcrCoverGlm(dataBase64: string, sourceLang: string) {
  return browserOcrCover(dataBase64, sourceLang);
}
