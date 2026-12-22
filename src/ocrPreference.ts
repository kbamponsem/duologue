/**
 * Page OCR engine preference. `ppocr` (the built-in PP-OCRv5 pipeline) is the
 * default; another installed engine can be stored by id. The selectable list
 * and its labels come from the backend `get_ocr_engines` command.
 */
export type PageOcrEngine = string;

export const DEFAULT_PAGE_OCR_ENGINE: PageOcrEngine = "ppocr";
const STORAGE_KEY = "duologue:ocr-engine";
const LEGACY_BUILTIN = "builtin";

export function getPageOcrEngine(): PageOcrEngine {
  try {
    const stored = window.localStorage.getItem(STORAGE_KEY);
    if (!stored || stored === LEGACY_BUILTIN) return DEFAULT_PAGE_OCR_ENGINE;
    return stored;
  } catch {
    return DEFAULT_PAGE_OCR_ENGINE;
  }
}

export function setPageOcrEngine(engine: PageOcrEngine): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, engine);
  } catch (err) {
    console.warn("Could not save the page OCR engine preference", err);
  }
}
