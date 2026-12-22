use crate::model::{normalize_ws, Chapter};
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

/// Recognises text on encoded image bytes (JPEG, PNG, WebP, BMP, TIFF) with
/// PP-OCRv5 and returns paragraphs.
pub fn recognize_blocks(image_bytes: &[u8], source_lang: &str) -> Result<Vec<crate::ocr::OcrBlock>, OcrError> {
    let decoded = image::load_from_memory(image_bytes).map_err(|e| OcrError::Image(e.to_string()))?;
    if decoded.width() == 0 || decoded.height() == 0 {
        return Err(OcrError::Image("the image has no pixels".into()));
    }
    let blocks = crate::ocr::recognize_blocks(&decoded, source_lang).map_err(OcrError::Engine)?;
    if blocks.is_empty() {
        return Err(OcrError::Empty);
    }
    Ok(blocks)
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
    source_lang: &str,
) -> Result<Vec<Chapter>, OcrError> {
    let blocks = recognize_blocks(bytes, source_lang)?;
    Ok(vec![Chapter {
        id: String::new(),
        title: Some("Page 1".into()),
        thumbnail_data_url: None,
        page_number: None,
        page_number_checked: false,
        paragraphs: blocks.into_iter().map(crate::ocr::paragraph_from_block).collect(),
        ..Default::default()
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
        let blocks = recognize_blocks(bytes, "fr").expect("ocr should read the fixture page");
        let paragraphs: Vec<String> = blocks.into_iter().map(|block| block.text).collect();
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

}
