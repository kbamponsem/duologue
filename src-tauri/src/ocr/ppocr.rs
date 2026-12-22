//! PP-OCRv5 page and cover OCR using the `pure-onnx-ocr` crate.
//!
//! The crate owns the PaddleOCR pipeline: DBNet detection post-processing
//! (contours, polygon scores, unclip), perspective text-line cropping, SVTR
//! recognition preprocessing, CTC greedy decoding and dictionary/space-char
//! handling. This module only adapts the embedded models, merges same-baseline
//! fragments, filters the page text column, groups lines into paragraphs and
//! asks `cover` to pick a title/subtitle.

use super::cover;
use super::postprocess::postprocess_page_text;
use image::DynamicImage;
use pure_onnx_ocr::{OcrEngine, OcrEngineBuilder};
use std::sync::OnceLock;

static DET_MODEL: &[u8] = include_bytes!("../../resources/ocr/ppocr/det.onnx");
static REC_MODEL: &[u8] = include_bytes!("../../resources/ocr/ppocr/rec.onnx");
static LATIN_DICT: &str = include_str!("../../resources/ocr/ppocr/latin_dict.txt");

/// Longest side sent to the detector. Dense book pages keep more small text at
/// 1280 than PaddleOCR's sign/screenshot default of 960.
const DET_LIMIT_SIDE: u32 = 1280;
static ENGINE: OnceLock<Result<OcrEngine, String>> = OnceLock::new();

pub(super) fn engine() -> Result<&'static OcrEngine, String> {
    let result = ENGINE.get_or_init(|| {
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().min(4))
            .unwrap_or(2)
            .max(1);
        OcrEngineBuilder::new()
            .det_model_bytes(DET_MODEL.to_vec())
            .rec_model_bytes(REC_MODEL.to_vec())
            .dictionary_text(LATIN_DICT)
            .det_limit_side_len(DET_LIMIT_SIDE)
            .det_unclip_ratio(1.5)
            .det_threshold(0.3)
            .det_box_threshold(0.6)
            .rec_use_space_char(true)
            .rec_batch_size(1)
            .inference_threads(threads)
            .build()
            .map_err(|e| format!("PP-OCRv5 could not start: {e}"))
    });
    result.as_ref().map_err(Clone::clone)
}

#[derive(Clone, Debug)]
pub(super) struct RecognizedLine {
    pub text: String,
    pub bbox: [f32; 4],
    pub confidence: f64,
}

pub(super) struct RecognizedCover {
    pub title: String,
    pub subtitle: String,
    pub text: String,
    pub lines: Vec<RecognizedLine>,
    pub confidence: f64,
}

fn height(line: &RecognizedLine) -> f32 {
    (line.bbox[3] - line.bbox[1]).max(1.0)
}

fn weighted_confidence(lines: &[RecognizedLine]) -> f64 {
    let weight: usize = lines.iter().map(|l| l.text.len().max(1)).sum();
    if weight == 0 {
        0.0
    } else {
        lines
            .iter()
            .map(|l| l.confidence * l.text.len().max(1) as f64)
            .sum::<f64>()
            / weight as f64
    }
}

/// Runs `pure-onnx-ocr` and converts its results to app lines.
fn recognize_raw(image: &DynamicImage) -> Result<Vec<RecognizedLine>, String> {
    let engine = engine()?;
    let results = engine
        .run_from_image(image)
        .map_err(|e| format!("PP-OCRv5 recognition failed: {e}"))?;
    let mut lines = Vec::with_capacity(results.len());
    for result in results {
        let text = result.text.trim().to_string();
        if text.is_empty() {
            continue;
        }
        let mut bbox = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for point in result.bounding_box.exterior().points() {
            bbox[0] = bbox[0].min(point.x() as f32);
            bbox[1] = bbox[1].min(point.y() as f32);
            bbox[2] = bbox[2].max(point.x() as f32);
            bbox[3] = bbox[3].max(point.y() as f32);
        }
        lines.push(RecognizedLine {
            text,
            bbox,
            // App confidence convention is 0..100.
            confidence: result.confidence as f64 * 100.0,
        });
    }
    Ok(lines)
}

fn sort_reading_order(lines: &mut [RecognizedLine]) {
    lines.sort_by(|a, b| {
        let ay = (a.bbox[1] + a.bbox[3]) / 2.0;
        let by = (b.bbox[1] + b.bbox[3]) / 2.0;
        ay.partial_cmp(&by)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.bbox[0].partial_cmp(&b.bbox[0]).unwrap_or(std::cmp::Ordering::Equal))
    });
}

