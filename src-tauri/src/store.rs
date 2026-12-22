use crate::model::{hash_text, now_secs, Book, Paragraph};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TranslationStatus {
    Ok,
    NeedsReview,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TranslationRecord {
    pub paragraph_id: String,
    pub text: String,
    /// Hash of the source text this translation was produced from.
    pub source_hash: String,
    pub target_lang: String,
    pub model: String,
    pub status: TranslationStatus,
    #[serde(default)]
    pub warnings: Vec<String>,
    pub updated_at: u64,
}

impl TranslationRecord {
    pub fn is_reusable_for(&self, paragraph: &Paragraph, target_lang: &str, model_id: &str) -> bool {
        self.status == TranslationStatus::Ok
            && self.target_lang == target_lang
            && self.source_hash == hash_text(&paragraph.text)
            && self.model == model_id
    }
}

/// Per-book translation memory, stored as `translations-<target_lang>.json`.
/// One entry per paragraph; a paragraph interrupted half-way is never stored.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TranslationStore {
    pub book_id: String,
    pub target_lang: String,
    #[serde(default)]
    pub entries: HashMap<String, TranslationRecord>,
    #[serde(default)]
    pub updated_at: u64,
}

impl TranslationStore {
    pub fn new(book_id: &str, target_lang: &str) -> Self {
        Self {
            book_id: book_id.to_string(),
            target_lang: target_lang.to_string(),
            entries: HashMap::new(),
            updated_at: now_secs(),
        }
    }

    pub fn store_path(data_dir: &Path, book_id: &str, target_lang: &str) -> PathBuf {
        book_dir(data_dir, book_id).join(format!("translations-{target_lang}.json"))
    }

    pub fn load(data_dir: &Path, book_id: &str, target_lang: &str) -> Result<Self, StoreError> {
        let path = Self::store_path(data_dir, book_id, target_lang);
        if !path.exists() {
            return Ok(Self::new(book_id, target_lang));
        }
        let raw = fs::read_to_string(path)?;
        let mut store: Self = serde_json::from_str(&raw)?;
        store.book_id = book_id.to_string();
        store.target_lang = target_lang.to_string();
        Ok(store)
    }

    pub fn save(&mut self, data_dir: &Path) -> Result<(), StoreError> {
        self.updated_at = now_secs();
        let path = Self::store_path(data_dir, &self.book_id, &self.target_lang);
        fs::create_dir_all(path.parent().unwrap_or(data_dir))?;
        fs::write(path, serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }

    /// Returns the existing record when it is reusable for this paragraph
    /// (same source text, target language and translator/prompt revision).
    pub fn reusable(
        &self,
        paragraph: &Paragraph,
        target_lang: &str,
        model_id: &str,
    ) -> Option<&TranslationRecord> {
        self.entries
            .get(&paragraph.id)
            .filter(|r| r.is_reusable_for(paragraph, target_lang, model_id))
    }

    pub fn put(&mut self, record: TranslationRecord) {
        self.entries.insert(record.paragraph_id.clone(), record);
    }

    pub fn translated_count(&self, book: &Book) -> usize {
        let model_id = self.model_id();
        book.chapters
            .iter()
            .flat_map(|c| c.paragraphs.iter())
            .filter(|p| self.reusable(p, &self.target_lang, &model_id).is_some())
            .count()
    }

    /// Model / prompt revision the records in this store were produced with.
    pub fn model_id(&self) -> String {
        self.entries
            .values()
            .next()
            .map(|r| r.model.clone())
            .unwrap_or_default()
    }
}

pub fn book_dir(data_dir: &Path, book_id: &str) -> PathBuf {
    data_dir.join("books").join(book_id)
}

pub fn save_book(data_dir: &Path, book: &Book) -> Result<(), StoreError> {
    let dir = book_dir(data_dir, &book.id);
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("book.json"), serde_json::to_vec_pretty(book)?)?;
    Ok(())
}

pub fn load_book(data_dir: &Path, book_id: &str) -> Result<Book, StoreError> {
    let path = book_dir(data_dir, book_id).join("book.json");
    let raw = fs::read_to_string(path)?;
    Ok(serde_json::from_str(&raw)?)
}

/// Lists all stored books, most recently created first.
/// Removes a book from the library: its stored book JSON and every
/// translation memory file in its book directory.
pub fn delete_book(data_dir: &Path, book_id: &str) -> Result<(), StoreError> {
    let id = book_id.trim();
    if id.is_empty() || id.contains('/') || id.contains('\\') || id == "." || id == ".." {
        return Err(StoreError::Invalid("invalid book id".into()));
    }
    let dir = book_dir(data_dir, id);
    if !dir.exists() {
        return Err(StoreError::Invalid("this book is not in the library".into()));
    }
    fs::remove_dir_all(&dir)?;
    Ok(())
}

