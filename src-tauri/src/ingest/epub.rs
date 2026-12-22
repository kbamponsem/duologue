use crate::model::{normalize_ws, Chapter, Paragraph};
use roxmltree::{Document, ParsingOptions};
use std::collections::HashMap;
use std::io::{Cursor, Read};
use thiserror::Error;
use zip::ZipArchive;

#[derive(Debug, Error)]
pub enum EpubError {
    #[error("invalid epub archive: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid epub xml: {0}")]
    Xml(#[from] roxmltree::Error),
    #[error("epub is missing {0}")]
    Missing(&'static str),
    #[error("epub contains no readable text")]
    Empty,
}

pub struct CoverImage {
    pub mime: String,
    pub bytes: Vec<u8>,
}

impl CoverImage {
    pub fn to_data_url(&self) -> String {
        use base64::Engine as _;
        format!(
            "data:{};base64,{}",
            self.mime,
            base64::engine::general_purpose::STANDARD.encode(&self.bytes)
        )
    }
}

pub struct ParsedEpub {
    pub title: Option<String>,
    pub author: Option<String>,
    pub chapters: Vec<Chapter>,
    /// Cover image declared in the OPF (`properties="cover-image"` or
    /// `<meta name="cover">`), when present and reasonably sized.
    pub cover: Option<CoverImage>,
}

fn mime_from_name(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".png") {
        "image/png".into()
    } else if lower.ends_with(".gif") {
        "image/gif".into()
    } else if lower.ends_with(".svg") {
        "image/svg+xml".into()
    } else if lower.ends_with(".webp") {
        "image/webp".into()
    } else {
        "image/jpeg".into()
    }
}

const BLOCK_TAGS: &[&str] = &["p", "h1", "h2", "h3", "h4", "h5", "h6", "li", "blockquote"];

fn parse_xml(text: &str) -> Result<Document<'_>, roxmltree::Error> {
    Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
}

