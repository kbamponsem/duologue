use crate::model::{Chapter, Paragraph};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PdfError {
    #[error("could not read pdf: {0}")]
    Extract(String),
    #[error("pdf has no text layer (scanned pdf?). Render its pages to images and import them for OCR.")]
    NoTextLayer,
}

/// Extracts text from a PDF's text layer, one chapter per page.
///
/// Scanned PDFs have no text layer; the pipeline rejects them with
/// `NoTextLayer` instead of silently producing an empty book.
pub fn parse_pdf(bytes: &[u8]) -> Result<Vec<Chapter>, PdfError> {
    let pages = pdf_extract::extract_text_from_mem_by_pages(bytes)
        .map_err(|e| PdfError::Extract(e.to_string()))?;

    let mut chapters = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        let paragraphs = split_page_into_paragraphs(page);
        if paragraphs.is_empty() {
            continue;
        }
        chapters.push(Chapter {
            id: String::new(),
            title: Some(format!("Page {}", index + 1)),
            thumbnail_data_url: None,
            page_number: None,
            page_number_checked: false,
            paragraphs: paragraphs
                .into_iter()
                .map(|text| Paragraph {
                    id: String::new(),
                    text,
                    heading: false,
                    ..Default::default()
})
                .collect(),
        });
    }

    if chapters.is_empty() {
        return Err(PdfError::NoTextLayer);
    }
    Ok(chapters)
}

/// PDF text extraction wraps lines inside a paragraph. If the page separates
/// paragraphs with blank lines we join wrapped lines (undoing end-of-line
/// hyphenation); otherwise every non-empty line is treated as a paragraph.
fn split_page_into_paragraphs(page: &str) -> Vec<String> {
    let page = page.replace('\r', "");
    let has_blank_lines = page.contains("\n\n");

    let join_lines = |lines: &[&str]| -> String {
        let mut out = String::new();
        for line in lines {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if out.is_empty() {
                out.push_str(line);
            } else if let Some(stem) = out.strip_suffix('-') {
                // Keep a hyphen that is part of a compound ("self-") only when
                // the next line does not look like a continuation; simple
                // rule: join without hyphen.
                let _ = stem;
                out.pop();
                out.push_str(line);
            } else {
                out.push(' ');
                out.push_str(line);
            }
        }
        out
    };

    let mut paragraphs = Vec::new();
    if has_blank_lines {
        for block in page.split("\n\n") {
            let lines: Vec<&str> = block.lines().collect();
            let text = join_lines(&lines);
            if !text.is_empty() {
                paragraphs.push(text);
            }
        }
    } else {
        for line in page.lines() {
            let text = join_lines(&[line]);
            if !text.is_empty() {
                paragraphs.push(text);
            }
        }
    }
    paragraphs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_wrapped_lines_and_dehyphenates() {
        let page = "The quick brown fox\njumps over the lazy\ndog.\n\nA second para-\ngraph follows.";
        let paras = split_page_into_paragraphs(page);
        assert_eq!(
            paras,
            vec![
                "The quick brown fox jumps over the lazy dog.",
                "A second paragraph follows."
            ]
        );
    }

    #[test]
    fn falls_back_to_one_paragraph_per_line() {
        let page = "Title line\nFirst paragraph\nSecond paragraph";
        let paras = split_page_into_paragraphs(page);
        assert_eq!(paras, vec!["Title line", "First paragraph", "Second paragraph"]);
    }

    #[test]
    fn rejects_bytes_that_are_not_a_pdf() {
        assert!(parse_pdf(b"not a pdf").is_err());
    }
}
