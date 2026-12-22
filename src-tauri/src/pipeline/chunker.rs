use crate::model::Book;
use serde::{Deserialize, Serialize};

/// Tunables for converting a whole book into bounded translation units.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ChunkConfig {
    /// Maximum characters sent to the model for one paragraph part. Longer
    /// paragraphs are split at sentence boundaries.
    pub max_unit_chars: usize,
    /// Soft budget per checkpoint chunk (characters of source text).
    pub max_chunk_chars: usize,
    /// Maximum number of units per checkpoint chunk.
    pub max_units_per_chunk: usize,
    /// How many characters of the previous paragraph to pass as context.
    pub context_chars: usize,
}

impl Default for ChunkConfig {
    fn default() -> Self {
        Self {
            max_unit_chars: 1200,
            max_chunk_chars: 6000,
            max_units_per_chunk: 8,
            context_chars: 400,
        }
    }
}

/// One atomic call to the translator. A long paragraph is split into several
/// units that share a `paragraph_id` and are reassembled before being stored.
#[derive(Debug, Clone, PartialEq)]
pub struct Unit {
    pub paragraph_id: String,
    pub part: usize,
    pub parts: usize,
    pub text: String,
    /// Preceding source text, for coherence only (never translated).
    pub context: Option<String>,
    pub heading: bool,
    pub chapter_title: Option<String>,
}

/// A bounded batch of units belonging to one chapter. Chunks are the
/// checkpoint/resume granularity of the pipeline.
#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    pub index: usize,
    pub chapter_id: String,
    pub chapter_index: usize,
    pub units: Vec<Unit>,
}

fn tail_chars(text: &str, max_chars: usize) -> Option<String> {
    if text.is_empty() || max_chars == 0 {
        return None;
    }
    let count = text.chars().count();
    if count <= max_chars {
        return Some(text.trim().to_string());
    }
    let start = count - max_chars;
    let tail: String = text.chars().skip(start).collect();
    Some(tail.trim_start().to_string())
}

const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "prof", "sr", "jr", "st", "vs", "etc", "eg", "ie", "no", "fig",
    "vol", "ch", "pp", "cf", "al", "inc", "ltd", "co",
];

fn is_abbreviation_before(text: &str, punct_index: usize) -> bool {
    let prefix = &text[..punct_index];
    let word: String = prefix
        .chars()
        .rev()
        .take_while(|c| c.is_alphabetic())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let lower = word.to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    ABBREVIATIONS.contains(&lower.as_str())
}

/// Very small rule-based sentence splitter. It avoids splitting on common
/// abbreviations and requires whitespace plus a non-lowercase continuation.
pub fn split_sentences(text: &str) -> Vec<String> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut sentences = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;

    while i < chars.len() {
        let (byte_index, ch) = chars[i];
        if matches!(ch, '.' | '!' | '?' | '…') {
            let is_period = ch == '.';
            let mut end_i = i;
            // Include closing quotes/brackets right after the punctuation.
            while end_i + 1 < chars.len() && matches!(chars[end_i + 1].1, '"' | '\'' | '”' | '’' | '»' | ')' | ']') {
                end_i += 1;
            }
            let next_i = end_i + 1;
            let next_non_ws = {
                let mut j = next_i;
                while j < chars.len() && chars[j].1.is_whitespace() {
                    j += 1;
                }
                j
            };
            let at_end = next_non_ws >= chars.len();
            let starts_new = at_end
                || !chars[next_non_ws].1.is_lowercase() && !matches!(chars[next_non_ws].1, ',' | ';' | ':');
            let abbrev = is_period && (is_abbreviation_before(text, byte_index) || {
                // Single-letter initial like "J. K. Rowling".
                chars[..i]
                    .iter()
                    .rev()
                    .take_while(|(_, c)| !c.is_whitespace())
                    .filter(|(_, c)| c.is_alphabetic())
                    .count()
                    == 1
            });

            if starts_new && !abbrev {
                let end_byte = if next_i < chars.len() { chars[next_i].0 } else { text.len() };
                let sentence = text[start..end_byte].trim();
                if !sentence.is_empty() {
                    sentences.push(sentence.to_string());
                }
                start = if next_non_ws < chars.len() { chars[next_non_ws].0 } else { text.len() };
                i = next_non_ws;
                continue;
            }
        }
        i += 1;
    }

    if start < text.len() {
        let rest = text[start..].trim();
        if !rest.is_empty() {
            sentences.push(rest.to_string());
        }
    }
    if sentences.is_empty() && !text.trim().is_empty() {
        sentences.push(text.trim().to_string());
    }
    sentences
}

