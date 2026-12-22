use std::collections::{HashMap, HashSet};

const FRENCH_STOPWORDS: &[&str] = &[
    "le", "la", "les", "un", "une", "des", "de", "du", "au", "aux", "et", "est", "sont", "était",
    "étaient", "que", "qui", "quoi", "dans", "pour", "pas", "ne", "par", "sur", "avec", "ce",
    "cet", "cette", "ces", "il", "elle", "ils", "elles", "nous", "vous", "je", "tu", "se", "sa",
    "son", "ses", "leur", "leurs", "mais", "ou", "où", "donc", "car", "plus", "moins", "très",
    "tout", "tous", "toute", "toutes", "comme", "aussi", "bien", "être", "avoir", "ont", "avez",
    "avons", "fait", "dont", "entre", "vers", "chez", "sans", "sous", "depuis", "pendant",
    "encore", "déjà", "toujours", "jamais", "rien", "chaque", "autre", "autres", "même", "mes",
    "tes", "nos", "vos", "mon", "ton", "lui", "y", "en", "c", "l", "d", "qu", "n", "s", "j", "m",
    "t", "était", "furent", "sera", "serait", "peut", "peu", "beaucoup", "trop", "ici", "alors",
    "ainsi", "lorsque", "quand", "leur", "d'une", "d'un", "c'est", "n'est", "s'il", "ceci", "cela",
    "celui", "celle", "ceux", "celles",
];

