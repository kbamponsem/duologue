use crate::translate::{clean_translation, TranslateError, TranslateRequest, Translator};

/// Deterministic placeholder translator used for tests and browser/desktop UI
/// development. It never touches the network and clearly marks its output.
pub struct MockTranslator {
    model_id: String,
}

impl MockTranslator {
    pub fn new(model_id: &str) -> Self {
        Self {
            model_id: model_id.to_string(),
        }
    }
}

impl Translator for MockTranslator {
    fn model_id(&self) -> String {
        self.model_id.clone()
    }

    fn translate(&self, request: &TranslateRequest) -> Result<String, TranslateError> {
        let text = request.text.trim();
        if text.is_empty() {
            return Err(TranslateError::EmptyOutput);
        }
        // Include target-language stopwords so validation does not flag the
        // mock as "wrong language" in development runs.
        let _ = clean_translation;
        match request.target_lang.as_str() {
            "fr" => Ok(format!("[fr·mock] Le texte traduit : {text}")),
            "en" => Ok(format!("[en·mock] The translated text is: {text}")),
            other => Ok(format!("[{other}·mock] {text}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(text: &str, target: &str) -> TranslateRequest {
        TranslateRequest {
            source_lang: if target == "fr" { "en".into() } else { "fr".into() },
            target_lang: target.into(),
            text: text.into(),
            context: None,
            book_title: None,
            chapter_title: None,
            heading: false,
            glossary: vec![],
        }
    }

    #[test]
    fn mock_marks_output_and_handles_both_directions() {
        let m = MockTranslator::new("mock-dev");
        let fr = m.translate(&request("Hello world.", "fr")).unwrap();
        assert!(fr.contains("[fr·mock]"));
        assert!(fr.contains("Hello world."));
        let en = m.translate(&request("Bonjour le monde.", "en")).unwrap();
        assert!(en.contains("[en·mock]"));
    }

    #[test]
    fn mock_rejects_empty_input() {
        let m = MockTranslator::new("mock-dev");
        assert!(matches!(
            m.translate(&request("   ", "fr")),
            Err(TranslateError::EmptyOutput)
        ));
    }
}
