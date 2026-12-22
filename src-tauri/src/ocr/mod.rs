//! Native Rust OCR: PP-OCRv5 pages/covers via `pure-onnx-ocr`, minimal text
//! post-processing, thumbnails and GLM-OCR image resizing.

mod cover;
mod image_util;
mod postprocess;
mod ppocr;

use image::DynamicImage;
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
pub struct OcrLine {
    pub text: String,
    pub confidence: f64,
    pub bbox: [i32; 4],
}

/// A selectable page-reading engine. The list is built at runtime so the UI
/// never hard-codes engine names or availability.
#[derive(Debug, Clone, Serialize)]
pub struct OcrEngineInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub available: bool,
    pub installed: bool,
    pub default: bool,
    /// Frontend selector hint: "ppocr" (in-process PP-OCRv5) or "glm".
    pub backend: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PageOcrResult {
    pub text: String,
    pub confidence: f64,
    pub psm: u8,
}

#[derive(Debug, Clone, Serialize)]
pub struct CoverOcrResult {
    pub title: String,
    pub subtitle: String,
    pub text: String,
    pub lines: Vec<OcrLine>,
    pub variant: String,
    pub psm: u8,
    pub confidence: f64,
    pub roi: String,
}

/// Dynamic list of page-reading engines: built-in PP-OCRv5 always, plus the
/// optional GLM-OCR engine when this build supports it.
pub fn page_engines(data_dir: &Path) -> Vec<OcrEngineInfo> {
    let glm = crate::ocr_glm::status(data_dir);
    vec![
        OcrEngineInfo {
            id: "ppocr".into(),
            name: "PP-OCRv5".into(),
            description: "Built-in PaddleOCR PP-OCRv5 mobile detection + Latin/French recognition on this device.".into(),
            available: true,
            installed: true,
            default: true,
            backend: "ppocr".into(),
        },
        OcrEngineInfo {
            id: glm.id,
            name: glm.name,
            description: glm.description,
            available: glm.available,
            installed: glm.installed,
            default: false,
            backend: "glm".into(),
        },
    ]
}

/// Page OCR with PP-OCRv5 (PP-OCRv5 mobile detector + Latin/French
/// recogniser, `psm` is 0 for the neural pipeline).
pub fn ocr_page(
    _data_dir: &Path,
    data_url: &str,
    source_lang: &str,
) -> Result<PageOcrResult, String> {
    let image = image_util::decode_dynamic(data_url)?;
    let (text, confidence) = ppocr::recognize_page(&image, source_lang)?;
    if text.trim().is_empty() {
        return Err("no text was recognised in the image".into());
    }
    Ok(PageOcrResult {
        text,
        confidence: (confidence * 10.0).round() / 10.0,
        psm: 0,
    })
}

/// GLM-OCR page text path: the llama.cpp text is cleaned by the same light
/// post-processing.
pub fn ocr_page_from_text(raw_text: &str, source_lang: &str) -> PageOcrResult {
    PageOcrResult {
        text: postprocess::postprocess_page_text(raw_text, source_lang),
        confidence: 100.0,
        psm: 0,
    }
}

/// Cover OCR with PP-OCRv5: largest retained text lines form the title, the
/// lines below them form the subtitle.
pub fn ocr_cover(
    _data_dir: &Path,
    data_url: &str,
    source_lang: &str,
) -> Result<CoverOcrResult, String> {
    let image = image_util::decode_dynamic(data_url)?;
    let result = ppocr::recognize_cover(&image, source_lang)?;
    if result.title.trim().is_empty() {
        return Err("no cover title could be read".into());
    }
    let lines = result
        .lines
        .into_iter()
        .map(|line| OcrLine {
            text: line.text,
            confidence: (line.confidence * 10.0).round() / 10.0,
            bbox: [
                line.bbox[0].round() as i32,
                line.bbox[1].round() as i32,
                line.bbox[2].round() as i32,
                line.bbox[3].round() as i32,
            ],
        })
        .collect();
    Ok(CoverOcrResult {
        title: result.title,
        subtitle: result.subtitle,
        text: result.text,
        lines,
        variant: "ppocrv5".into(),
        psm: 0,
        confidence: (result.confidence * 10.0).round() / 10.0,
        roi: "full".into(),
    })
}

/// GLM-OCR cover text path: parse title/subtitle from plain text.
pub fn ocr_cover_from_text(raw_text: &str, source_lang: &str) -> CoverOcrResult {
    let (title, subtitle) = cover::parse_cover_text(raw_text, source_lang);
    let lines = raw_text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| OcrLine { text: line.to_string(), confidence: 100.0, bbox: [0, 0, 0, 0] })
        .collect();
    CoverOcrResult {
        title,
        subtitle,
        text: postprocess::postprocess_page_text(raw_text, source_lang),
        lines,
        variant: "text".into(),
        psm: 0,
        confidence: 100.0,
        roi: "text".into(),
    }
}

pub fn thumbnail_data_url(bytes: &[u8]) -> Option<String> {
    image_util::thumbnail_data_url(bytes)
}

pub fn resize_for_glm(data_url: &str, max_side: u32) -> Result<Vec<u8>, String> {
    image_util::resize_for_glm(data_url, max_side)
}

pub fn recognize_paragraphs(image: &DynamicImage, source_lang: &str) -> Result<Vec<String>, String> {
    ppocr::recognize_paragraphs(image, source_lang)
}
