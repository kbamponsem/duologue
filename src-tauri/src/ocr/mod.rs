//! Native Rust OCR: PP-OCRv5 pages/covers via `pure-onnx-ocr`, minimal text
//! post-processing, thumbnails and GLM-OCR image resizing.

mod image_util;

use crate::recognition;
use image::DynamicImage;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
pub struct OcrLine {
    pub text: String,
    pub confidence: f64,
    pub bbox: [i32; 4],
}

/// A page image produced by spread detection (JPEG data URL + printed number).
#[derive(Debug, Clone, Serialize)]
pub struct CapturePageImage {
    pub data_url: String,
    pub page_number: Option<u32>,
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

/// One OCR-recognised paragraph with display metadata for title elements.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrBlock {
    pub text: String,
    #[serde(default)]
    pub title: bool,
    /// "left", "center", "right" or "justify".
    #[serde(default)]
    pub align: String,
    #[serde(default)]
    pub bold: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PageOcrResult {
    pub text: String,
    pub confidence: f64,
    pub psm: u8,
    pub blocks: Vec<OcrBlock>,
    pub page_number: Option<u32>,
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
    let engine = recognition::engine()?;
    let page = engine.recognize_page(&image, source_lang)?;
    let blocks: Vec<OcrBlock> = page
        .blocks
        .into_iter()
        .map(|block| OcrBlock {
            text: block.text,
            title: block.title,
            align: block.align,
            bold: block.bold,
        })
        .collect();
    let text = blocks
        .iter()
        .map(|block| block.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    if text.trim().is_empty() {
        return Err("no text was recognised in the image".into());
    }
    Ok(PageOcrResult {
        text,
        confidence: (page.confidence * 10.0).round() / 10.0,
        psm: 0,
        blocks,
        page_number: page.page_number,
    })
}

/// GLM-OCR page text path: the llama.cpp text is cleaned by the same light
/// post-processing.
pub fn ocr_page_from_text(raw_text: &str, source_lang: &str) -> PageOcrResult {
    let text = recognition::clean_text(raw_text, source_lang);
    let blocks = text
        .split("\n\n")
        .map(str::trim)
        .filter(|block| !block.is_empty())
        .map(|block| OcrBlock {
            text: block.to_string(),
            title: false,
            align: "left".into(),
            bold: false,
        })
        .collect();
    PageOcrResult { text, confidence: 100.0, psm: 0, blocks, page_number: None }
}

/// Cover OCR with PP-OCRv5: largest retained text lines form the title, the
/// lines below them form the subtitle.
pub fn ocr_cover(
    _data_dir: &Path,
    data_url: &str,
    source_lang: &str,
) -> Result<CoverOcrResult, String> {
    let image = image_util::decode_dynamic(data_url)?;
    let engine = recognition::engine()?;
    let result = engine.recognize_cover(&image, source_lang)?;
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
    let (title, subtitle) = recognition::parse_cover_text(raw_text, source_lang);
    let lines = raw_text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| OcrLine { text: line.to_string(), confidence: 100.0, bbox: [0, 0, 0, 0] })
        .collect();
    CoverOcrResult {
        title,
        subtitle,
        text: recognition::clean_text(raw_text, source_lang),
        lines,
        variant: "text".into(),
        psm: 0,
        confidence: 100.0,
        roi: "text".into(),
    }
}

/// Splits a two-page spread photo into two JPEG data URLs ordered by page
/// number. Returns the original image as a single page when no spread is found.
pub fn split_capture_pages(data_url: &str) -> Result<Vec<CapturePageImage>, String> {
    let image = image_util::decode_dynamic(data_url)?;
    let Some(crops) = recognition::detect_spread(&image)? else {
        return Ok(vec![CapturePageImage { data_url: data_url.to_string(), page_number: None }]);
    };
    let mut pages = Vec::with_capacity(crops.len());
    for crop in crops {
        let rgb = crop.image.to_rgb8();
        let mut out = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90);
        encoder
            .encode_image(&image::DynamicImage::ImageRgb8(rgb))
            .map_err(|e| format!("could not encode split page: {e}"))?;
        let b64 = {
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD.encode(out)
        };
        pages.push(CapturePageImage {
            data_url: format!("data:image/jpeg;base64,{b64}"),
            page_number: crop.page_number,
        });
    }
    Ok(pages)
}

/// Reads the printed page number from an image file's bytes.
pub fn detect_page_number_from_bytes(bytes: &[u8]) -> Option<u32> {
    let image = image::load_from_memory(bytes).ok()?;
    recognition::detect_page_number(&image).ok().flatten()
}

/// Reads the printed page number from a stored thumbnail or data URL.
pub fn detect_page_number_from_data_url(data_url: &str) -> Option<u32> {
    let image = image_util::decode_dynamic(data_url).ok()?;
    recognition::detect_page_number(&image).ok().flatten()
}

pub fn thumbnail_data_url(bytes: &[u8]) -> Option<String> {
    image_util::thumbnail_data_url(bytes)
}

pub fn resize_for_glm(data_url: &str, max_side: u32) -> Result<Vec<u8>, String> {
    image_util::resize_for_glm(data_url, max_side)
}

pub fn recognize_blocks(image: &DynamicImage, source_lang: &str) -> Result<Vec<OcrBlock>, String> {
    let engine = recognition::engine()?;
    let page = engine.recognize_page(image, source_lang)?;
    let blocks: Vec<OcrBlock> = page
        .blocks
        .into_iter()
        .map(|block| OcrBlock {
            text: block.text,
            title: block.title,
            align: block.align,
            bold: block.bold,
        })
        .filter(|block| !block.text.trim().is_empty())
        .collect();
    if blocks.is_empty() {
        return Err("no text was recognised in the image".into());
    }
    Ok(blocks)
}

pub fn paragraph_from_block(block: OcrBlock) -> crate::model::Paragraph {
    let title = block.title;
    crate::model::Paragraph {
        id: String::new(),
        text: block.text,
        heading: title,
        title,
        align: crate::model::ParagraphAlign::from_name(&block.align),
        bold: block.bold,
        ..Default::default()
    }
}

#[cfg(test)]
mod spread_probe_tests {
    use super::*;
    use base64::Engine as _;

    #[test]
    #[ignore = "needs OCR_SPREAD_PATH pointing at a spread photo"]
    fn split_and_read_spread_probe() {
        let path = std::env::var("OCR_SPREAD_PATH").expect("OCR_SPREAD_PATH");
        let bytes = std::fs::read(&path).unwrap();
        let url = format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes));
        let pages = split_capture_pages(&url).expect("split");
        eprintln!("SPLIT {} pages", pages.len());
        for (i, page) in pages.iter().enumerate() {
            let data_dir = std::env::temp_dir().join(format!("brt-spread-probe-{}", std::process::id()));
            let result = ocr_page(&data_dir, &page.data_url, "fr").expect("ocr page");
            eprintln!("PAGE {i}: hint={:?} ocr_number={:?} text_prefix={:?}", page.page_number, result.page_number, result.blocks.first().map(|b| b.text.chars().take(50).collect::<String>()));
        }
    }
}
