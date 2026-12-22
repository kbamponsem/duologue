use crate::model::{normalize_ws, Chapter, Paragraph};
use std::collections::HashMap;
use std::sync::OnceLock;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum OcrError {
    #[error("no text was recognised in the image")]
    Empty,
    #[error("the image could not be read: {0}")]
    Image(String),
    #[error("text recognition failed: {0}")]
    Engine(String),
}

/// Text recognition uses the pure-Rust `ocrs` engine (RTen runtime) with the
/// ONNX models published by the ocrs project, bundled below so it works
/// offline on desktop, Android and iOS without spawning a process.
static DETECTION_MODEL: &[u8] = include_bytes!("../../resources/ocr/text-detection.onnx");
static RECOGNITION_MODEL: &[u8] = include_bytes!("../../resources/ocr/text-recognition.onnx");
static ENGINE: OnceLock<Result<ocrs::OcrEngine, String>> = OnceLock::new();

/// Compact French accent-restoration table (skeleton -> accented word), built
/// by `scripts/build-french-lexicon.py`. The OCR model only knows an ASCII
/// alphabet and writes "?" where an accented letter was (for example
/// "r?veillait" for "réveillait"); this table puts the accents back.
static FRENCH_LEXICON: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
const FRENCH_ACCENT_DATA: &str = include_str!("../../resources/ocr/french-accented.txt");

fn french_lexicon() -> &'static HashMap<&'static str, &'static str> {
    FRENCH_LEXICON.get_or_init(|| {
        FRENCH_ACCENT_DATA
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .collect()
    })
}

fn apply_case(original: &str, restored: &str) -> String {
    let letters = original.chars().filter(|c| c.is_alphabetic());
    let letter_count = letters.clone().count();
    let all_upper = letter_count > 1 && letters.clone().all(|c| c.is_uppercase());
    let first_upper = letters.clone().next().map(|c| c.is_uppercase()).unwrap_or(false);
    let mut out = String::with_capacity(restored.len());
    for (index, ch) in restored.chars().enumerate() {
        if index == 0 && first_upper {
            out.extend(ch.to_uppercase());
        } else {
            out.push(ch);
        }
    }
    if all_upper {
        out.to_uppercase()
    } else {
        out
    }
}

fn restore_token(token: &str) -> String {
    // Only words that mix letters with '?' placeholders are candidates; a
    // standalone "?" is a question mark and must stay untouched.
    if !token.contains('?') || !token.chars().any(|c| c.is_alphabetic()) {
        return token.to_string();
    }
    let lower = token.to_lowercase();
    match french_lexicon().get(lower.as_str()) {
        Some(restored) => apply_case(token, restored),
        None => token.to_string(),
    }
}

/// Restores accented French letters that the OCR engine represented as `?`
/// inside words ("p?le" -> "pâle"). Standalone question marks and unknown
/// placeholders are left untouched.
pub fn restore_french_accents(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut token = String::new();
    for ch in text.chars() {
        if ch.is_alphabetic() || ch == '?' {
            token.push(ch);
        } else {
            if !token.is_empty() {
                out.push_str(&restore_token(&token));
                token.clear();
            }
            out.push(ch);
        }
    }
    if !token.is_empty() {
        out.push_str(&restore_token(&token));
    }
    out
}

/// Longest side of the image handed to the OCR model. Phone photos are much
/// larger; downscaling keeps memory and latency reasonable without hurting
/// legibility for body text.
const MAX_IMAGE_SIDE: u32 = 2000;

fn engine() -> Result<&'static ocrs::OcrEngine, OcrError> {
    let result = ENGINE.get_or_init(|| {
        let detection = rten::Model::load_static_slice(DETECTION_MODEL).map_err(|e| e.to_string())?;
        let recognition = rten::Model::load_static_slice(RECOGNITION_MODEL).map_err(|e| e.to_string())?;
        let params = ocrs::OcrEngineParams {
            detection_model: Some(detection),
            recognition_model: Some(recognition),
            ..Default::default()
        };
        ocrs::OcrEngine::new(params).map_err(|e| e.to_string())
    });
    result.as_ref().map_err(|e| OcrError::Engine(e.clone()))
}

