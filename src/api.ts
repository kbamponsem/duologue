import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import * as browser from "./browserBackend";
import type {
  Book,
  BookSummary,
  CatalogModel,
  CatalogResponse,
  ErrorEvent,
  ModelProgress,
  OcrEngineInfo,
  OcrEngineStatus,
  ParagraphEvent,
  PipelineSummary,
  Progress,
  RuntimeInfo,
  TranslationRecord,
  TranslationStore,
  TranslatorSettings,
} from "./types";

export const browserPreview = !isTauri();

export async function getRuntimeInfo(): Promise<RuntimeInfo> {
  if (browserPreview) return browser.browserRuntimeInfo();
  return invoke<RuntimeInfo>("get_runtime_info");
}

export async function importBook(
  fileName: string,
  dataBase64: string,
  sourceLang: string,
  source?: { ocrText?: string | null; ocrBlocks?: OcrBlock[] | null; mime?: string },
): Promise<Book> {
  if (browserPreview) {
    return browser.browserImportBook(
      fileName,
      dataBase64,
      sourceLang,
      source?.ocrText ?? null,
      source?.ocrBlocks ?? null,
    );
  }
  return invoke<Book>("import_book", {
    fileName,
    dataBase64,
    sourceLang,
    ocrText: source?.ocrText ?? null,
    ocrBlocks: source?.ocrBlocks ?? null,
  });
}

export async function listLibrary(): Promise<BookSummary[]> {
  if (browserPreview) return browser.browserListLibrary();
  return invoke<BookSummary[]>("list_library");
}

export async function deleteBook(bookId: string): Promise<void> {
  if (browserPreview) return browser.browserDeleteBook(bookId);
  return invoke<void>("delete_book", { bookId });
}

export async function getBook(bookId: string): Promise<Book> {
  if (browserPreview) return browser.browserGetBook(bookId);
  return invoke<Book>("get_book", { bookId });
}

export async function getTranslations(
  bookId: string,
  targetLang: string,
): Promise<TranslationStore> {
  if (browserPreview) return browser.browserGetTranslations(bookId, targetLang);
  return invoke<TranslationStore>("get_translations", { bookId, targetLang });
}

export async function getSettings(): Promise<TranslatorSettings> {
  if (browserPreview) return browser.browserGetSettings();
  return invoke<TranslatorSettings>("get_settings");
}

export async function saveSettings(settings: TranslatorSettings): Promise<TranslatorSettings> {
  if (browserPreview) return browser.browserSaveSettings(settings);
  return invoke<TranslatorSettings>("save_settings", { settings });
}

export async function startTranslation(
  bookId: string,
  targetLang: string,
  force = false,
  chapterIndex: number | null = null,
): Promise<void> {
  if (browserPreview) return browser.browserStartTranslation(bookId, targetLang, chapterIndex);
  return invoke<void>("start_translation", { bookId, targetLang, force, chapterIndex });
}

export async function cancelTranslation(bookId: string): Promise<void> {
  if (browserPreview) return browser.browserCancelTranslation(bookId);
  return invoke<void>("cancel_translation", { bookId });
}

export async function translateParagraph(
  bookId: string,
  paragraphId: string,
  targetLang: string,
  force = false,
): Promise<TranslationRecord> {
  if (browserPreview) {
    return browser.browserTranslateParagraph(bookId, paragraphId, targetLang, force);
  }
  return invoke<TranslationRecord>("translate_paragraph", {
    bookId,
    paragraphId,
    targetLang,
    force,
  });
}

export async function confirmTranslation(
  bookId: string,
  paragraphId: string,
  targetLang: string,
): Promise<TranslationRecord> {
  if (browserPreview) return browser.browserConfirmTranslation(bookId, paragraphId, targetLang);
  return invoke<TranslationRecord>("confirm_translation", { bookId, paragraphId, targetLang });
}

export async function exportBilingualEpub(bookId: string, targetLang: string): Promise<string> {
  if (browserPreview) return browser.browserExportBilingualEpub(bookId, targetLang);
  return invoke<string>("export_bilingual_epub", { bookId, targetLang });
}

export async function getModelCatalog(extraUrl?: string): Promise<CatalogResponse> {
  if (browserPreview) return browser.browserGetModelCatalog();
  return invoke<CatalogResponse>("get_model_catalog", { extraUrl: extraUrl ?? null });
}

export async function downloadModel(model: CatalogModel): Promise<void> {
  if (browserPreview) return browser.browserDownloadModel();
  return invoke<void>("download_model", { model });
}

export async function cancelModelDownload(id: string): Promise<void> {
  if (browserPreview) return browser.browserCancelModelDownload(id);
  return invoke<void>("cancel_model_download", { id });
}

export async function deleteModel(id: string): Promise<void> {
  if (browserPreview) return browser.browserDeleteModel();
  return invoke<void>("delete_model", { id });
}

export async function getOcrStatus(): Promise<OcrEngineStatus> {
  if (browserPreview) return browser.browserGetOcrStatus();
  return invoke<OcrEngineStatus>("get_ocr_status");
}

export async function getOcrEngines(): Promise<OcrEngineInfo[]> {
  if (browserPreview) return browser.browserGetOcrEngines();
  return invoke<OcrEngineInfo[]>("get_ocr_engines");
}

export async function downloadOcrModel(): Promise<void> {
  if (browserPreview) return browser.browserDownloadOcrModel();
  return invoke<void>("download_ocr_model");
}

export async function deleteOcrModel(): Promise<void> {
  if (browserPreview) return browser.browserDeleteOcrModel();
  return invoke<void>("delete_ocr_model");
}

/**
 * Reads text on an image with GLM-OCR running in-process through llama.cpp.
 * `dataBase64` may be a bare base64 payload or a full data URL.
 */
