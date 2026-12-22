pub mod epub;
pub mod image;
pub mod pdf;

use crate::model::{build_book, normalize_ws, Book, Chapter, Paragraph, SourceFormat};
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum IngestError {
    #[error("unsupported file type: {0}. Supported: .epub, .pdf, .txt, .md, .png, .jpg, .jpeg, .webp, .tif, .tiff, .bmp")]
    UnsupportedFormat(String),
    #[error("invalid or empty file name")]
    InvalidFileName,
    #[error("epub error: {0}")]
    Epub(#[from] epub::EpubError),
    #[error("pdf error: {0}")]
    Pdf(#[from] pdf::PdfError),
    #[error("ocr error: {0}")]
    Ocr(#[from] image::OcrError),
}

fn file_stem(file_name: &str) -> String {
    Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.replace(['_', '-'], " "))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Untitled".to_string())
}

fn extension(file_name: &str) -> String {
    Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default()
}

/// Sniffs the real format first (so a mislabeled file still works), falling
/// back to the file extension.
fn detect_format(file_name: &str, bytes: &[u8]) -> Option<SourceFormat> {
    if bytes.starts_with(b"%PDF-") {
        return Some(SourceFormat::Pdf);
    }
    if bytes.starts_with(b"PK\x03\x04") && extension(file_name) == "epub" {
        return Some(SourceFormat::Epub);
    }
    match extension(file_name).as_str() {
        "epub" => Some(SourceFormat::Epub),
        "pdf" => Some(SourceFormat::Pdf),
        "txt" | "text" | "md" | "markdown" => Some(SourceFormat::Text),
        "png" | "jpg" | "jpeg" | "webp" | "tif" | "tiff" | "bmp" | "heic" => Some(SourceFormat::Image),
        _ => None,
    }
}

/// Ingest any supported source into the normalized `Book` model.
///
/// * EPUB  -> spine documents become chapters, block elements become paragraphs
/// * PDF   -> one chapter per page (text layer only)
/// * Image -> OCR (PP-OCRv5 in `ocr::ppocr`), one chapter per page
/// * Text  -> `#` headings become chapters, blank lines split paragraphs
pub fn ingest_bytes(
    file_name: &str,
    bytes: &[u8],
    source_lang: &str,
) -> Result<Book, IngestError> {
    let file_name = file_name.trim();
    if file_name.is_empty() {
        return Err(IngestError::InvalidFileName);
    }
    let format = detect_format(file_name, bytes)
        .ok_or_else(|| IngestError::UnsupportedFormat(file_name.to_string()))?;
    let stem = file_stem(file_name);

    match format {
        SourceFormat::Epub => {
            let epub::ParsedEpub { title, author, chapters, cover } = epub::parse_epub(bytes)?;
            let title = title.unwrap_or(stem);
            let mut book = build_book(&title, author, SourceFormat::Epub, source_lang, chapters, bytes);
            book.cover_data_url = cover.map(|c| c.to_data_url());
            Ok(book)
        }
        SourceFormat::Pdf => {
            let chapters = pdf::parse_pdf(bytes)?;
            Ok(build_book(&stem, None, SourceFormat::Pdf, source_lang, chapters, bytes))
        }
        SourceFormat::Image => {
            let chapters = image::ocr_image(file_name, bytes, source_lang)?;
            Ok(build_book(&stem, None, SourceFormat::Image, source_lang, chapters, bytes))
        }
        SourceFormat::Text => {
            let text = String::from_utf8_lossy(bytes);
            let chapters = parse_text(&text);
            if chapters.is_empty() {
                return Err(IngestError::UnsupportedFormat(
                    "text file contains no text".into(),
                ));
            }
            Ok(build_book(&stem, None, SourceFormat::Text, source_lang, chapters, bytes))
        }
    }
}

/// Builds an image book from structured OCR paragraphs (title/layout metadata
/// preserved from the device OCR).
pub fn ingest_ocr_blocks(
    file_name: &str,
    blocks: Vec<crate::ocr::OcrBlock>,
    source_lang: &str,
) -> Result<Book, IngestError> {
    let paragraphs: Vec<Paragraph> = blocks
        .into_iter()
        .map(crate::ocr::paragraph_from_block)
        .filter(|p| !p.text.trim().is_empty())
        .collect();
    if paragraphs.is_empty() {
        return Err(IngestError::Ocr(image::OcrError::Empty));
    }
    let title = file_stem(file_name);
    let chapter = Chapter {
        id: String::new(),
        title: Some("Page 1".into()),
        thumbnail_data_url: None,
        page_number: None,
        page_number_checked: false,
        paragraphs,
        ..Default::default()
};
    Ok(build_book(&title, None, SourceFormat::Image, source_lang, vec![chapter], file_name.as_bytes()))
}

/// Builds an image book from text that was already recognised on the device
/// (the frontend runs OCR with the book language model). `text` is split into
/// paragraphs the same way the built-in engine's output is.
pub fn ingest_ocr_text(
    file_name: &str,
    text: &str,
    source_lang: &str,
) -> Result<Book, IngestError> {
    let paragraphs = image::paragraphs_from_ocr(text);
    if paragraphs.is_empty() {
        return Err(IngestError::Ocr(image::OcrError::Empty));
    }
    let title = file_stem(file_name);
    let chapter = Chapter {
        id: String::new(),
        title: Some("Page 1".into()),
        thumbnail_data_url: None,
        page_number: None,
        page_number_checked: false,
        paragraphs: paragraphs
            .into_iter()
            .map(|text| Paragraph { id: String::new(), text, heading: false,
                ..Default::default()
})
            .collect(),
    };
    let bytes = text.as_bytes();
    Ok(build_book(&title, None, SourceFormat::Image, source_lang, vec![chapter], bytes))
}

/// Parses plain text / Markdown: lines starting with `#` start a chapter,
/// blank lines split paragraphs, soft-wrapped lines are joined.
pub fn parse_text(text: &str) -> Vec<Chapter> {
    let mut chapters: Vec<Chapter> = Vec::new();
    let mut current_title: Option<String> = None;
    let mut paragraphs: Vec<Paragraph> = Vec::new();
    let mut buffer: Vec<String> = Vec::new();

    let flush = |buffer: &mut Vec<String>, paragraphs: &mut Vec<Paragraph>| {
        if buffer.is_empty() {
            return;
        }
        let text = normalize_ws(&buffer.join(" "));
        buffer.clear();
        if !text.is_empty() {
            paragraphs.push(Paragraph {
                id: String::new(),
                text,
                heading: false,
                ..Default::default()
});
        }
    };

    for raw_line in text.replace('\r', "").lines() {
        let trimmed = raw_line.trim();
        if let Some(heading) = trimmed.strip_prefix('#') {
            flush(&mut buffer, &mut paragraphs);
            if !paragraphs.is_empty() || current_title.is_some() {
                chapters.push(Chapter {
                    id: String::new(),
                    title: current_title.take(),
                    thumbnail_data_url: None,
                    page_number: None,
                    page_number_checked: false,
                    paragraphs: std::mem::take(&mut paragraphs),
                    ..Default::default()
});
            }
            let heading = normalize_ws(heading.trim_start_matches('#'));
            current_title = Some(heading.clone());
            if !heading.is_empty() {
                // Keep the heading as a translatable paragraph too.
                paragraphs.push(Paragraph {
                    id: String::new(),
                    text: heading,
                    heading: true,
                    ..Default::default()
});
            }
        } else if trimmed.is_empty() {
            flush(&mut buffer, &mut paragraphs);
        } else {
            buffer.push(trimmed.to_string());
        }
    }
    flush(&mut buffer, &mut paragraphs);
    if !paragraphs.is_empty() || current_title.is_some() {
        chapters.push(Chapter {
            id: String::new(),
            title: current_title,
            thumbnail_data_url: None,
            page_number: None,
            page_number_checked: false,
            paragraphs,
            ..Default::default()
});
    }
    chapters.retain(|c| !c.paragraphs.is_empty());
    chapters
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_markdown_chapters() {
        let chapters = parse_text("# Chapitre 1\n\nBonjour le monde.\n\n## Section\n\nUn autre paragraphe\nsur deux lignes.");
        assert_eq!(chapters.len(), 2);
        assert_eq!(chapters[0].title.as_deref(), Some("Chapitre 1"));
        assert_eq!(chapters[0].paragraphs.len(), 2);
        assert!(chapters[0].paragraphs[0].heading);
        assert_eq!(chapters[0].paragraphs[1].text, "Bonjour le monde.");
        assert_eq!(chapters[1].paragraphs.last().unwrap().text, "Un autre paragraphe sur deux lignes.");
    }

    #[test]
    fn ingests_plain_text_with_ids() {
        let book = ingest_bytes("notes.txt", b"Hello world.\n\nSecond paragraph.", "en").unwrap();
        assert_eq!(book.title, "notes");
        assert_eq!(book.paragraph_count(), 2);
        assert_eq!(book.chapters[0].paragraphs[0].id, "p-000001");
    }

    #[test]
    fn rejects_unknown_extensions() {
        let err = ingest_bytes("archive.zip", b"garbage", "en").unwrap_err();
        assert!(matches!(err, IngestError::UnsupportedFormat(_)));
    }
}
