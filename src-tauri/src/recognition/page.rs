//! PP-OCRv5 page and cover OCR using the `pure-onnx-ocr` crate.
//!
//! The crate owns the PaddleOCR pipeline: DBNet detection post-processing
//! (contours, polygon scores, unclip), perspective text-line cropping, SVTR
//! recognition preprocessing, CTC greedy decoding and dictionary/space-char
//! handling. This module only adapts the embedded models, merges same-baseline
//! fragments, filters the page text column, groups lines into paragraphs and
//! asks `cover` to pick a title/subtitle.

use super::cover;
use super::text::postprocess_page_text;
use image::{DynamicImage, GrayImage};
use pure_onnx_ocr::OcrEngine;

pub const DET_LIMIT_SIDE: u32 = 1280;
/// Shared vertical band where a printed folio may appear (bottom 25%).
const PAGE_NUMBER_BAND_TOP: f32 = 0.75;
const MIN_PAGE_NUMBER_CONFIDENCE: f64 = 60.0;
const MAX_PAGE_NUMBER: u32 = 1500;
pub const DET_MODEL: &[u8] = include_bytes!("../../resources/ocr/ppocr/det.onnx");
pub const REC_MODEL: &[u8] = include_bytes!("../../resources/ocr/ppocr/rec.onnx");
pub const LATIN_DICT: &str = include_str!("../../resources/ocr/ppocr/latin_dict.txt");

#[derive(Clone, Debug)]
pub struct RecognizedLine {
    pub text: String,
    pub bbox: [f32; 4],
    pub confidence: f64,
}

#[derive(Clone, Debug)]
pub struct ParagraphBlock {
    pub text: String,
    pub title: bool,
    pub align: String,
    pub bold: bool,
}

pub struct RecognizedPage {
    pub blocks: Vec<ParagraphBlock>,
    pub confidence: f64,
    pub page_number: Option<u32>,
}

pub struct SpreadCrop {
    pub image: DynamicImage,
    pub page_number: Option<u32>,
}

pub struct RecognizedCover {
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
fn recognize_raw(engine: &OcrEngine, image: &DynamicImage) -> Result<Vec<RecognizedLine>, String> {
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
            // Wrapped lines on a curved page can overlap vertically too, so
            // same-baseline fragments must share a baseline and be beside each
            // other, not stacked on top of each other.
            let line_center = (line.bbox[1] + line.bbox[3]) / 2.0;
            let existing_center = (existing.bbox[1] + existing.bbox[3]) / 2.0;
            if (line_center - existing_center).abs() > 0.35 * lh.min(eh) {
                continue;
            }
            let line_w = (line.bbox[2] - line.bbox[0]).max(1.0);
            let existing_w = (existing.bbox[2] - existing.bbox[0]).max(1.0);
            let h_overlap = (line.bbox[2].min(existing.bbox[2]) - line.bbox[0].max(existing.bbox[0])).max(0.0);
            if h_overlap > 0.2 * line_w.min(existing_w) {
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
    let mid = values.len() / 2;
    if values.len() % 2 == 0 {
        (values[mid - 1] + values[mid]) / 2.0
    } else {
        values[mid]
    }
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

fn parse_page_number(text: &str) -> Option<u32> {
    let stripped = text
        .trim()
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '–' | '—' | '.' | '·' | '•' | '|' | '[' | ']' | '(' | ')'));
    if stripped.is_empty() || stripped.chars().count() > 4 || !stripped.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    stripped.parse::<u32>().ok().filter(|number| *number > 0 && *number <= MAX_PAGE_NUMBER)
}

fn looks_like_page_number(text: &str) -> bool {
    parse_page_number(text).is_some()
}

fn bottom_page_number(lines: &[RecognizedLine], min_top: f32) -> Option<u32> {
    lines
        .iter()
        .filter(|line| line.bbox[1] >= min_top && line.confidence >= MIN_PAGE_NUMBER_CONFIDENCE)
        .filter_map(|line| parse_page_number(&line.text).map(|number| (line.bbox[3], number)))
        .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(_, number)| number)
}

/// Removes page numbers sitting in the bottom band of the page (centred or
/// justified left/right).
fn remove_page_numbers(lines: Vec<RecognizedLine>, image_height: f32) -> Vec<RecognizedLine> {
    let bottom = image_height * PAGE_NUMBER_BAND_TOP;
    let page_line = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.bbox[1] >= bottom && looks_like_page_number(&line.text))
        .max_by(|(_, a), (_, b)| a.bbox[3].partial_cmp(&b.bbox[3]).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(index, _)| index);
    lines
        .into_iter()
        .enumerate()
        .filter(|(index, _)| Some(*index) != page_line)
        .map(|(_, line)| line)
        .collect()
}

