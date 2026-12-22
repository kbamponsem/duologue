use crate::model::{now_secs, Book};
use crate::store::{TranslationStatus, TranslationStore};
use std::io::{Cursor, Write};
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("epub generation failed: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("book has no translatable paragraphs")]
    Empty,
}

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && c != '\n' && c != '\t' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn iso8601_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // civil_from_days (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

const CSS: &str = r#"@charset "utf-8";
body { font-family: Georgia, "Times New Roman", serif; line-height: 1.55; margin: 5% 6%; color: #1a1a1a; }
.cover { margin: 0; padding: 0; text-align: center; }
.cover img { max-width: 100%; max-height: 100vh; }
h1, h2, h3 { font-family: -apple-system, "Segoe UI", Helvetica, Arial, sans-serif; line-height: 1.25; }
h1.chapter-title { font-size: 1.5em; margin: 0 0 1.2em; }
p.original, h2.original, h3.original, h4.original { color: #1a1a1a; margin: 0.9em 0 0.25em; }
p.translated, h2.translated, h3.translated, h4.translated { color: #1f3a5f; margin: 0 0 1.1em; padding-left: 0.8em; border-left: 3px solid #c9d6e6; }
p.original, p.translated { text-align: justify; hyphens: auto; }
nav ol { list-style: none; padding-left: 0; }
nav li { margin: 0.4em 0; }
"#;

/// Title as shown to readers and written to the EPUB: "Title: Subtitle".
fn full_title(book: &Book) -> String {
    match book.subtitle.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(subtitle) => format!("{}: {}", book.title.trim(), subtitle),
        None => book.title.trim().to_string(),
    }
}

fn lang_label(code: &str) -> &str {
    match code {
        "en" => "English",
        "fr" => "French",
        other => other,
    }
}

fn chapter_xhtml(
    book: &Book,
    chapter_index: usize,
    chapter: &crate::model::Chapter,
    store: &TranslationStore,
    target_lang: &str,
) -> String {
    let src = &book.source_lang;
    let title = chapter
        .title
        .clone()
        .unwrap_or_else(|| format!("Chapter {}", chapter_index + 1));
    let mut body = String::new();
    // Avoid duplicating the chapter title: when the first paragraph already is
    // that heading, it is emitted below as a normal bilingual heading pair.
    let first_is_title = chapter
        .paragraphs
        .first()
        .map(|p| p.heading && chapter.title.as_deref().map(|t| t.trim() == p.text.trim()).unwrap_or(false))
        .unwrap_or(false);
    if !first_is_title {
        body.push_str(&format!(
            "<h1 class=\"chapter-title\">{}</h1>\n",
            xml_escape(&title)
        ));
    }

    for paragraph in &chapter.paragraphs {
        let translation = store
            .entries
            .get(&paragraph.id)
            .filter(|r| r.target_lang == target_lang && r.status == TranslationStatus::Ok)
            .map(|r| r.text.trim())
            .filter(|t| !t.is_empty());

        let tag = if paragraph.heading { "h2" } else { "p" };
        body.push_str(&format!(
            "<{tag} class=\"original\" lang=\"{src}\" xml:lang=\"{src}\">{}</{tag}>\n",
            xml_escape(&paragraph.text)
        ));
        if let Some(translated) = translation {
            body.push_str(&format!(
                "<{tag} class=\"translated\" lang=\"{target_lang}\" xml:lang=\"{target_lang}\">{}</{tag}>\n",
                xml_escape(translated)
            ));
        }
    }

    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"{src}\" lang=\"{src}\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>{}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/>\n</head>\n<body>\n<section>\n{body}</section>\n</body>\n</html>\n",
        xml_escape(&title)
    )
}

fn nav_xhtml(book: &Book, target_lang: &str) -> String {
    let mut items = String::new();
    for (i, chapter) in book.chapters.iter().enumerate() {
        let title = chapter
            .title
            .clone()
            .unwrap_or_else(|| format!("Chapter {}", i + 1));
        items.push_str(&format!(
            "<li><a href=\"chapter-{:03}.xhtml\">{}</a></li>\n",
            i + 1,
            xml_escape(&title)
        ));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" xml:lang=\"{target_lang}\" lang=\"{target_lang}\">\n<head><meta charset=\"utf-8\"/><title>Contents</title></head>\n<body>\n<nav epub:type=\"toc\" id=\"toc\">\n<h1>Contents</h1>\n<ol>\n{items}</ol>\n</nav>\n</body>\n</html>\n"
    )
}

fn content_opf(book: &Book, target_lang: &str, cover: Option<&CoverAsset>) -> String {
    let mut manifest = String::new();
    let mut spine = String::new();
    manifest.push_str("<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n");
    manifest.push_str("<item id=\"css\" href=\"style.css\" media-type=\"text/css\"/>\n");
    if let Some(asset) = cover {
        manifest.push_str(&format!(
            "<item id=\"cover-image\" href=\"{}\" media-type=\"{}\" properties=\"cover-image\"/>\n",
            asset.file_name, asset.mime
        ));
        manifest.push_str("<item id=\"cover-page\" href=\"cover.xhtml\" media-type=\"application/xhtml+xml\"/>\n");
        spine.push_str("<itemref idref=\"cover-page\"/>\n");
    }
    for (i, _) in book.chapters.iter().enumerate() {
        let id = format!("chapter-{:03}", i + 1);
        manifest.push_str(&format!(
            "<item id=\"{id}\" href=\"{id}.xhtml\" media-type=\"application/xhtml+xml\"/>\n"
        ));
        spine.push_str(&format!("<itemref idref=\"{id}\"/>\n"));
    }
    let modified = iso8601_utc(now_secs());
    let creator = book
        .author
        .as_ref()
        .map(|a| format!("<dc:creator>{}</dc:creator>\n", xml_escape(a)))
        .unwrap_or_default();
    let cover_meta = if cover.is_some() {
        "<meta name=\"cover\" content=\"cover-image\"/>\n"
    } else {
        ""
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"bookid\" xml:lang=\"{src}\">\n<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n<dc:identifier id=\"bookid\">urn:bookreader:{id}</dc:identifier>\n<dc:title>{title}</dc:title>\n<dc:language>{src}</dc:language>\n<dc:language>{target_lang}</dc:language>\n{creator}<meta property=\"dcterms:modified\">{modified}</meta>\n{cover_meta}</metadata>\n<manifest>\n{manifest}</manifest>\n<spine>\n{spine}</spine>\n</package>\n",
        src = book.source_lang,
        id = book.id,
        title = xml_escape(&full_title(book)),
    )
}

struct CoverAsset {
    file_name: &'static str,
    mime: String,
    bytes: Vec<u8>,
}

/// Decodes the stored `cover_data_url` (data:<mime>;base64,<payload>) into
/// bytes that can be written into the EPUB.
fn parse_cover(data_url: &str) -> Option<CoverAsset> {
    use base64::Engine as _;
    let rest = data_url.strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    let mime = meta.split(';').next().unwrap_or("image/jpeg").to_string();
    if !mime.starts_with("image/") {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .ok()?;
    if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
        return None;
    }
    let file_name = match mime.as_str() {
        "image/png" => "cover.png",
        "image/webp" => "cover.webp",
        "image/gif" => "cover.gif",
        "image/svg+xml" => "cover.svg",
        _ => "cover.jpg",
    };
    Some(CoverAsset { file_name, mime, bytes })
}

fn cover_xhtml(asset: &CoverAsset) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>Cover</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/>\n</head>\n<body class=\"cover\">\n<img src=\"{}\" alt=\"Cover\"/>\n</body>\n</html>\n",
        asset.file_name
    )
}