fn split_by_chars(text: &str, max_chars: usize) -> Vec<String> {
    let max_chars = max_chars.max(1);
    let mut out = Vec::new();
    let mut rest = text.trim();
    while rest.chars().count() > max_chars {
        let hard_byte = rest
            .char_indices()
            .nth(max_chars)
            .map(|(i, _)| i)
            .unwrap_or(rest.len());
        let window = &rest[..hard_byte];
        let min_byte = rest
            .char_indices()
            .nth(max_chars / 2)
            .map(|(i, _)| i)
            .unwrap_or(0);
        let split_byte = window
            .char_indices()
            .rev()
            .find(|(i, c)| c.is_whitespace() && *i >= min_byte)
            .map(|(i, _)| i)
            .unwrap_or(hard_byte);
        let piece = rest[..split_byte].trim();
        if !piece.is_empty() {
            out.push(piece.to_string());
        }
        rest = rest[split_byte..].trim_start();
    }
    if !rest.is_empty() {
        out.push(rest.to_string());
    }
    out
}

/// Splits a paragraph into parts no longer than `max_chars`, preferring
/// sentence boundaries and falling back to word boundaries.
pub fn split_long_paragraph(text: &str, max_chars: usize) -> Vec<String> {
    let max_chars = max_chars.max(40);
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return if trimmed.is_empty() { Vec::new() } else { vec![trimmed.to_string()] };
    }

    let mut parts = Vec::new();
    let mut current = String::new();
    for sentence in split_sentences(trimmed) {
        let sentence_len = sentence.chars().count();
        if sentence_len > max_chars {
            if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
            parts.extend(split_by_chars(&sentence, max_chars));
            continue;
        }
        let projected = current.chars().count() + sentence_len + usize::from(!current.is_empty());
        if !current.is_empty() && projected > max_chars {
            parts.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(&sentence);
    }
    if !current.is_empty() {
        parts.push(current);
    }
    if parts.is_empty() {
        parts.push(trimmed.to_string());
    }
    parts
}

/// Converts a book into chapter-local chunks of bounded translation units.
///
/// Design goals (see docs/PIPELINE.md):
/// * never one-shot a whole book (or a whole chapter) in a single prompt;
/// * never split a paragraph at an arbitrary point unless it is too long;
/// * always carry a short tail of the previous paragraph as context;
/// * produce small, resumable checkpoint units so progress survives a crash.
pub fn chunk_book(book: &Book, cfg: &ChunkConfig) -> Vec<Chunk> {
    let max_unit = cfg.max_unit_chars.max(40);
    let context_chars = cfg.context_chars;
    let max_chunk_chars = cfg.max_chunk_chars.max(max_unit);
    let max_units = cfg.max_units_per_chunk.max(1);

    let mut chunks: Vec<Chunk> = Vec::new();

    for (chapter_index, chapter) in book.chapters.iter().enumerate() {
        let mut units: Vec<Unit> = Vec::new();
        let mut previous: Option<String> = None;

        for paragraph in &chapter.paragraphs {
            let parts = split_long_paragraph(&paragraph.text, max_unit);
            let part_count = parts.len();
            for (part_index, part_text) in parts.into_iter().enumerate() {
                let context = previous.as_deref().and_then(|t| tail_chars(t, context_chars));
                previous = Some(part_text.clone());
                units.push(Unit {
                    paragraph_id: paragraph.id.clone(),
                    part: part_index,
                    parts: part_count,
                    text: part_text,
                    context,
                    heading: paragraph.heading,
                    chapter_title: chapter.title.clone(),
                });
            }
        }

        let mut current: Vec<Unit> = Vec::new();
        let mut current_chars = 0usize;
        for unit in units {
            let unit_chars = unit.text.chars().count();
            let full = current.len() >= max_units || current_chars + unit_chars > max_chunk_chars;
            if !current.is_empty() && full {
                chunks.push(Chunk {
                    index: chunks.len(),
                    chapter_id: chapter.id.clone(),
                    chapter_index,
                    units: std::mem::take(&mut current),
                });
                current_chars = 0;
            }
            current_chars += unit_chars;
            current.push(unit);
        }
        if !current.is_empty() {
            chunks.push(Chunk {
                index: chunks.len(),
                chapter_id: chapter.id.clone(),
                chapter_index,
                units: current,
            });
        }
    }

    chunks
}