const ENGLISH_STOPWORDS: &[&str] = &[
    "the", "a", "an", "and", "or", "but", "of", "to", "in", "on", "at", "for", "with", "from",
    "by", "is", "are", "was", "were", "be", "been", "being", "have", "has", "had", "do", "does",
    "did", "that", "this", "these", "those", "it", "its", "he", "she", "they", "we", "you", "i",
    "his", "her", "their", "our", "your", "my", "me", "him", "them", "as", "not", "no", "so",
    "if", "then", "than", "there", "here", "what", "which", "who", "whom", "when", "where",
    "why", "how", "all", "any", "both", "each", "few", "more", "most", "other", "some", "such",
    "only", "own", "same", "too", "very", "can", "will", "just", "should", "now", "would",
    "could", "about", "into", "over", "after", "before", "between", "under", "again", "once",
    "during", "above", "below", "up", "down", "out", "off", "because", "while", "through",
    "against", "without", "within", "upon", "am", "were", "said", "says", "one",
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LangSignals {
    pub french: f32,
    pub english: f32,
}

/// Heuristic language signals (stopword overlap + French diacritics). Not a
/// replacement for a real language ID model, but enough to catch the common
/// failure of a small translator echoing the source or drifting language.
pub fn language_signals(text: &str) -> LangSignals {
    let french_set: HashSet<&str> = FRENCH_STOPWORDS.iter().copied().collect();
    let english_set: HashSet<&str> = ENGLISH_STOPWORDS.iter().copied().collect();

    let mut french = 0.0f32;
    let mut english = 0.0f32;
    let mut words = 0usize;

    for raw in text.split(|c: char| !c.is_alphabetic() && c != '\'') {
        let token = raw.trim_matches('\'').to_lowercase();
        if token.is_empty() {
            continue;
        }
        words += 1;
        if french_set.contains(token.as_str()) {
            french += 1.0;
        }
        if english_set.contains(token.as_str()) {
            english += 1.0;
        }
    }

    // Diacritics and French-only characters are a strong signal.
    let diacritics = text
        .chars()
        .filter(|c| matches!(c, 'é' | 'è' | 'ê' | 'ë' | 'à' | 'â' | 'ç' | 'ù' | 'û' | 'ô' | 'î' | 'ï' | 'œ' | 'É' | 'È' | 'À' | 'Ç'))
        .count();
    french += 1.5 * diacritics as f32;

    let _ = words;
    LangSignals { french, english }
}

/// Returns human-readable warnings; an empty list means the translation passed
/// the scaffold's checks. Anything non-empty marks the paragraph `needs_review`
/// (it is still stored and shown, just flagged in the UI/export).
pub fn validate_translation(source: &str, output: &str, target_lang: &str) -> Vec<String> {
    let mut warnings = Vec::new();
    let source = source.trim();
    let output = output.trim();

    if output.is_empty() {
        warnings.push("empty output".to_string());
        return warnings;
    }
    if output.eq_ignore_ascii_case(source) {
        warnings.push("output is identical to the source".to_string());
    }
    let lower = output.to_lowercase();
    if output.contains("[Text to translate]")
        || output.contains("[Previous paragraph")
        || output.contains("[Chapter:")
        || lower.contains("do not translate")
    {
        warnings.push("output repeats prompt instructions instead of translating".to_string());
    }

    let src_len = source.chars().count();
    let out_len = output.chars().count();
    if src_len >= 20 {
        let ratio = out_len as f32 / src_len as f32;
        if ratio > 3.0 {
            warnings.push(format!("output is unusually long ({ratio:.1}x the source); possible repetition or commentary"));
        } else if ratio < 0.35 {
            warnings.push(format!("output is unusually short ({ratio:.1}x the source); possible omission"));
        }
    }

    // Repetition loops: a 4-word shingle repeated many times.
    let words: Vec<String> = output
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() >= 16 {
        let mut shingles: HashMap<String, usize> = HashMap::new();
        let mut worst = 0usize;
        for window in words.windows(4) {
            let key = format!("{} {} {} {}", window[0], window[1], window[2], window[3]);
            let count = shingles.entry(key).or_insert(0);
            *count += 1;
            worst = worst.max(*count);
        }
        if worst >= 5 {
            warnings.push("repeated phrase detected (possible generation loop)".to_string());
        }
    }

    if src_len >= 25 {
        let out = language_signals(output);
        match target_lang {
            "fr" => {
                if out.english > out.french * 1.5 && out.english >= 2.0
                    || (out.french == 0.0 && out.english >= 1.0)
                {
                    warnings.push("output looks like English rather than French".to_string());
                }
            }
            "en" => {
                if out.french > out.english * 1.5 && out.french >= 2.5 {
                    warnings.push("output looks like French rather than English".to_string());
                }
            }
            _ => {}
        }
    }

    warnings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_good_french_and_english() {
        assert!(validate_translation(
            "The meeting was moved to Thursday afternoon.",
            "La réunion a été déplacée à jeudi après-midi.",
            "fr"
        )
        .is_empty());
        assert!(validate_translation(
            "La réunion a été déplacée à jeudi après-midi.",
            "The meeting was moved to Thursday afternoon.",
            "en"
        )
        .is_empty());
    }

    #[test]
    fn flags_untranslated_english_for_french_target() {
        let warnings = validate_translation(
            "The meeting was moved to Thursday afternoon and everyone agreed with the change.",
            "The meeting was moved to Thursday afternoon and everyone agreed with the change of the plan.",
            "fr",
        );
        assert!(!warnings.is_empty());
        assert!(warnings.iter().any(|w| w.contains("English")));
    }

    #[test]
    fn flags_untranslated_french_for_english_target() {
        let warnings = validate_translation(
            "La réunion a été déplacée à jeudi après-midi et tout le monde était d'accord.",
            "La réunion a été déplacée à jeudi après-midi et tout le monde était d'accord avec ce changement.",
            "en",
        );
        assert!(!warnings.is_empty());
        assert!(warnings.iter().any(|w| w.contains("French")));
    }

    #[test]
    fn flags_prompt_echo() {
        let warnings = validate_translation(
            "Quand ils atteignirent le sommet, le soleil perça enfin les nuages.",
            "[Previous paragraph — context only, do not translate]\nThe guide stopped.\n[Text to translate]\nWhen they reached the summit, the sun finally broke through the clouds.",
            "en",
        );
        assert!(warnings.iter().any(|w| w.contains("prompt instructions")));
    }

    #[test]
    fn flags_loops_and_omissions() {
        let warnings = validate_translation(
            "This is a fairly long source sentence that should be translated fully.",
            "le la le la ".repeat(40).as_str(),
            "fr",
        );
        assert!(warnings.iter().any(|w| w.contains("repeated phrase")));

        let warnings = validate_translation(
            "This is a fairly long source sentence that should be translated fully into French.",
            "Bonjour.",
            "fr",
        );
        assert!(warnings.iter().any(|w| w.contains("unusually short")));
    }
}