fn read_entry(archive: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<String, EpubError> {
    let mut file = archive.by_name(name)?;
    let mut out = String::new();
    file.read_to_string(&mut out)?;
    Ok(out)
}

/// Resolves an OPF-relative href against the directory of the OPF file.
fn resolve_href(base_dir: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or(href);
    let href = percent_decode(href);
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for segment in href.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(value) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn is_block(tag: &str) -> bool {
    BLOCK_TAGS.contains(&tag)
}

fn element_text(node: roxmltree::Node<'_, '_>) -> String {
    let mut raw = String::new();
    for descendant in node.descendants() {
        if descendant.is_text() {
            if let Some(t) = descendant.text() {
                raw.push_str(t);
                raw.push(' ');
            }
        }
    }
    normalize_ws(&raw)
}

fn extract_blocks(doc: &Document<'_>) -> Vec<(bool, String)> {
    let mut blocks = Vec::new();
    for node in doc.descendants().filter(|n| n.is_element()) {
        let tag = node.tag_name().name().to_ascii_lowercase();
        if !is_block(&tag) {
            continue;
        }
        // Nested block tags are handled by their innermost element, so text in
        // `<blockquote><p>..</p></blockquote>` is not duplicated.
        let has_block_descendant = node
            .descendants()
            .skip(1)
            .any(|d| d.is_element() && is_block(&d.tag_name().name().to_ascii_lowercase()));
        if has_block_descendant {
            continue;
        }
        let text = element_text(node);
        if text.is_empty() {
            continue;
        }
        blocks.push((tag.starts_with('h'), text));
    }
    blocks
}

/// Parses an EPUB (EPUB 2 or 3) into chapters. Each spine document becomes a
/// chapter; headings are kept as heading paragraphs so they can be translated
/// and styled separately.
pub fn parse_epub(bytes: &[u8]) -> Result<ParsedEpub, EpubError> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))?;

    let container = read_entry(&mut archive, "META-INF/container.xml")?;
    let container_doc = parse_xml(&container)?;
    let opf_path = container_doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "rootfile")
        .and_then(|n| n.attribute("full-path"))
        .ok_or(EpubError::Missing("rootfile"))?
        .to_string();

    let opf = read_entry(&mut archive, &opf_path)?;
    let opf_doc = parse_xml(&opf)?;

    let title = opf_doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "title")
        .map(element_text)
        .filter(|t| !t.is_empty());
    let author = opf_doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "creator")
        .map(element_text)
        .filter(|t| !t.is_empty());

    let mut manifest: HashMap<String, String> = HashMap::new();
    let mut manifest_types: HashMap<String, String> = HashMap::new();
    let mut cover_id: Option<String> = None;
    for item in opf_doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "item")
    {
        if let (Some(id), Some(href)) = (item.attribute("id"), item.attribute("href")) {
            manifest.insert(id.to_string(), href.to_string());
            if let Some(media_type) = item.attribute("media-type") {
                manifest_types.insert(id.to_string(), media_type.to_string());
            }
            let properties = item.attribute("properties").unwrap_or("");
            if properties.split_whitespace().any(|p| p == "cover-image") {
                cover_id = Some(id.to_string());
            }
        }
    }
    if cover_id.is_none() {
        cover_id = opf_doc
            .descendants()
            .find(|n| {
                n.is_element()
                    && n.tag_name().name() == "meta"
                    && n.attribute("name") == Some("cover")
            })
            .and_then(|n| n.attribute("content"))
            .map(str::to_string);
    }

    let base_dir = opf_path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("");
    let spine_ids: Vec<String> = opf_doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "itemref")
        .filter(|n| n.attribute("linear") != Some("no"))
        .filter_map(|n| n.attribute("idref").map(str::to_string))
        .collect();

    let mut chapters = Vec::new();
    for idref in spine_ids {
        let Some(href) = manifest.get(&idref) else {
            continue;
        };
        let path = resolve_href(base_dir, href);
        let mut content = String::new();
        let Ok(mut file) = archive.by_name(&path) else {
            continue;
        };
        file.read_to_string(&mut content)?;

        // Some EPUBs are HTML rather than strict XML; skip unparseable files.
        let Ok(doc) = parse_xml(&content) else {
            continue;
        };
        let blocks = extract_blocks(&doc);
        if blocks.is_empty() {
            continue;
        }
        let chapter_title = blocks
            .iter()
            .find(|(heading, _)| *heading)
            .map(|(_, text)| text.clone());
        let paragraphs = blocks
            .into_iter()
            .map(|(heading, text)| Paragraph {
                id: String::new(),
                text,
                heading,
                ..Default::default()
})
            .collect();
        chapters.push(Chapter {
            id: String::new(),
            title: chapter_title,
            thumbnail_data_url: None,
            page_number: None,
            page_number_checked: false,
            paragraphs,
            ..Default::default()
});
    }

    if chapters.is_empty() {
        return Err(EpubError::Empty);
    }

    // Best-effort cover extraction; a broken cover never fails the import.
    const MAX_COVER_BYTES: u64 = 5 * 1024 * 1024;
    let cover = cover_id
        .as_deref()
        .and_then(|id| manifest.get(id).map(|href| (id, href)))
        .and_then(|(id, href)| {
            let path = resolve_href(base_dir, href);
            let mut file = archive.by_name(&path).ok()?;
            if file.size() == 0 || file.size() > MAX_COVER_BYTES {
                return None;
            }
            let mut bytes = Vec::with_capacity(file.size() as usize);
            file.read_to_end(&mut bytes).ok()?;
            let mime = manifest_types
                .get(id)
                .filter(|m| m.starts_with("image/"))
                .cloned()
                .unwrap_or_else(|| mime_from_name(&path));
            Some(CoverImage { mime, bytes })
        });

    Ok(ParsedEpub {
        title,
        author,
        chapters,
        cover,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_relative_hrefs() {
        assert_eq!(resolve_href("OEBPS", "text/ch1.xhtml"), "OEBPS/text/ch1.xhtml");
        assert_eq!(resolve_href("OEBPS/text", "../styles/a%20b.css"), "OEBPS/styles/a b.css");
        assert_eq!(resolve_href("", "./a.xhtml#frag"), "a.xhtml");
    }
}