/// Returns the tail of the paragraph immediately before `paragraph_id` in the
/// same chapter, used as context for single-paragraph / on-demand translation.
pub fn context_before(book: &Book, paragraph_id: &str, max_chars: usize) -> Option<String> {
    for chapter in &book.chapters {
        if let Some(position) = chapter.paragraphs.iter().position(|p| p.id == paragraph_id) {
            if position == 0 {
                return None;
            }
            return tail_chars(&chapter.paragraphs[position - 1].text, max_chars);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Book, Chapter, Paragraph, SourceFormat};

    fn book_with(paragraphs: &[&str]) -> Book {
        let mut chapters = vec![Chapter {
            id: String::new(),
            title: Some("Chapitre".into()),
            paragraphs: paragraphs
                .iter()
                .map(|t| Paragraph { id: String::new(), text: (*t).to_string(), heading: false })
                .collect(),
        }];
        Book::assign_ids(&mut chapters);
        Book {
            id: "book".into(),
            title: "Titre".into(),
            subtitle: None,
            author: None,
            source_format: SourceFormat::Text,
            source_lang: "en".into(),
            created_at: 0,
            chapters,
            cover_data_url: None,
            capture_complete: false,
        }
    }

    #[test]
    fn splits_sentences_without_breaking_abbreviations() {
        let sentences = split_sentences("Dr. Smith met Mrs. Jones. They talked! Did they leave? Yes.");
        assert_eq!(
            sentences,
            vec!["Dr. Smith met Mrs. Jones.", "They talked!", "Did they leave?", "Yes."]
        );
    }

    #[test]
    fn short_paragraph_is_one_part() {
        let parts = split_long_paragraph("Hello world. This is short.", 1200);
        assert_eq!(parts, vec!["Hello world. This is short."]);
    }

    #[test]
    fn long_paragraph_splits_on_sentence_boundaries_under_budget() {
        let sentence = "The quick brown fox jumps over the lazy dog near the river bank. ";
        let text = sentence.repeat(40);
        let parts = split_long_paragraph(&text, 300);
        assert!(parts.len() > 1);
        for part in &parts {
            assert!(part.chars().count() <= 300, "part too long: {}", part.chars().count());
            assert!(part.ends_with('.'));
        }
        // Splitting must not lose content.
        let original_words = text.split_whitespace().count();
        let rebuilt_words: usize = parts.iter().map(|p| p.split_whitespace().count()).sum();
        assert_eq!(original_words, rebuilt_words);
    }

    #[test]
    fn chunking_adds_context_and_respects_chunk_budget() {
        let b = book_with(&["First paragraph.", "Second paragraph.", "Third paragraph."]);
        let cfg = ChunkConfig {
            max_unit_chars: 1200,
            max_chunk_chars: 1200,
            max_units_per_chunk: 2,
            context_chars: 400,
        };
        let chunks = chunk_book(&b, &cfg);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].units.len(), 2);
        assert_eq!(chunks[0].units[0].context, None);
        assert_eq!(chunks[0].units[1].context.as_deref(), Some("First paragraph."));
        assert_eq!(chunks[1].units[0].context.as_deref(), Some("Second paragraph."));
    }

    #[test]
    fn chunks_never_cross_chapters() {
        let mut chapters = vec![
            Chapter {
                id: String::new(),
                title: None,
                paragraphs: vec![Paragraph { id: String::new(), text: "A.".into(), heading: false }],
            },
            Chapter {
                id: String::new(),
                title: None,
                paragraphs: vec![Paragraph { id: String::new(), text: "B.".into(), heading: false }],
            },
        ];
        Book::assign_ids(&mut chapters);
        let b = Book {
            id: "b".into(),
            title: "t".into(),
            subtitle: None,
            author: None,
            source_format: SourceFormat::Text,
            source_lang: "fr".into(),
            created_at: 0,
            chapters,
            cover_data_url: None,
            capture_complete: false,
        };
        let chunks = chunk_book(&b, &ChunkConfig::default());
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].chapter_index, 0);
        assert_eq!(chunks[1].chapter_index, 1);
    }

    #[test]
    fn context_before_finds_previous_paragraph() {
        let b = book_with(&["One.", "Two.", "Three."]);
        assert_eq!(context_before(&b, "p-000002", 400).as_deref(), Some("One."));
        assert_eq!(context_before(&b, "p-000003", 400).as_deref(), Some("Two."));
        assert_eq!(context_before(&b, "p-000001", 400), None);
    }
}
