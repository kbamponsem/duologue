use std::collections::HashMap;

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
        if let Ok(engine) = crate::recognition::engine() {
            let detected = engine.detect_language(output);
            match target_lang.split(['-', '_']).next().unwrap_or(target_lang) {
                "fr" if detected == Some("en") => {
                    warnings.push("output looks like English rather than French".to_string());
                }
                "en" if detected == Some("fr") => {
                    warnings.push("output looks like French rather than English".to_string());
                }
                _ => {}
            }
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