/// Merges text fragments that share a baseline (PP-OCR sometimes splits a
/// spaced title or a blurred line into separate boxes).
fn merge_same_baseline(mut lines: Vec<RecognizedLine>) -> Vec<RecognizedLine> {
    sort_reading_order(&mut lines);
    let mut merged: Vec<RecognizedLine> = Vec::new();
    for line in lines {
        let lh = height(&line);
        let mut target: Option<usize> = None;
        for (index, existing) in merged.iter().enumerate() {
            let eh = height(existing);
            let overlap = (line.bbox[3].min(existing.bbox[3]) - line.bbox[1].max(existing.bbox[1])).max(0.0);
            if overlap < 0.55 * lh.min(eh) {
                continue;
            }
            let gap = if line.bbox[0] >= existing.bbox[2] {
                line.bbox[0] - existing.bbox[2]
            } else if existing.bbox[0] >= line.bbox[2] {
                existing.bbox[0] - line.bbox[2]
            } else {
                0.0
            };
            if gap <= (lh.max(eh) * 2.5).max(8.0) {
                target = Some(index);
                break;
            }
        }
        if let Some(index) = target {
            let existing = &mut merged[index];
            let prepend = line.bbox[0] < existing.bbox[0];
            if prepend {
                existing.text = format!("{} {}", line.text, existing.text);
            } else {
                existing.text = format!("{} {}", existing.text, line.text);
            }
            for i in 0..4 {
                existing.bbox[i] = if i < 2 {
                    existing.bbox[i].min(line.bbox[i])
                } else {
                    existing.bbox[i].max(line.bbox[i])
                };
            }
            let ew = existing.text.len().max(1) as f64;
            let lw = line.text.len().max(1) as f64;
            existing.confidence = (existing.confidence * ew + line.confidence * lw) / (ew + lw);
        } else {
            merged.push(line);
        }
    }
    merged
}