pub fn list_books(data_dir: &Path) -> Result<Vec<Book>, StoreError> {
    let books_dir = data_dir.join("books");
    if !books_dir.exists() {
        return Ok(Vec::new());
    }
    let mut books = Vec::new();
    for entry in fs::read_dir(books_dir)? {
        let entry = entry?;
        let path = entry.path().join("book.json");
        if !path.exists() {
            continue;
        }
        match fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Book>(&raw).ok())
        {
            Some(book) => books.push(book),
            None => continue,
        }
    }
    books.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(books)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "brt-test-{name}-{}-{}",
            std::process::id(),
            now_secs()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn store_round_trip_and_reuse() {
        let dir = temp_dir("store");
        let p = Paragraph { id: "p-000001".into(), text: "Hello world.".into(), heading: false,
            ..Default::default()
};
        let mut store = TranslationStore::new("book1", "fr");
        assert!(store.reusable(&p, "fr", "test").is_none());

        store.put(TranslationRecord {
            paragraph_id: p.id.clone(),
            text: "Bonjour le monde.".into(),
            source_hash: hash_text(&p.text),
            target_lang: "fr".into(),
            model: "test".into(),
            status: TranslationStatus::Ok,
            warnings: vec![],
            updated_at: now_secs(),
        });
        store.save(&dir).unwrap();

        let loaded = TranslationStore::load(&dir, "book1", "fr").unwrap();
        assert_eq!(loaded.reusable(&p, "fr", "test").unwrap().text, "Bonjour le monde.");
        // Different target language, model/prompt revision or changed source text must not be reused.
        assert!(loaded.reusable(&p, "en", "test").is_none());
        assert!(loaded.reusable(&p, "fr", "other-model").is_none());
        let edited = Paragraph { text: "Hello there.".into(), ..p };
        assert!(loaded.reusable(&edited, "fr", "test").is_none());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn book_round_trip() {
        let dir = temp_dir("books");
        let mut chapters = vec![crate::model::Chapter {
            id: String::new(),
            title: Some("Chapitre".into()),
            thumbnail_data_url: None,
            page_number: None,
            page_number_checked: false,
            paragraphs: vec![Paragraph {
                id: String::new(),
                text: "Bonjour.".into(),
                heading: false,
                ..Default::default()
}],
        }];
        crate::model::Book::assign_ids(&mut chapters);
        let book = crate::model::build_book(
            "Titre",
            None,
            crate::model::SourceFormat::Text,
            "fr",
            chapters,
            b"Bonjour.",
        );
        save_book(&dir, &book).unwrap();
        let loaded = load_book(&dir, &book.id).unwrap();
        assert_eq!(loaded, book);
        assert_eq!(list_books(&dir).unwrap().len(), 1);
        fs::remove_dir_all(dir).ok();
    }
}

#[cfg(test)]
mod delete_tests {
    use super::*;

    #[test]
    fn deletes_a_book_and_its_translations_but_keeps_other_books() {
        let dir = std::env::temp_dir().join(format!("brt-delete-{}-{}", std::process::id(), now_secs()));
        fs::create_dir_all(&dir).unwrap();
        let mut book = crate::model::build_book(
            "Test",
            None,
            crate::model::SourceFormat::Text,
            "fr",
            vec![crate::model::Chapter {
                id: String::new(),
                title: None,
                thumbnail_data_url: None,
                page_number: None,
                page_number_checked: false,
                paragraphs: vec![crate::model::Paragraph { id: String::new(), text: "Bonjour".into(), heading: false,
                    ..Default::default()
}],
            }],
            b"hello",
        );
        book.id = "book-a".into();
        save_book(&dir, &book).unwrap();
        let mut store = TranslationStore::new("book-a", "en");
        store.updated_at = 0;
        store.save(&dir).unwrap();
        let mut other = book.clone();
        other.id = "book-b".into();
        save_book(&dir, &other).unwrap();

        delete_book(&dir, "book-a").unwrap();
        assert!(!book_dir(&dir, "book-a").exists());
        assert!(book_dir(&dir, "book-b").exists());
        assert!(delete_book(&dir, "book-a").is_err());
        assert!(delete_book(&dir, "../escape").is_err());
        fs::remove_dir_all(dir).ok();
    }
}
