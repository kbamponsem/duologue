//! Natural-language recognition backed by the `lingua` crate.
//!
//! Lingua is a statistical language identifier with built-in language models;
//! the detector is configured for the languages this app translates.

use lingua::{Language, LanguageDetector, LanguageDetectorBuilder};

pub struct LanguageRecognizer {
    detector: LanguageDetector,
}

impl LanguageRecognizer {
    pub fn new() -> Self {
        let languages = [Language::English, Language::French];
        Self {
            detector: LanguageDetectorBuilder::from_languages(&languages).build(),
        }
    }

    /// ISO-639-1 code of the detected language ("fr" or "en").
    pub fn detect(&self, text: &str) -> Option<&'static str> {
        match self.detector.detect_language_of(text.to_string())? {
            Language::French => Some("fr"),
            Language::English => Some("en"),
        }
    }
}