export async function ocrImageGlm(dataBase64: string): Promise<string> {
  if (browserPreview) return browser.browserOcrImageGlm(dataBase64);
  return invoke<string>("ocr_image_glm", { dataBase64 });
}

export interface OcrLine {
  text: string;
  confidence: number;
  bbox: [number, number, number, number];
}

export interface OcrBlock {
  text: string;
  title: boolean;
  align: "left" | "center" | "right" | "justify" | string;
  bold: boolean;
}

export interface PageOcrResult {
  text: string;
  confidence: number;
  psm: number;
  blocks: OcrBlock[];
  page_number: number | null;
}

export interface CapturePageImage {
  data_url: string;
  page_number: number | null;
}

export interface CoverOcrResult {
  title: string;
  subtitle: string;
  text: string;
  lines: OcrLine[];
  variant: string;
  psm: number;
  confidence: number;
  roi: string;
}

/** Native Rust OCR for a page (PP-OCRv5 + light post-processing). */
export async function ocrPage(dataBase64: string, sourceLang: string): Promise<PageOcrResult> {
  if (browserPreview) return browser.browserOcrPage(dataBase64, sourceLang);
  return invoke<PageOcrResult>("ocr_page", { dataBase64, sourceLang });
}

/** Native Rust OCR for a cover (PP-OCRv5 + title/subtitle extraction). */
export async function ocrCover(dataBase64: string, sourceLang: string): Promise<CoverOcrResult> {
  if (browserPreview) return browser.browserOcrCover(dataBase64, sourceLang);
  return invoke<CoverOcrResult>("ocr_cover", { dataBase64, sourceLang });
}

/** GLM-OCR page path: llama.cpp recognise then Rust post-processing. */
export async function ocrPageGlm(dataBase64: string, sourceLang: string): Promise<PageOcrResult> {
  if (browserPreview) return browser.browserOcrPageGlm(dataBase64, sourceLang);
  return invoke<PageOcrResult>("ocr_page_glm", { dataBase64, sourceLang });
}

/** GLM-OCR cover path: llama.cpp recognise then Rust post-processing/title. */
export async function ocrCoverGlm(dataBase64: string, sourceLang: string): Promise<CoverOcrResult> {
  if (browserPreview) return browser.browserOcrCoverGlm(dataBase64, sourceLang);
  return invoke<CoverOcrResult>("ocr_cover_glm", { dataBase64, sourceLang });
}

export async function setBookLanguages(
  bookId: string,
  sourceLang: string,
  targetLang: string,
): Promise<Book> {
  if (browserPreview) return browser.browserSetBookLanguages(bookId, sourceLang, targetLang);
  return invoke<Book>("set_book_languages", { bookId, sourceLang, targetLang });
}

export async function captureStart(sourceLang: string, targetLang: string): Promise<Book> {
  if (browserPreview) return browser.browserCaptureStart(sourceLang, targetLang);
  return invoke<Book>("capture_start", { sourceLang, targetLang });
}

export async function captureCover(bookId: string, dataBase64: string, mime: string): Promise<Book> {
  if (browserPreview) return browser.browserCaptureCover(bookId, dataBase64, mime);
  return invoke<Book>("capture_cover", { bookId, dataBase64, mime, ocrText: null });
}

export async function captureDetails(
  bookId: string,
  title: string,
  subtitle: string | null,
): Promise<Book> {
  if (browserPreview) return browser.browserCaptureDetails(bookId, title, subtitle);
  return invoke<Book>("capture_details", { bookId, title, subtitle });
}

export async function capturePage(
  bookId: string,
  dataBase64: string,
  ocrText: string | null = null,
  ocrBlocks: OcrBlock[] | null = null,
  pageNumber: number | null = null,
): Promise<Book> {
  if (browserPreview) return browser.browserCapturePage(bookId, dataBase64, ocrText, ocrBlocks, pageNumber);
  return invoke<Book>("capture_page", { bookId, dataBase64, ocrText, ocrBlocks, pageNumber });
}

export async function captureRemovePage(bookId: string, chapterId: string): Promise<Book> {
  if (browserPreview) return browser.browserCaptureRemovePage(bookId, chapterId);
  return invoke<Book>("capture_remove_page", { bookId, chapterId });
}

export async function splitCapturePages(dataBase64: string): Promise<CapturePageImage[]> {
  if (browserPreview) return [{ data_url: dataBase64, page_number: null }];
  return invoke<CapturePageImage[]>("split_capture_pages", { dataBase64 });
}

export async function captureReorderPages(bookId: string, chapterIds: string[]): Promise<Book> {
  if (browserPreview) return browser.browserCaptureReorderPages(bookId, chapterIds);
  return invoke<Book>("capture_reorder_pages", { bookId, chapterIds });
}

export async function captureFinish(bookId: string): Promise<Book> {
  if (browserPreview) return browser.browserCaptureFinish(bookId);
  return invoke<Book>("capture_finish", { bookId });
}

/** Event names emitted by the Rust pipeline. */
export const EVENTS = {
  progress: "translation:progress",
  paragraph: "translation:paragraph",
  done: "translation:done",
  error: "translation:error",
  modelsProgress: "models:progress",
} as const;

export interface EventPayloads {
  progress: Progress;
  paragraph: ParagraphEvent;
  done: PipelineSummary;
  error: ErrorEvent;
  modelsProgress: ModelProgress;
}

export async function onEvent<K extends keyof EventPayloads>(
  event: K,
  handler: (payload: EventPayloads[K]) => void,
): Promise<() => void> {
  if (browserPreview) {
    return browser.browserListen<EventPayloads[K]>(EVENTS[event], handler);
  }
  return listen<EventPayloads[K]>(EVENTS[event], (e) => handler(e.payload));
}
