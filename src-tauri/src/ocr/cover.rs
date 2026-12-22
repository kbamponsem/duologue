//! Cover title/subtitle extraction from PP-OCRv5 lines or plain text.

use super::postprocess::postprocess_page_text;
use super::ppocr::RecognizedLine;

fn has_text(line: &str) -> bool {
    line.chars().filter(|c| c.is_alphanumeric()).count() >= 2
}

fn join_lines(lines: &[&RecognizedLine], source_lang: &str) -> String {
    let raw = lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    postprocess_page_text(&raw, source_lang)
}

fn line_height(line: &RecognizedLine) -> f32 {
    (line.bbox[3] - line.bbox[1]).max(1.0)
}

/// Picks the largest-font lines as the title and the lines below it as the
/// subtitle (author/publisher lines above the title are ignored).
pub fn parse_cover_lines(lines: &[RecognizedLine], source_lang: &str) -> (String, String) {
    // Ignore vertical publisher logos / spine text (taller than wide).
    let usable: Vec<&RecognizedLine> = lines
        .iter()
        .filter(|l| {
            has_text(&l.text)
                && (l.bbox[2] - l.bbox[0]) > (l.bbox[3] - l.bbox[1]).max(1.0) * 0.9
        })
        .collect();
    if usable.is_empty() {
        return (String::new(), String::new());
    }
    let max_height = usable.iter().map(|l| line_height(l)).fold(0.0f32, f32::max);
    let threshold = max_height * 0.7;
    let mut title: Vec<&RecognizedLine> = usable
        .iter()
        .copied()
        .filter(|l| line_height(l) >= threshold)
        .collect();
    if title.is_empty() {
        let text = usable.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
        return parse_cover_text(&text, source_lang);
    }
    title.sort_by(|a, b| a.bbox[1].partial_cmp(&b.bbox[1]).unwrap_or(std::cmp::Ordering::Equal));
    let title_bottom = title.iter().map(|l| l.bbox[3]).fold(f32::MIN, f32::max);
    let title_text = join_lines(&title, source_lang);
    let mut subtitle: Vec<&RecognizedLine> = usable
        .iter()
        .copied()
        .filter(|l| {
            !title.iter().any(|t| std::ptr::eq(*t, *l))
                && l.bbox[1] >= title_bottom - max_height * 0.25
        })
        .collect();
    subtitle.sort_by(|a, b| a.bbox[1].partial_cmp(&b.bbox[1]).unwrap_or(std::cmp::Ordering::Equal));
    let subtitle_text = join_lines(&subtitle, source_lang);
    (title_text, subtitle_text)
}

/// Fallback parser for plain OCR text (GLM-OCR path and simple covers): blank
/// lines separate blocks; the first block is the title and the rest is the
/// subtitle.
pub fn parse_cover_text(text: &str, source_lang: &str) -> (String, String) {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for raw in normalized.lines() {
        let line = raw.trim();
        if line.is_empty() {
            if !current.is_empty() {
                blocks.push(std::mem::take(&mut current));
            }
        } else if has_text(line) {
            current.push(line);
        }
    }
    if !current.is_empty() {
        blocks.push(current);
    }
    let mut cleaned: Vec<String> = blocks
        .into_iter()
        .map(|block| postprocess_page_text(&block.join("\n"), source_lang))
        .filter(|block| !block.trim().is_empty())
        .collect();
    if cleaned.is_empty() {
        return (String::new(), String::new());
    }
    let title: String = cleaned.remove(0).chars().take(120).collect();
    let subtitle: String = cleaned.join(" ").chars().take(160).collect();
    (title, subtitle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_largest_font_lines_as_title_and_lower_lines_as_subtitle() {
        let lines = vec![
            RecognizedLine { text: "Christiane Taubira".into(), bbox: [215.0, 243.0, 492.0, 282.0], confidence: 100.0 },
            RecognizedLine { text: "L'ESCLAVAGE".into(), bbox: [208.0, 294.0, 493.0, 360.0], confidence: 100.0 },
            RecognizedLine { text: "RACONTÉ".into(), bbox: [240.0, 356.0, 454.0, 418.0], confidence: 100.0 },
            RecognizedLine { text: "À MA FILLE".into(), bbox: [224.0, 410.0, 472.0, 482.0], confidence: 100.0 },
            RecognizedLine { text: "Une histoire".into(), bbox: [181.0, 579.0, 362.0, 622.0], confidence: 100.0 },
            RecognizedLine { text: "à connaître et".into(), bbox: [175.0, 623.0, 390.0, 664.0], confidence: 100.0 },
            RecognizedLine { text: "à interroger".into(), bbox: [175.0, 661.0, 360.0, 711.0], confidence: 100.0 },
        ];
        let (title, subtitle) = parse_cover_lines(&lines, "fr");
        assert_eq!(title, "L'ESCLAVAGE RACONTÉ À MA FILLE");
        assert_eq!(subtitle, "Une histoire à connaître et à interroger");
    }

    #[test]
    fn parses_plain_text_blocks() {
        let (title, subtitle) = parse_cover_text("La\nMontagne\n\nCarnet de voyage\n\n", "fr");
        assert_eq!(title, "La Montagne");
        assert_eq!(subtitle, "Carnet de voyage");
    }
}
