//! Whole recognition engine shared by the OCR and translation pipelines.
//!
//! Recognition is delegated to maintained libraries:
//! * `pure-onnx-ocr` — PP-OCRv5 text detection + SVTR/CTC recognition;
//! * `lingua` — statistical language recognition (source/target checks);
//! * `hyphenation` + `unicode-segmentation` + `unicode-normalization` — text
//!   normalization and language-aware line-break dehyphenation;
//! * `imageproc` — Otsu ink-coverage measurement for bold title detection.
//!
//! Layout classification (page numbers, titles, alignment, bold) lives in
//! `page.rs`/`cover.rs` and produces the shared `RecognizedPage` model consumed
//! by the OCR capture flow and (through `Paragraph::is_title`) the translation
//! pipeline.

mod cover;
mod language;
mod page;
mod text;

use image::DynamicImage;
use pure_onnx_ocr::{OcrEngine, OcrEngineBuilder};
use std::sync::OnceLock;

pub use language::LanguageRecognizer;
pub use page::{RecognizedCover, RecognizedPage, SpreadCrop};

/// Unified recognition service: text/OCR recognition, layout recognition and
/// language recognition behind one object.
pub struct RecognitionEngine {
    ocr: OcrEngine,
    language: LanguageRecognizer,
}

impl RecognitionEngine {
    fn new() -> Result<Self, String> {
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().min(4))
            .unwrap_or(2)
            .max(1);
        let ocr = OcrEngineBuilder::new()
            .det_model_bytes(page::DET_MODEL.to_vec())
            .rec_model_bytes(page::REC_MODEL.to_vec())
            .dictionary_text(page::LATIN_DICT)
            .det_limit_side_len(page::DET_LIMIT_SIDE)
            .det_unclip_ratio(1.5)
            .det_threshold(0.3)
            .det_box_threshold(0.6)
            .rec_use_space_char(true)
            .rec_batch_size(1)
            .inference_threads(threads)
            .build()
            .map_err(|e| format!("PP-OCRv5 could not start: {e}"))?;
        Ok(Self { ocr, language: LanguageRecognizer::new() })
    }

    pub fn recognize_page(&self, image: &DynamicImage, source_lang: &str) -> Result<RecognizedPage, String> {
        page::recognize_page(&self.ocr, image, source_lang)
    }

    pub fn recognize_cover(&self, image: &DynamicImage, source_lang: &str) -> Result<RecognizedCover, String> {
        page::recognize_cover(&self.ocr, image, source_lang)
    }

    pub fn detect_page_number(&self, image: &DynamicImage) -> Result<Option<u32>, String> {
        page::detect_page_number_only(&self.ocr, image)
    }

    pub fn detect_spread(&self, image: &DynamicImage) -> Result<Option<Vec<SpreadCrop>>, String> {
        page::detect_spread(&self.ocr, image)
    }

    pub fn detect_language(&self, text: &str) -> Option<&'static str> {
        self.language.detect(text)
    }
}

static ENGINE: OnceLock<Result<RecognitionEngine, String>> = OnceLock::new();

/// Lazily initialised process-wide recognition engine (models load once).
pub fn engine() -> Result<&'static RecognitionEngine, String> {
    let result = ENGINE.get_or_init(RecognitionEngine::new);
    result.as_ref().map_err(Clone::clone)
}

/// Splits a two-page spread photo into two page images based on page numbers.
pub fn detect_spread(image: &DynamicImage) -> Result<Option<Vec<SpreadCrop>>, String> {
    engine()?.detect_spread(image)
}

/// Reads only the printed page number from the bottom of an image.
pub fn detect_page_number(image: &DynamicImage) -> Result<Option<u32>, String> {
    engine()?.detect_page_number(image)
}

/// Language-aware text cleanup (NFC + line joining/dehyphenation).
pub fn clean_text(text: &str, source_lang: &str) -> String {
    text::postprocess_page_text(text, source_lang)
}

/// Cover title/subtitle parser for plain text (GLM path and simple covers).
pub fn parse_cover_text(text: &str, source_lang: &str) -> (String, String) {
    cover::parse_cover_text(text, source_lang)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs OCR_PAGE_PATH pointing at a page photo"]
    fn ppocr_probe() {
        let path = std::env::var("OCR_PAGE_PATH").expect("OCR_PAGE_PATH");
        let image = image::open(&path).expect("image");
        let engine = engine().expect("engine");
        eprintln!("DETECT_NUMBER {:?}", engine.detect_page_number(&image));
        let page = engine.recognize_page(&image, "fr").expect("page");
        eprintln!("PAGE_NUMBER {:?}", page.page_number);
        for block in &page.blocks {
            eprintln!("BLOCK title={} align={} bold={} text={:?}", block.title, block.align, block.bold, block.text);
        }
    }

    #[test]
    fn recognizes_languages_through_lingua() {
        let engine = engine().expect("recognition engine");
        assert_eq!(engine.detect_language("La réunion a été déplacée à jeudi après-midi avec toute l'équipe."), Some("fr"));
        assert_eq!(engine.detect_language("The meeting was moved to Thursday afternoon with the whole team."), Some("en"));
    }
}
