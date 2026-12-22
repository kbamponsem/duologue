use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_SOURCE_LANG: &str = "en";

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Short stable content hash used for translation-memory keys and book ids.
pub fn hash_text(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(16);
    for byte in digest.iter().take(8) {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SourceFormat {
    Epub,
    Pdf,
    Image,
    Text,
}

/// Display alignment captured from the source page for title elements.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ParagraphAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

impl ParagraphAlign {
    pub fn from_name(value: &str) -> Self {
        match value.to_ascii_lowercase().as_str() {
            "center" => Self::Center,
            "right" => Self::Right,
            "justify" => Self::Justify,
            _ => Self::Left,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Paragraph {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub heading: bool,
    /// Title element: rendered as a heading/title and skipped by translation.
    #[serde(default)]
    pub title: bool,
    /// Alignment captured from OCR/layout; `Left` for ordinary prose.
    #[serde(default, skip_serializing_if = "is_left")]
    pub align: ParagraphAlign,
    /// Bold styling captured from the source page title.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bold: bool,
}

fn is_left(align: &ParagraphAlign) -> bool {
    matches!(align, ParagraphAlign::Left)
}

impl Paragraph {
    /// Titles/headings are display-only elements that the translator skips.
    pub fn is_title(&self) -> bool {
        self.title || self.heading
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Chapter {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    /// Small JPEG thumbnail of a captured page photo (data URL).
    #[serde(default)]
    pub thumbnail_data_url: Option<String>,
    /// Printed page number read from the bottom of a captured page photo.
    /// Used to keep pages in book order when pages are removed/re-added.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_number: Option<u32>,
    /// True once page-number detection was attempted (avoids re-OCRing a page
    /// without a number on every later capture).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub page_number_checked: bool,
    pub paragraphs: Vec<Paragraph>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Book {
    pub id: String,
    pub title: String,
    /// Subtitle, shown after the title and used in the exported EPUB title.
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    pub source_format: SourceFormat,
    #[serde(default = "default_source_lang")]
    pub source_lang: String,
    /// Translation pair chosen for this book (per file, not global).
    #[serde(default)]
    pub target_lang: Option<String>,
    pub created_at: u64,
    pub chapters: Vec<Chapter>,
    /// Data URL of the EPUB cover image, when the source provides one.
    #[serde(default)]
    pub cover_data_url: Option<String>,
    /// False while a physical-copy capture can still receive pages.
    #[serde(default)]
    pub capture_complete: bool,
}

fn default_source_lang() -> String {
    DEFAULT_SOURCE_LANG.to_string()
}

impl Book {
    /// Assigns stable, sequential ids (`ch-001`, `p-000001`, ...) to chapters and
    /// paragraphs. Ids are derived from document order, so they stay the same
    /// across re-imports of the same file.
    pub fn assign_ids(chapters: &mut [Chapter]) {
        let mut p = 0usize;
        for (ci, chapter) in chapters.iter_mut().enumerate() {
            chapter.id = format!("ch-{:03}", ci + 1);
            for paragraph in &mut chapter.paragraphs {
                p += 1;
                paragraph.id = format!("p-{p:06}");
            }
        }
    }

    pub fn paragraph_count(&self) -> usize {
        self.chapters.iter().map(|c| c.paragraphs.len()).sum()
    }

    pub fn word_count(&self) -> usize {
        self.chapters
            .iter()
            .flat_map(|c| c.paragraphs.iter())
            .map(|p| p.text.split_whitespace().count())
            .sum()
    }

    pub fn find_paragraph(&self, paragraph_id: &str) -> Option<&Paragraph> {
        self.chapters
            .iter()
            .flat_map(|c| c.paragraphs.iter())
            .find(|p| p.id == paragraph_id)
    }

    pub fn chapter_of_paragraph(&self, paragraph_id: &str) -> Option<&Chapter> {
        self.chapters
            .iter()
            .find(|c| c.paragraphs.iter().any(|p| p.id == paragraph_id))
    }
}

/// Builds a `Book` from loose chapters: drops empty paragraphs/chapters,
/// assigns ids and derives the book id from the source payload.
pub fn build_book(
    title: &str,
    author: Option<String>,
    source_format: SourceFormat,
    source_lang: &str,
    mut chapters: Vec<Chapter>,
    source_bytes: &[u8],
) -> Book {
    chapters.retain_mut(|c| {
        c.paragraphs.retain(|p| !p.text.trim().is_empty());
        !c.paragraphs.is_empty()
    });
    Book::assign_ids(&mut chapters);
    Book {
        id: hash_text(&format!(
            "{}:{}",
            source_format_label(source_format),
            hash_text(&String::from_utf8_lossy(source_bytes))
        )),
        title: title.trim().to_string(),
        subtitle: None,
        author,
        source_format,
        source_lang: source_lang.to_string(),
        target_lang: None,
        created_at: now_secs(),
        chapters,
        cover_data_url: None,
        capture_complete: false,
    }
}

pub fn source_format_label(f: SourceFormat) -> &'static str {
    match f {
        SourceFormat::Epub => "epub",
        SourceFormat::Pdf => "pdf",
        SourceFormat::Image => "image",
        SourceFormat::Text => "text",
    }
}

/// Collapses runs of whitespace into single spaces and trims.
pub fn normalize_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_stable_and_short() {
        assert_eq!(hash_text("hello"), hash_text("hello"));
        assert_ne!(hash_text("hello"), hash_text("bonjour"));
        assert_eq!(hash_text("hello").len(), 16);
    }

    #[test]
    fn ids_are_sequential_and_stable() {
        let mut chapters = vec![
            Chapter {
                id: String::new(),
                title: Some("One".into()),
                thumbnail_data_url: None,
                page_number: None,
                page_number_checked: false,
                paragraphs: vec![
                    Paragraph { id: String::new(), text: "A".into(), heading: false,
                        ..Default::default()
},
                    Paragraph { id: String::new(), text: "B".into(), heading: false,
                        ..Default::default()
},
                ],
            },
            Chapter {
                id: String::new(),
                title: None,
                thumbnail_data_url: None,
                page_number: None,
                page_number_checked: false,
                paragraphs: vec![Paragraph { id: String::new(), text: "C".into(), heading: false,
                    ..Default::default()
}],
            },
        ];
        Book::assign_ids(&mut chapters);
        assert_eq!(chapters[0].id, "ch-001");
        assert_eq!(chapters[1].id, "ch-002");
        assert_eq!(chapters[0].paragraphs[1].id, "p-000002");
        assert_eq!(chapters[1].paragraphs[0].id, "p-000003");
    }
}
