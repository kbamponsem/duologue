export type SourceFormat = "epub" | "pdf" | "image" | "text";

export type ParagraphAlign = "left" | "center" | "right" | "justify";

export interface Paragraph {
  id: string;
  text: string;
  heading: boolean;
  /** Title element: styled as a heading and skipped by translation. */
  title?: boolean;
  /** Display alignment captured from OCR/layout. */
  align?: ParagraphAlign;
  bold?: boolean;
}

export interface Chapter {
  id: string;
  title: string | null;
  /** Small data-URL thumbnail of a captured page photo. */
  thumbnail_data_url?: string | null;
  /** Printed page number read from the bottom of a captured page photo. */
  page_number?: number | null;
  /** Internal: page-number detection has been attempted. */
  page_number_checked?: boolean;
  paragraphs: Paragraph[];
}

export interface Book {
  id: string;
  title: string;
  subtitle?: string | null;
  author: string | null;
  source_format: SourceFormat;
  source_lang: string;
  /** Translation target chosen for this book (per file). */
  target_lang?: string | null;
  created_at: number;
  chapters: Chapter[];
  /** Data URL of the EPUB cover image, when the source provides one. */
  cover_data_url?: string | null;
  /** False while a physical-copy capture can still receive pages. */
  capture_complete?: boolean;
}

export type TranslationStatus = "ok" | "needs_review";

export interface TranslationRecord {
  paragraph_id: string;
  text: string;
  source_hash: string;
  target_lang: string;
  model: string;
  status: TranslationStatus;
  warnings: string[];
  updated_at: number;
}

export interface TranslationStore {
  book_id: string;
  target_lang: string;
  entries: Record<string, TranslationRecord>;
  updated_at: number;
}

export type BackendKind = "mock" | "llama_server" | "embedded_llama";

export interface TranslatorSettings {
  backend: BackendKind;
  source_lang: string;
  target_lang: string;
  model_id: string;
  server_url: string;
  server_model: string;
  model_path: string;
  temperature: number;
  max_tokens: number;
  context_tokens: number;
  gpu_layers: number;
  request_timeout_secs: number;
  enable_thinking: boolean;
}

export interface BookSummary {
  id: string;
  title: string;
  subtitle?: string | null;
  author: string | null;
  source_format: SourceFormat;
  source_lang: string;
  created_at: number;
  chapter_count: number;
  paragraph_count: number;
  word_count: number;
  translated_count: number;
  target_lang: string;
  cover_data_url?: string | null;
  capture_complete: boolean;
}

export interface OcrEngineInfo {
  id: string;
  name: string;
  description: string;
  available: boolean;
  installed: boolean;
  default: boolean;
  /** "ppocr" built-in pipeline or "glm" llama.cpp multimodal OCR. */
  backend: string;
}

export interface OcrEngineStatus {
  /** True when this build can run GLM-OCR (embedded llama.cpp). */
  available: boolean;
  /** True when both GLM-OCR files are downloaded. */
  installed: boolean;
  id: string;
  name: string;
  description: string;
  license: string;
  quant: string;
  total_bytes: number;
  model_path: string | null;
  mmproj_path: string | null;
}

export interface RuntimeInfo {
  embedded_llm: boolean;
  ocr: boolean;
  data_dir: string;
  version: string;
}

export interface Progress {
  book_id: string;
  target_lang: string;
  total_units: number;
  completed_units: number;
  translated_paragraphs: number;
  cached_paragraphs: number;
  flagged_paragraphs: number;
  chapter_index: number;
  chapter_count: number;
  current_paragraph_id: string | null;
  status: string;
  message: string | null;
  elapsed_ms: number;
  eta_ms: number | null;
}

export interface PipelineSummary {
  book_id: string;
  target_lang: string;
  total_units: number;
  completed_units: number;
  translated_paragraphs: number;
  cached_paragraphs: number;
  flagged_paragraphs: number;
  cancelled: boolean;
  elapsed_secs: number;
}

export interface ParagraphEvent {
  book_id: string;
  record: TranslationRecord;
}

export interface ErrorEvent {
  book_id: string;
  message: string;
}

export interface ChapterEntry {
  index: number;
  title: string;
  state: "full" | "half" | "empty";
}

export interface JobInfo {
  bookId: string;
  bookTitle: string;
  targetLang: string;
  status: "running" | "paused" | "complete" | "failed";
  progress: Progress | null;
  error: string | null;
  chapterIndex?: number | null;
}

export const LANGUAGES: Record<string, string> = {
  fr: "French",
  en: "English",
};

/** "Title: Subtitle" when a subtitle exists, otherwise just the title. */
export function fullTitle(book: { title: string; subtitle?: string | null }): string {
  const subtitle = book.subtitle?.trim();
  return subtitle ? `${book.title.trim()}: ${subtitle}` : book.title;
}

export function langName(code: string): string {
  return LANGUAGES[code] ?? code;
}

export function otherLang(code: string): string {
  return code === "fr" ? "en" : "fr";
}

/** Language direction written as words, as the copy rules require ("French to English"). */
export function langToWords(source: string, target: string): string {
  return `${langName(source)} to ${langName(target)}`;
}

export interface CatalogModel {
  id: string;
  name: string;
  family: string;
  description: string;
  url: string;
  file_name: string;
  size_bytes: number;
  quant: string;
  languages: string[];
  license: string;
  min_ram_gb: number;
  tier: string;
  recommended: boolean;
}

export interface ModelEntry extends CatalogModel {
  installed: boolean;
  path: string | null;
  installed_at: number | null;
  custom: boolean;
}

export interface CatalogResponse {
  models: ModelEntry[];
  warnings: string[];
}

export interface ModelProgress {
  id: string;
  downloaded_bytes: number;
  total_bytes: number | null;
  status: "downloading" | "done" | "cancelled" | "error";
  message: string | null;
  path: string | null;
}

export function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return "unknown size";
  const gb = bytes / 1e9;
  if (gb >= 1) return `${gb.toFixed(1)} GB`;
  return `${Math.max(1, Math.round(bytes / 1e6))} MB`;
}

/** One-line reading-speed estimate for the setup model list. */
export function speedEstimate(sizeBytes: number): string {
  const gb = sizeBytes / 1e9;
  if (gb <= 0) return "Speed depends on the model and the device.";
  if (gb < 0.7) return "Quick, roughly 25 to 35 words a second on a recent phone.";
  if (gb < 1.0) return "Brisk, roughly 20 to 30 words a second on a recent phone.";
  if (gb < 1.5) return "Steady, roughly 12 to 20 words a second on a recent phone.";
  if (gb < 2.2) return "Moderate, roughly 8 to 15 words a second on a recent phone.";
  if (gb < 4) return "Slower, roughly 6 to 12 words a second, best with 8 GB of memory.";
  return "Slow, roughly 3 to 6 words a second, best on a tablet or computer.";
}