fn median(values: &mut [f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    values[values.len() / 2]
}

/// A photographed page often includes a laptop keyboard or other printed
/// objects beside the book. PP-OCR correctly reads those labels, so keep only
/// lines overlapping the main body-text column (estimated from long wrapped
/// lines of the page).
fn filter_to_text_column(lines: Vec<RecognizedLine>) -> Vec<RecognizedLine> {
    if lines.len() < 4 {
        return lines;
    }
    let mut heights: Vec<f32> = lines.iter().map(height).collect();
    let median_height = median(&mut heights).max(1.0);
    let long: Vec<&RecognizedLine> = lines
        .iter()
        .filter(|l| l.bbox[2] - l.bbox[0] > median_height * 4.0)
        .collect();
    if long.len() < 3 {
        return lines;
    }
    let mut lefts: Vec<f32> = long.iter().map(|l| l.bbox[0]).collect();
    let mut rights: Vec<f32> = long.iter().map(|l| l.bbox[2]).collect();
    let col_left = median(&mut lefts);
    let col_right = median(&mut rights);
    let margin = median_height * 0.5;
    lines
        .into_iter()
        .filter(|line| {
            let width = (line.bbox[2] - line.bbox[0]).max(1.0);
            let overlap = (line.bbox[2].min(col_right + margin) - line.bbox[0].max(col_left - margin)).max(0.0);
            overlap >= width * 0.4
        })
        .collect()
}

fn line_ends_sentence(text: &str) -> bool {
    text.trim_end()
        .chars()
        .last()
        .map(|c| matches!(c, '.' | '!' | '?' | '…' | '»' | '"'))
        .unwrap_or(false)
}

fn line_starts_upper(text: &str) -> bool {
    text.trim_start().chars().next().map(|c| c.is_uppercase()).unwrap_or(false)
}

/// Groups recognised lines into paragraphs using blank-line gaps, paragraph
/// indentation and short sentence-ending lines, then applies the shared line
/// joining/French spacing cleanup.
fn group_paragraphs(lines: &[RecognizedLine], source_lang: &str) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let mut heights: Vec<f32> = lines.iter().map(height).collect();
    let median_height = median(&mut heights);
    let mut lefts: Vec<f32> = lines.iter().map(|l| l.bbox[0]).collect();
    let median_left = median(&mut lefts);
    let mut rights: Vec<f32> = lines.iter().map(|l| l.bbox[2]).collect();
    let median_right = median(&mut rights);
    let mut gaps: Vec<f32> = lines
        .windows(2)
        .map(|pair| (pair[1].bbox[1] - pair[0].bbox[3]).max(0.0))
        .collect();
    let median_gap = median(&mut gaps);

    let mut paragraphs: Vec<Vec<&RecognizedLine>> = Vec::new();
    let mut current: Vec<&RecognizedLine> = Vec::new();
    for line in lines {
        let start_new = if let Some(prev) = current.last() {
            let gap = line.bbox[1] - prev.bbox[3];
            let indent = line.bbox[0] - median_left;
            let blank_line = gap > (median_gap * 1.8).max(median_height * 0.75);
            let indented = indent > median_height * 0.8;
            let short_end = prev.bbox[2] < median_right - median_height * 1.5
                && line_ends_sentence(&prev.text)
                && line_starts_upper(&line.text);
            blank_line || indented || short_end
        } else {
            true
        };
        if start_new && !current.is_empty() {
            paragraphs.push(std::mem::take(&mut current));
        }
        current.push(line);
    }
    if !current.is_empty() {
        paragraphs.push(current);
    }

    let raw = paragraphs
        .iter()
        .map(|paragraph| {
            paragraph
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    postprocess_page_text(&raw, source_lang)
}

pub fn recognize_page(image: &DynamicImage, source_lang: &str) -> Result<(String, f64), String> {
    let lines = recognize_raw(image)?;
    let lines = filter_to_text_column(lines);
    let mut lines = merge_same_baseline(lines);
    sort_reading_order(&mut lines);
    let text = group_paragraphs(&lines, source_lang);
    Ok((text, weighted_confidence(&lines)))
}

pub fn recognize_cover(image: &DynamicImage, source_lang: &str) -> Result<RecognizedCover, String> {
    let lines = merge_same_baseline(recognize_raw(image)?);
    let (title, subtitle) = cover::parse_cover_lines(&lines, source_lang);
    let text = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
    let confidence = weighted_confidence(&lines);
    Ok(RecognizedCover { title, subtitle, text, lines, confidence })
}

pub fn recognize_paragraphs(image: &DynamicImage, source_lang: &str) -> Result<Vec<String>, String> {
    let (text, _) = recognize_page(image, source_lang)?;
    let paragraphs: Vec<String> = text
        .split("\n\n")
        .map(|block| block.trim().to_string())
        .filter(|block| !block.is_empty())
        .collect();
    if paragraphs.is_empty() {
        return Err("no text was recognised in the image".into());
    }
    Ok(paragraphs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_split_title_fragments_on_the_same_baseline() {
        let lines = vec![
            RecognizedLine { text: "L'ESCLAVAGE".into(), bbox: [208.0, 294.0, 493.0, 360.0], confidence: 100.0 },
            RecognizedLine { text: "RACONTÉ".into(), bbox: [240.0, 356.0, 454.0, 418.0], confidence: 100.0 },
            RecognizedLine { text: "Christiane".into(), bbox: [215.0, 243.0, 373.0, 281.0], confidence: 100.0 },
            RecognizedLine { text: "Taubira".into(), bbox: [375.0, 248.0, 492.0, 282.0], confidence: 100.0 },
        ];
        let merged = merge_same_baseline(lines);
        assert_eq!(merged.len(), 3);
        assert!(merged.iter().any(|l| l.text == "Christiane Taubira"), "{merged:?}");
    }

    #[test]
    #[ignore = "needs OCR_PAGE_PATH pointing at a page photo"]
    fn ppocr_probe() {
        let path = std::env::var("OCR_PAGE_PATH").expect("OCR_PAGE_PATH");
        let image = image::open(&path).expect("image");
        let started = std::time::Instant::now();
        match recognize_page(&image, "fr") {
            Ok((text, conf)) => eprintln!("PP-OCR {}ms conf={conf}\n{text}", started.elapsed().as_millis()),
            Err(err) => eprintln!("PP-OCR error after {}ms: {err}", started.elapsed().as_millis()),
        }
    }

    #[test]
    #[ignore = "needs OCR_COVER_PATH pointing at a cover photo"]
    fn ppocr_cover_probe() {
        let path = std::env::var("OCR_COVER_PATH").expect("OCR_COVER_PATH");
        let image = image::open(&path).expect("image");
        let result = recognize_cover(&image, "fr").expect("cover");
        eprintln!("title={:?} subtitle={:?} text={:?}", result.title, result.subtitle, result.text);
    }
}