/// Runs text recognition on encoded image bytes (JPEG, PNG, WebP, BMP, TIFF)
/// and returns paragraphs.
pub fn recognize_paragraphs(image_bytes: &[u8]) -> Result<Vec<String>, OcrError> {
    let mut decoded = image::load_from_memory(image_bytes).map_err(|e| OcrError::Image(e.to_string()))?;
    let (width, height) = (decoded.width(), decoded.height());
    if width == 0 || height == 0 {
        return Err(OcrError::Image("the image has no pixels".into()));
    }
    let longest = width.max(height);
    if longest > MAX_IMAGE_SIDE {
        let scale = MAX_IMAGE_SIDE as f32 / longest as f32;
        let new_width = ((width as f32 * scale).round() as u32).max(1);
        let new_height = ((height as f32 * scale).round() as u32).max(1);
        decoded = decoded.resize(new_width, new_height, image::imageops::FilterType::Triangle);
    }
    let rgb = decoded.to_rgb8();
    let (width, height) = (rgb.width(), rgb.height());
    let source = ocrs::ImageSource::from_bytes(rgb.as_raw(), (width, height))
        .map_err(|e| OcrError::Engine(e.to_string()))?;
    let engine = engine()?;
    let input = engine
        .prepare_input(source)
        .map_err(|e| OcrError::Engine(e.to_string()))?;
    let text = engine
        .get_text(&input)
        .map_err(|e| OcrError::Engine(e.to_string()))?;
    let restored = restore_french_accents(&text);
    let paragraphs = paragraphs_from_ocr(&restored);
    if paragraphs.is_empty() {
        return Err(OcrError::Empty);
    }
    Ok(paragraphs)
}

/// Splits cover OCR text into a title and an optional subtitle. The cover is
/// laid out as one or more text blocks separated by blank lines: the first
/// block is the title (its lines joined, e.g. "La" + "Montagne" -> "La
/// Montagne") and the remaining blocks form the subtitle.
pub fn split_cover_title(text: &str) -> (String, Option<String>) {
    let mut blocks: Vec<String> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    for raw_line in text.replace('\r', "").lines() {
        let line = normalize_ws(raw_line);
        if line.is_empty() {
            if !current.is_empty() {
                blocks.push(current.join(" "));
                current.clear();
            }
        } else if line.chars().filter(|c| c.is_alphanumeric()).count() >= 2 {
            current.push(line);
        }
    }
    if !current.is_empty() {
        blocks.push(current.join(" "));
    }
    let mut blocks = blocks.into_iter().filter(|b| b.chars().filter(|c| c.is_alphanumeric()).count() >= 3);
    let title = blocks
        .next()
        .map(|t| t.chars().take(100).collect::<String>())
        .unwrap_or_default();
    let rest: Vec<String> = blocks.collect();
    let subtitle = if rest.is_empty() {
        None
    } else {
        Some(rest.join(" ").chars().take(160).collect())
    };
    (title, subtitle)
}

/// Groups recognised OCR lines into paragraphs.
///
/// The recogniser returns one line per detected text line. A new paragraph
/// starts after a line that closes a sentence and is long enough to be a real
/// line of text, followed by a line that begins with a capital letter.
pub fn paragraphs_from_ocr(text: &str) -> Vec<String> {
    let mut paragraphs: Vec<String> = Vec::new();
    let mut current = String::new();
    for raw_line in text.replace('\r', "").lines() {
        let line = normalize_ws(raw_line);
        if line.is_empty() {
            if !current.is_empty() {
                paragraphs.push(std::mem::take(&mut current));
            }
            continue;
        }
        if current.is_empty() {
            current = line;
            continue;
        }
        let closes_sentence = current
            .chars()
            .last()
            .map(|c| matches!(c, '.' | '!' | '?' | '»' | '"' | '”'))
            .unwrap_or(false);
        let starts_sentence = line
            .chars()
            .next()
            .map(|c| c.is_uppercase())
            .unwrap_or(false);
        if closes_sentence && starts_sentence && current.chars().count() >= 45 {
            paragraphs.push(std::mem::take(&mut current));
            current = line;
        } else {
            current.push(' ');
            current.push_str(&line);
        }
    }
    if !current.is_empty() {
        paragraphs.push(current);
    }
    paragraphs
}

