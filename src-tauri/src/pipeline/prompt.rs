pub fn language_name(code: &str) -> &str {
    match code {
        "en" => "English",
        "fr" => "French",
        "de" => "German",
        "es" => "Spanish",
        other => other,
    }
}

pub fn system_prompt(
    source_lang: &str,
    target_lang: &str,
    glossary: &[(String, String)],
    heading: bool,
) -> String {
    let src = language_name(source_lang);
    let tgt = language_name(target_lang);
    let mut prompt = format!(
        "You are a translation engine. Translate the text the user sends from {src} into {tgt}.\n\
         Convey the same meaning, tone and names. Do not add, omit or explain anything.\n\
         Reply with only the {tgt} translation: no title, no notes, no quotation marks."
    );
    if heading {
        prompt.push_str("\nThe text is a heading.");
    }
    if !glossary.is_empty() {
        prompt.push_str("\nAlways render these terms as follows:");
        for (source, target) in glossary {
            prompt.push_str(&format!("\n- {source} = {target}"));
        }
    }
    prompt
}

/// The user message contains only the text to translate. Book titles, chapter
/// names and neighbouring paragraphs are deliberately NOT sent: small
/// translation models tend to echo such context lines into the translation.
pub fn user_prompt(text: &str) -> String {
    text.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_prompt_is_minimal_and_glossary_is_optional() {
        let system = system_prompt("fr", "en", &[], false);
        assert!(system.contains("from French into English"));
        assert!(system.contains("only the English translation"));
        assert!(!system.contains("Glossary"));
        assert!(!system.contains("heading"));

        let with_glossary = system_prompt("en", "fr", &[("Marseille".into(), "Marseille".into())], true);
        assert!(with_glossary.contains("from English into French"));
        assert!(with_glossary.contains("Marseille = Marseille"));
        assert!(with_glossary.contains("is a heading"));
        assert_eq!(user_prompt("  Bonjour.  "), "Bonjour.");
    }
}
