//! Language-independent text cleanup: Unicode NFC, whitespace, paragraph line
//! joining and language-aware dehyphenation via TeX hyphenation patterns.
//!
//! No language-specific grammar/accent rewrites live here; accents and
//! spelling come from the OCR model itself. Orthographic line-break hyphens are
//! resolved with the `hyphenation` crate (Knuth–Liang patterns, embedded for
//! all supported languages); unsupported languages fall back to the PDF
//! convention (a hyphen before a lowercase continuation is removed).

use hyphenation::{Hyphenator, Language, Load, Standard};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

static HYPHENATORS: OnceLock<Mutex<HashMap<Language, Option<Standard>>>> = OnceLock::new();

fn language_for(source_lang: &str) -> Option<Language> {
    let base = source_lang
        .split(['-', '_'])
        .next()
        .unwrap_or(source_lang)
        .to_ascii_lowercase();
    let language = match base.as_str() {
        "en" => {
            if source_lang.to_ascii_lowercase().contains("gb") {
                Language::EnglishGB
            } else {
                Language::EnglishUS
            }
        }
        "fr" => Language::French,
        "de" => Language::German1996,
        "es" => Language::Spanish,
        "it" => Language::Italian,
        "pt" => Language::Portuguese,
        "nl" => Language::Dutch,
        "sv" => Language::Swedish,
        "da" => Language::Danish,
        "no" | "nb" => Language::NorwegianBokmal,
        "nn" => Language::NorwegianNynorsk,
        "fi" => Language::Finnish,
        "pl" => Language::Polish,
        "cs" => Language::Czech,
        "sk" => Language::Slovak,
        "sl" => Language::Slovenian,
        "hr" => Language::Croatian,
        "hu" => Language::Hungarian,
        "ro" => Language::Romanian,
        "bg" => Language::Bulgarian,
        "ru" => Language::Russian,
        "uk" => Language::Ukrainian,
        "el" => Language::GreekMono,
        "tr" => Language::Turkish,
        "ca" => Language::Catalan,
        "gl" => Language::Galician,
        "eu" => Language::Basque,
        "is" => Language::Icelandic,
        "lt" => Language::Lithuanian,
        "lv" => Language::Latvian,
        "et" => Language::Estonian,
        "ga" => Language::Irish,
        "cy" => Language::Welsh,
        "sq" => Language::Albanian,
        "hy" => Language::Armenian,
        "ml" => Language::Malayalam,
        "ta" => Language::Tamil,
        "te" => Language::Telugu,
        "kn" => Language::Kannada,
        "hi" => Language::Hindi,
        "mr" => Language::Marathi,
        "gu" => Language::Gujarati,
        "pa" => Language::Panjabi,
        "or" => Language::Oriya,
        "bn" => Language::Bengali,
        "th" => Language::Thai,
        "id" => Language::Indonesian,
        "la" => Language::Latin,
        "eo" => Language::Esperanto,
        _ => return None,
    };
    Some(language)
}

/// True when breaking `word` at `break_byte` is a valid hyphenation point in
/// the given language (so the hyphen was inserted by line wrapping, not part
/// of a compound word).
fn is_hyphenation_break(word: &str, break_byte: usize, source_lang: &str) -> Option<bool> {
    let language = language_for(source_lang)?;
    let slot = HYPHENATORS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = slot.lock().unwrap_or_else(|p| p.into_inner());
    let hyphenator = guard
        .entry(language)
        .or_insert_with(|| Standard::from_embedded(language).ok());
    let standard = hyphenator.as_ref()?;
    Some(standard.hyphenate(word).breaks.contains(&break_byte))
}

fn word_before(text: &str) -> String {
    text.split_word_bounds()
        .rev()
        .find(|part| part.chars().any(|c| c.is_alphabetic()))
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_alphabetic())
        .collect::<String>()
}

fn word_after(text: &str) -> String {
    text.split_word_bounds()
        .find(|part| part.chars().any(|c| c.is_alphabetic()))
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_alphabetic())
        .collect::<String>()
}

fn join_lines(lines: &[String], source_lang: &str) -> String {
    let mut out = String::new();
    for line in lines {
        if out.is_empty() {
            out.push_str(line);
            continue;
        }
        let last = out.chars().last().unwrap_or(' ');
        let first = line.chars().next().unwrap_or(' ');
        if last == '-' || last == '‐' || last == '\u{00ad}' {
            let soft = last == '\u{00ad}';
            let next_upper = first.is_uppercase();
            let remove_hyphen = if soft {
                true
            } else if next_upper {
                // Proper names and compounds keep their hyphen ("Champ-de-Mars").
                false
            } else {
                let left_word = word_before(&out);
                let right_word = word_after(line);
                let combined = format!("{left_word}{right_word}");
                let break_byte = left_word.len();
                if combined.chars().any(|c| c.is_alphabetic()) {
                    match is_hyphenation_break(&combined, break_byte, source_lang) {
                        Some(valid) => valid,
                        // No patterns for this language: PDF convention.
                        None => first.is_lowercase(),
                    }
                } else {
                    first.is_lowercase()
                }
            };
            if remove_hyphen {
                out.pop();
            }
            out.push_str(line);
        } else {
            out.push(' ');
            out.push_str(line);
        }
    }
    out
}

/// Unicode NFC, whitespace cleanup and line joining/dehyphenation. Blank-line
/// separated paragraphs are preserved.
pub fn postprocess_page_text(text: &str, source_lang: &str) -> String {
    let normalized = text.nfc().collect::<String>().replace("\r\n", "\n").replace('\r', "\n");
    normalized
        .split("\n\n")
        .map(|block| {
            let lines: Vec<String> = block
                .lines()
                .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|line| !line.is_empty())
                .collect();
            if lines.is_empty() {
                String::new()
            } else {
                join_lines(&lines, source_lang)
            }
        })
        .filter(|block| !block.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hyphenation_patterns_resolve_soft_breaks_in_multiple_languages() {
        let fr = postprocess_page_text(
            "Champ-de-\nMars et diffi-\nciles pré-\nventions.",
            "fr",
        );
        assert!(fr.contains("Champ-de-Mars"), "{fr}");
        assert!(fr.contains("difficiles"), "{fr}");
        assert!(fr.contains("préventions"), "{fr}");

        let en = postprocess_page_text("a remark-\nable and incom-\nplete word", "en");
        assert!(en.contains("remarkable"), "{en}");
        assert!(en.contains("incomplete"), "{en}");

        let de = postprocess_page_text("eine wich-\ntige Entscheidung", "de");
        assert!(de.contains("wichtige"), "{de}");
    }

    #[test]
    fn keeps_the_good_gap_between_paragraphs() {
        let text = postprocess_page_text("  L histoire   est longue.  \n\n\n  A connaitre. ", "en");
        assert_eq!(text, "L histoire est longue.\n\nA connaitre.");
    }

    #[test]
    fn unsupported_languages_fall_back_to_the_pdf_convention() {
        let text = postprocess_page_text("une question impor-\ntante", "ar");
        assert_eq!(text, "une question importante");
    }
}