/// Ink coverage inside a text box from an Otsu-thresholded crop, used to tell
/// bold display titles from regular body text.
fn ink_density(gray: &GrayImage, bbox: [f32; 4]) -> Option<f32> {
    let (w, h) = gray.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let x0 = bbox[0].floor().clamp(0.0, (w - 1) as f32) as u32;
    let y0 = bbox[1].floor().clamp(0.0, (h - 1) as f32) as u32;
    let x1 = bbox[2].ceil().clamp(x0 as f32 + 1.0, w as f32) as u32;
    let y1 = bbox[3].ceil().clamp(y0 as f32 + 1.0, h as f32) as u32;
    let crop = image::imageops::crop_imm(gray, x0, y0, x1 - x0, y1 - y0).to_image();
    let level = imageproc::contrast::otsu_level(&crop);
    let dark = crop.pixels().filter(|p| p[0] <= level).count();
    Some(dark as f32 / (crop.width() * crop.height()).max(1) as f32)
}

fn median_opt(values: &mut [f32]) -> Option<f32> {
    if values.is_empty() {
        None
    } else {
        Some(median(values))
    }
}

/// Groups recognised lines into paragraphs using blank-line gaps, paragraph
/// indentation and short sentence-ending lines, then classifies display titles
/// (centered / larger font) and their alignment/bold styling.
fn group_paragraphs(
    lines: &[RecognizedLine],
    source_lang: &str,
    image: &DynamicImage,
    _image_width: f32,
) -> Vec<ParagraphBlock> {
    if lines.is_empty() {
        return Vec::new();
    }
    let mut heights: Vec<f32> = lines.iter().map(height).collect();
    let median_height = median(&mut heights);
    let mut lefts: Vec<f32> = lines.iter().map(|l| l.bbox[0]).collect();
    let median_left = median(&mut lefts);
    let mut rights: Vec<f32> = lines.iter().map(|l| l.bbox[2]).collect();
    let median_right = median(&mut rights);
    let mut steps: Vec<f32> = lines
        .windows(2)
        .map(|pair| (pair[1].bbox[1] - pair[0].bbox[1]).max(1.0))
        .collect();
    let median_step = median(&mut steps).max(1.0);

    let mut paragraphs: Vec<Vec<&RecognizedLine>> = Vec::new();
    let mut current: Vec<&RecognizedLine> = Vec::new();
    for line in lines {
        let start_new = if let Some(prev) = current.last() {
            let step = line.bbox[1] - prev.bbox[1];
            let indent = line.bbox[0] - prev.bbox[0];
            let blank_line = step > median_step * 1.45;
            let indented = indent > median_height * 0.4;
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

    let col_left = long_lines_left(lines).unwrap_or(median_left);
    let col_right = long_lines_right(lines).unwrap_or(median_right);
    let col_center = (col_left + col_right) / 2.0;
    let col_width = (col_right - col_left).max(1.0);
    let gray = image.to_luma8();

    struct Draft {
        text: String,
        lines: Vec<RecognizedLine>,
        bbox: [f32; 4],
        line_height: f32,
        title: bool,
        align: String,
    }
    let mut drafts: Vec<Draft> = Vec::with_capacity(paragraphs.len());
    for paragraph in paragraphs {
        let raw = paragraph
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let text = postprocess_page_text(&raw, source_lang);
        if text.trim().is_empty() {
            continue;
        }
        let mut bbox = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for line in &paragraph {
            bbox[0] = bbox[0].min(line.bbox[0]);
            bbox[1] = bbox[1].min(line.bbox[1]);
            bbox[2] = bbox[2].max(line.bbox[2]);
            bbox[3] = bbox[3].max(line.bbox[3]);
        }
        let mut line_heights: Vec<f32> = paragraph.iter().map(|l| height(l)).collect();
        let line_height = median(&mut line_heights);
        let center = (bbox[0] + bbox[2]) / 2.0;
        let width = bbox[2] - bbox[0];
        let centered = (center - col_center).abs() <= col_width * 0.04 && width <= col_width * 0.75;
        let right_aligned = (bbox[2] - col_right).abs() <= col_width * 0.05
            && (bbox[0] - col_left) > col_width * 0.15;
        let short = text.chars().count() <= 120 && paragraph.len() <= 3;
        let large = line_height >= median_height * 1.22 && width <= col_width * 0.75;
        let title = short && (centered || large);
        let align = if centered {
            "center"
        } else if right_aligned {
            "right"
        } else {
            "left"
        };
        drafts.push(Draft {
            text,
            lines: paragraph.into_iter().cloned().collect(),
            bbox,
            line_height,
            title,
            align: align.to_string(),
        });
    }

    // Bold detection compares title ink coverage with body text coverage.
    let mut body_densities: Vec<f32> = drafts
        .iter()
        .filter(|d| !d.title)
        .filter_map(|d| ink_density(&gray, d.bbox))
        .collect();
    let body_density = median_opt(&mut body_densities);
    drafts
        .into_iter()
        .map(|draft| {
            let density = ink_density(&gray, draft.bbox);
            let bold = draft.title
                && match (density, body_density) {
                    (Some(title_density), Some(body)) => title_density > body * 1.12,
                    _ => false,
                };
            let _ = (draft.lines, draft.line_height);
            ParagraphBlock {
                text: draft.text,
                title: draft.title,
                align: draft.align,
                bold,
            }
        })
        .collect()
}

fn long_lines_left(lines: &[RecognizedLine]) -> Option<f32> {
    let mut heights: Vec<f32> = lines.iter().map(height).collect();
    let median_height = median(&mut heights).max(1.0);
    let mut lefts: Vec<f32> = lines
        .iter()
        .filter(|l| l.bbox[2] - l.bbox[0] > median_height * 4.0)
        .map(|l| l.bbox[0])
        .collect();
    median_opt(&mut lefts)
}

fn long_lines_right(lines: &[RecognizedLine]) -> Option<f32> {
    let mut heights: Vec<f32> = lines.iter().map(height).collect();
    let median_height = median(&mut heights).max(1.0);
    let mut rights: Vec<f32> = lines
        .iter()
        .filter(|l| l.bbox[2] - l.bbox[0] > median_height * 4.0)
        .map(|l| l.bbox[2])
        .collect();
    median_opt(&mut rights)
}

pub fn recognize_page(engine: &OcrEngine, image: &DynamicImage, source_lang: &str) -> Result<RecognizedPage, String> {
    let (image_width, image_height) = (image.width() as f32, image.height() as f32);
    let raw_lines = recognize_raw(engine, image)?;
    let page_number = bottom_page_number(&raw_lines, image_height * PAGE_NUMBER_BAND_TOP);
    let lines = filter_to_text_column(raw_lines);
    let lines = remove_page_numbers(lines, image_height);
    let mut lines = merge_same_baseline(lines);
    sort_reading_order(&mut lines);
    let blocks = group_paragraphs(&lines, source_lang, image, image_width);
    Ok(RecognizedPage { blocks, confidence: weighted_confidence(&lines), page_number })
}

/// Reads only the printed page number from the bottom band of an image
/// (used to backfill pages captured before page numbers were stored).
pub fn detect_page_number_only(engine: &OcrEngine, image: &DynamicImage) -> Result<Option<u32>, String> {
    let rgb = image.to_rgb8();
    let (w, h) = rgb.dimensions();
    if w == 0 || h == 0 {
        return Ok(None);
    }
    let start = (h as f32 * PAGE_NUMBER_BAND_TOP).floor() as u32;
    let band_h = h.saturating_sub(start).max(1);
    let crop = image::imageops::crop_imm(&rgb, 0, start.min(h - 1), w, band_h).to_image();
    let longest = w.max(band_h) as f32;
    let scale = (1600.0 / longest).clamp(1.0, 4.0);
    let resized = if scale > 1.01 {
        image::imageops::resize(
            &crop,
            ((w as f32 * scale).round() as u32).max(1),
            ((band_h as f32 * scale).round() as u32).max(1),
            image::imageops::FilterType::Lanczos3,
        )
    } else {
        crop
    };
    let lines = recognize_raw(engine, &DynamicImage::ImageRgb8(resized))?;
    Ok(bottom_page_number(&lines, 0.0))
}

pub fn recognize_cover(engine: &OcrEngine, image: &DynamicImage, source_lang: &str) -> Result<RecognizedCover, String> {
    let lines = merge_same_baseline(recognize_raw(engine, image)?);
    let (title, subtitle) = cover::parse_cover_lines(&lines, source_lang);
    let text = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
    let confidence = weighted_confidence(&lines);
    Ok(RecognizedCover { title, subtitle, text, lines, confidence })
}

fn is_facing_page_pair(left: u32, right: u32) -> bool {
    left >= 2 && left <= MAX_PAGE_NUMBER && left % 2 == 0 && right == left + 1
}

/// Splits a photo of an open book into two pages when the bottom band shows
/// two printed page numbers (one on each half). Returns `None` for a normal
/// single-page photo.
pub fn detect_spread(engine: &OcrEngine, image: &DynamicImage) -> Result<Option<Vec<SpreadCrop>>, String> {
    let rgb = image.to_rgb8();
    let (w, h) = rgb.dimensions();
    if w < 64 || h < 64 {
        return Ok(None);
    }
    let band_top = (h as f32 * PAGE_NUMBER_BAND_TOP).floor() as u32;
    let band_h = h.saturating_sub(band_top).max(1);
    let half = w / 2;
    let left_band = image::imageops::crop_imm(&rgb, 0, band_top, half, band_h).to_image();
    let right_band = image::imageops::crop_imm(&rgb, half, band_top, w - half, band_h).to_image();
    let detect_in_band = |band: image::RgbImage, offset_x: u32| -> Result<Option<(u32, f32)>, String> {
        let (bw, bh) = band.dimensions();
        let longest = bw.max(bh) as f32;
        let scale = if longest < 1280.0 {
            (1280.0 / longest).min(3.0)
        } else {
            1.0
        };
        let (rw, rh) = if scale > 1.01 {
            (
                ((bw as f32 * scale).round() as u32).max(1),
                ((bh as f32 * scale).round() as u32).max(1),
            )
        } else {
            (bw, bh)
        };
        let resized = if scale > 1.01 {
            image::imageops::resize(&band, rw, rh, image::imageops::FilterType::Lanczos3)
        } else {
            band
        };
        let lines = recognize_raw(engine, &DynamicImage::ImageRgb8(resized))?;
        let found = lines
            .iter()
            .filter(|line| line.confidence >= MIN_PAGE_NUMBER_CONFIDENCE)
            .filter_map(|line| {
                parse_page_number(&line.text).map(|number| {
                    let center_x = (line.bbox[0] + line.bbox[2]) / 2.0 / scale as f32 + offset_x as f32;
                    (line.bbox[3], number, center_x)
                })
            })
            .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        Ok(found.map(|(_, number, center_x)| (number, center_x)))
    };

    let Some((left_number, left_x)) = detect_in_band(left_band, 0)? else {
        return Ok(None);
    };
    let Some((right_number, right_x)) = detect_in_band(right_band, half)? else {
        return Ok(None);
    };
    // Western LTR book spreads face an even left page with the next odd page.
    // Requiring this rejects footnotes, years, captions and OCR digit noise
    // that happen to sit in opposite halves of a single-page photo.
    if !is_facing_page_pair(left_number, right_number) {
        return Ok(None);
    }
    if (right_x - left_x) < w as f32 * 0.08 {
        return Ok(None);
    }
    // Folio positions are symmetric about the photo centre only when the
    // pages are laid out evenly (the common case). Reject a strongly
    // asymmetric detection instead of silently clamping the split into text.
    if ((left_x + right_x) - w as f32).abs() > w as f32 * 0.15 {
        return Ok(None);
    }
    let split_x = ((left_x + right_x) / 2.0).round().clamp(16.0, (w - 16) as f32) as u32;
    let left_page = SpreadCrop {
        image: image.crop_imm(0, 0, split_x, h),
        page_number: Some(left_number),
    };
    let right_page = SpreadCrop {
        image: image.crop_imm(split_x, 0, w - split_x, h),
        page_number: Some(right_number),
    };
    Ok(Some(vec![left_page, right_page]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs OCR_PAGE_PATH pointing at a page photo"]
    fn raw_lines_probe() {
        let path = std::env::var("OCR_PAGE_PATH").expect("OCR_PAGE_PATH");
        let image = image::open(&path).expect("image");
        let engine = crate::recognition::engine().expect("engine");
        let lines = recognize_raw(&engine.ocr, &image).expect("raw");
        for (i, l) in lines.iter().enumerate() {
            eprintln!("RAW {i}: bbox={:?} h={:.1} text={:?}", l.bbox, height(l), l.text);
        }
    }

    #[test]
    #[ignore = "needs OCR_SPREAD_PATH pointing at a spread photo"]
    fn spread_probe() {
        let path = std::env::var("OCR_SPREAD_PATH").expect("OCR_SPREAD_PATH");
        let image = image::open(&path).expect("image");
        let engine = crate::recognition::engine().expect("engine");
        match detect_spread(&engine.ocr, &image).unwrap() {
            Some(pages) => eprintln!("SPREAD {} pages {:?}", pages.len(), pages.iter().map(|p| p.page_number).collect::<Vec<_>>()),
            None => eprintln!("SPREAD none"),
        }
    }

    #[test]
    fn single_page_photo_is_not_split_as_a_spread() {
        let image = image::load_from_memory(include_bytes!("../../tests/fixtures/ocr-page.png")).unwrap();
        let engine = crate::recognition::engine().expect("engine");
        assert!(detect_spread(&engine.ocr, &image).unwrap().is_none());
    }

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
    fn facing_page_pairs_reject_footnote_and_year_false_positives() {
        assert!(is_facing_page_pair(16, 17));
        assert!(!is_facing_page_pair(12, 45));
        assert!(!is_facing_page_pair(17, 16));
        assert!(!is_facing_page_pair(2024, 2025));
        assert!(!is_facing_page_pair(1, 2));
    }

    #[test]
    fn parses_page_numbers_with_optional_decoration() {
        assert_eq!(parse_page_number("16"), Some(16));
        assert_eq!(parse_page_number("- 16 -"), Some(16));
        assert_eq!(parse_page_number("Introduction"), None);
        assert_eq!(parse_page_number("0"), None);
    }

    #[test]
    fn removes_bottom_page_numbers_at_center_left_or_right() {
        let line = |text: &str, x0: f32, y0: f32| RecognizedLine {
            text: text.into(),
            bbox: [x0, y0, x0 + 80.0, y0 + 30.0],
            confidence: 100.0,
        };
        let lines = vec![
            line("13", 500.0, 100.0),
            line("12", 40.0, 950.0),
            line("11", 500.0, 950.0),
            line("- 10 -", 900.0, 950.0),
            RecognizedLine { text: "Préventions".into(), bbox: [100.0, 950.0, 300.0, 990.0], confidence: 100.0 },
        ];
        let kept = remove_page_numbers(lines, 1000.0);
        let texts: Vec<&str> = kept.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, vec!["13", "12", "11", "Préventions"]);
    }

    #[test]
    fn does_not_merge_stacked_lines_whose_boxes_overlap() {
        let lines = vec![
            RecognizedLine { text: "L’ethnologie s’encanailla dans d’exotiques et hiérar-".into(), bbox: [1066.0, 201.0, 1863.0, 289.0], confidence: 100.0 },
            RecognizedLine { text: "chiques considérations.".into(), bbox: [1029.0, 245.0, 1390.0, 312.0], confidence: 100.0 },
        ];
        let merged = merge_same_baseline(lines);
        assert_eq!(merged.len(), 2);
    }

    #[test]
    fn short_indented_sentence_is_not_a_title() {
        let image = DynamicImage::new_rgb8(1000, 1000);
        let body1 = RecognizedLine { text: "Les sciences dérapèrent en mensurations et thèses".into(), bbox: [50.0, 300.0, 950.0, 340.0], confidence: 100.0 };
        let body2 = RecognizedLine { text: "fumistes.".into(), bbox: [50.0, 345.0, 200.0, 385.0], confidence: 100.0 };
        let short = RecognizedLine { text: "Les théories économiques prirent du large.".into(), bbox: [120.0, 390.0, 780.0, 430.0], confidence: 100.0 };
        let blocks = group_paragraphs(&[body1, body2, short], "fr", &image, 1000.0);
        assert!(blocks.iter().all(|block| !block.title), "{blocks:?}");
    }

    #[test]
    fn classifies_centered_large_title_and_leaves_body_alone() {
        let image = DynamicImage::new_rgb8(1000, 1000);
        let title = RecognizedLine { text: "Introduction".into(), bbox: [380.0, 100.0, 620.0, 160.0], confidence: 100.0 };
        let body1 = RecognizedLine { text: "La France se dit nation civique.".into(), bbox: [50.0, 320.0, 950.0, 360.0], confidence: 100.0 };
        let body2 = RecognizedLine { text: "Elle a raison.".into(), bbox: [50.0, 370.0, 950.0, 410.0], confidence: 100.0 };
        let blocks = group_paragraphs(&[title, body1, body2], "fr", &image, 1000.0);
        assert_eq!(blocks.len(), 2);
        assert!(blocks[0].title);
        assert_eq!(blocks[0].align, "center");
        assert_eq!(blocks[0].text, "Introduction");
        assert!(!blocks[1].title);
        assert_eq!(blocks[1].align, "left");
    }


}