fn container_xml() -> &'static str {
    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n<rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles>\n</container>\n"
}

/// Builds a bilingual EPUB 3 where every original paragraph is immediately
/// followed by its translated paragraph (when a translation exists).
pub fn build_bilingual_epub(
    book: &Book,
    store: &TranslationStore,
    target_lang: &str,
) -> Result<Vec<u8>, ExportError> {
    if book.paragraph_count() == 0 {
        return Err(ExportError::Empty);
    }

    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    // EPUB requires `mimetype` to be the first entry and uncompressed.
    writer.start_file("mimetype", stored)?;
    writer.write_all(b"application/epub+zip")?;

    writer.start_file("META-INF/container.xml", deflated)?;
    writer.write_all(container_xml().as_bytes())?;

    let cover = book.cover_data_url.as_deref().and_then(parse_cover);

    writer.start_file("OEBPS/content.opf", deflated)?;
    writer.write_all(content_opf(book, target_lang, cover.as_ref()).as_bytes())?;

    writer.start_file("OEBPS/nav.xhtml", deflated)?;
    writer.write_all(nav_xhtml(book, target_lang).as_bytes())?;

    writer.start_file("OEBPS/style.css", deflated)?;
    writer.write_all(CSS.as_bytes())?;

    if let Some(asset) = cover.as_ref() {
        writer.start_file(format!("OEBPS/{}", asset.file_name), deflated)?;
        writer.write_all(&asset.bytes)?;
        writer.start_file("OEBPS/cover.xhtml", deflated)?;
        writer.write_all(cover_xhtml(asset).as_bytes())?;
    }

    for (i, chapter) in book.chapters.iter().enumerate() {
        writer.start_file(format!("OEBPS/chapter-{:03}.xhtml", i + 1), deflated)?;
        let xhtml = chapter_xhtml(book, i, chapter, store, target_lang);
        writer.write_all(xhtml.as_bytes())?;
    }

    let cursor = writer.finish()?;
    Ok(cursor.into_inner())
}

#[allow(dead_code)]
pub fn language_name(code: &str) -> &str {
    lang_label(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_iso_dates() {
        assert_eq!(iso8601_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601_utc(1_700_000_000), "2023-11-14T22:13:20Z");
    }

    #[test]
    fn escapes_xml() {
        assert_eq!(xml_escape("a < b & c"), "a &lt; b &amp; c");
    }
}