/// Recognises one image as one page. `file_name` and `source_lang` are kept
/// for API stability; the engine handles every supported script internally.
pub fn ocr_image(
    _file_name: &str,
    bytes: &[u8],
    _source_lang: &str,
) -> Result<Vec<Chapter>, OcrError> {
    let paragraphs = recognize_paragraphs(bytes)?;
    Ok(vec![Chapter {
        id: String::new(),
        title: Some("Page 1".into()),
        paragraphs: paragraphs
            .into_iter()
            .map(|text| Paragraph {
                id: String::new(),
                text,
                heading: false,
            })
            .collect(),
    }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_lines_into_paragraphs() {
        let text = "La montagne se réveillait lentement sous un ciel encore pâle.\nLe guide s'arrêta pour montrer un aigle.\nPersonne ne parla pendant un long moment.\n\nQuand ils atteignirent le sommet, le soleil perça les nuages.";
        let paragraphs = paragraphs_from_ocr(text);
        assert_eq!(paragraphs.len(), 3);
        assert!(paragraphs[0].starts_with("La montagne"));
        assert!(paragraphs[1].contains("Le guide"));
        assert!(paragraphs[2].starts_with("Quand ils"));
    }

    #[test]
    fn ocr_reads_text_from_an_image() {
        // Fixture generated from a plain text page (see README "Tests").
        let bytes = include_bytes!("../../tests/fixtures/ocr-page.png");
        let paragraphs = recognize_paragraphs(bytes).expect("ocr should read the fixture page");
        let joined = paragraphs.join(" ").to_lowercase();
        assert!(joined.contains("montagne"), "unexpected OCR output: {joined}");
        assert!(joined.contains("guide"), "unexpected OCR output: {joined}");
        assert!(joined.contains("vall"), "unexpected OCR output: {joined}");
        // Accents are restored after OCR: "r?veillait" -> "réveillait", "p?le" -> "pâle".
        assert!(joined.contains("réveillait"), "accents were not restored: {joined}");
        assert!(joined.contains("pâle"), "accents were not restored: {joined}");
        assert!(paragraphs.len() >= 2, "expected the page to be split into paragraphs: {paragraphs:?}");
    }

    #[test]
    fn splits_cover_text_into_title_and_subtitle() {
        let (title, subtitle) = split_cover_title("La\nMontagne\n\nCarnet de voyage\n\n");
        assert_eq!(title, "La Montagne");
        assert_eq!(subtitle.as_deref(), Some("Carnet de voyage"));
        let (title, subtitle) = split_cover_title("Les Misérables\n");
        assert_eq!(title, "Les Misérables");
        assert_eq!(subtitle, None);
        let (title, subtitle) = split_cover_title("  \n\n");
        assert_eq!(title, "");
        assert_eq!(subtitle, None);
    }

    #[test]
    fn restores_french_accents_in_ocr_text() {
        let restored = restore_french_accents(
            "La montagne se r?veillait sous un ciel encore p?le. Le guide s'arr?ta devant des ch?vres qui ont per?a le pont. Ils racont?rent l'histoire.",
        );
        assert!(restored.contains("réveillait"), "{restored}");
        assert!(restored.contains("pâle"), "{restored}");
        assert!(restored.contains("arrêta"), "{restored}");
        assert!(restored.contains("chèvres"), "{restored}");
        assert!(restored.contains("perça"), "{restored}");
        assert!(restored.contains("racontèrent"), "{restored}");
        // Real question marks, capitalisation and unknown placeholders are preserved.
        assert_eq!(restore_french_accents("Pourquoi ?"), "Pourquoi ?");
        assert_eq!(restore_french_accents("L'?glise est ouverte."), "L'église est ouverte.");
        assert_eq!(restore_french_accents("P?le et ?cole."), "Pâle et école.");
        assert_eq!(restore_french_accents("Un mot x?yz reste."), "Un mot x?yz reste.");
    }
}
