import { ref, type Ref } from "vue";
import {
  getOcrEngines,
  importBook,
  ocrPage,
  ocrPageGlm,
  setBookLanguages,
  type OcrBlock,
} from "../api";
import { getPageOcrEngine } from "../ocrPreference";
import type { TranslatorSettings } from "../types";
import { fullTitle, otherLang } from "../types";
import type { PendingImport, ShowToast } from "./types";

export interface ImportOptions {
  settings: Ref<TranslatorSettings | null>;
  refreshLibrary: () => Promise<void>;
  openBook: (bookId: string) => Promise<void>;
  onStart: (force: boolean) => Promise<void> | void;
  showToast: ShowToast;
}

export function useImportFlow({ settings, refreshLibrary, openBook, onStart, showToast }: ImportOptions) {
  const importOpen = ref(false);
  const importBusy = ref(false);
  const importError = ref("");
  const importStatus = ref("");
  const pendingImport = ref<PendingImport | null>(null);

  function onFileChosen(payload: PendingImport) {
    pendingImport.value = payload;
    importError.value = "";
    importStatus.value = "";
    importOpen.value = true;
  }

  function closeImport() {
    if (importBusy.value) return;
    importOpen.value = false;
    pendingImport.value = null;
    importError.value = "";
    importStatus.value = "";
  }

  /** Force-close when navigating away (mirrors the old goDest behaviour). */
  function dismissImport() {
    importOpen.value = false;
    pendingImport.value = null;
  }

  async function chooseImageOcr(imageUrl: string, sourceLang: string): Promise<{ text: string; blocks: OcrBlock[] } | null> {
    let useGlm = false;
    try {
      const engines = await getOcrEngines();
      const installed = engines.filter((engine) => engine.available && engine.installed);
      const preferred = getPageOcrEngine();
      const selected =
        installed.find((engine) => engine.id === preferred) ??
        installed.find((engine) => engine.default) ??
        installed[0];
      useGlm = selected?.backend === "glm";
    } catch {
      useGlm = false;
    }
    if (useGlm) {
      try {
        const result = await ocrPageGlm(imageUrl, sourceLang);
        return { text: result.text, blocks: result.blocks };
      } catch (err) {
        console.warn("GLM-OCR failed, falling back to PP-OCRv5", err);
      }
    }
    try {
      const result = await ocrPage(imageUrl, sourceLang);
      return { text: result.text, blocks: result.blocks };
    } catch (err) {
      // OCR runtime unavailable: let the backend's built-in engine try.
      console.warn("device OCR failed, falling back to built-in OCR", err);
      return null;
    }
  }

  async function onImportConfirm(startTranslating: boolean, sourceLang = "fr", targetLang = "en") {
    const pending = pendingImport.value;
    if (!pending || !settings.value || importBusy.value) return;
    const chosenSource = sourceLang === "en" ? "en" : "fr";
    const chosenTarget = targetLang === chosenSource ? otherLang(chosenSource) : targetLang === "fr" ? "fr" : "en";
    importBusy.value = true;
    importError.value = "";
    importStatus.value = "";
    try {
      let ocrText: string | null = null;
      let ocrBlocks: OcrBlock[] | null = null;
      const isImage =
        pending.mime.startsWith("image/") || /\.(png|jpe?g|webp|tiff?|bmp|heic)$/i.test(pending.fileName);
      if (isImage) {
        importStatus.value = "Reading the image on this device…";
        const mime = pending.mime.startsWith("image/") ? pending.mime : "image/jpeg";
        const imageUrl = `data:${mime};base64,${pending.base64}`;
        const result = await chooseImageOcr(imageUrl, chosenSource);
        if (result) {
          ocrText = result.text;
          ocrBlocks = result.blocks;
        }
        if (ocrText !== null && !ocrText.trim()) {
          throw new Error("No text was recognised in this image. Try a clearer, well-lit photo.");
        }
      }
      importStatus.value = isImage ? "Adding the book to your library…" : "";
      let book = await importBook(pending.fileName, pending.base64, chosenSource, { ocrText, ocrBlocks });
      book = await setBookLanguages(book.id, chosenSource, chosenTarget);
      importOpen.value = false;
      pendingImport.value = null;
      await refreshLibrary();
      await openBook(book.id);
      const count = book.chapters.reduce((n, c) => n + c.paragraphs.length, 0);
      showToast(`Added “${fullTitle(book)}” with ${count} paragraphs.`);
      if (startTranslating) await onStart(false);
    } catch (err) {
      importError.value = err instanceof Error ? err.message : "The file could not be added to the library.";
    } finally {
      importBusy.value = false;
      importStatus.value = "";
    }
  }

  return {
    importOpen,
    importBusy,
    importError,
    importStatus,
    pendingImport,
    onFileChosen,
    closeImport,
    dismissImport,
    onImportConfirm,
  };
}

export type ImportController = ReturnType<typeof useImportFlow>;
