use crate::translate::TranslatorSettings;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

pub struct AppState {
    pub data_dir: PathBuf,
    pub settings: Mutex<TranslatorSettings>,
    /// Running translation jobs, keyed by book id. The flag cancels the job.
    pub jobs: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Running model downloads, keyed by sanitized model id.
    pub model_jobs: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl AppState {
    pub fn new(data_dir: PathBuf) -> Self {
        let settings = fs::read_to_string(data_dir.join("settings.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<TranslatorSettings>(&raw).ok())
            .unwrap_or_default()
            .normalized();
        Self {
            data_dir,
            settings: Mutex::new(settings),
            jobs: Mutex::new(HashMap::new()),
            model_jobs: Mutex::new(HashMap::new()),
        }
    }

    pub fn save_settings(&self, settings: TranslatorSettings) -> Result<TranslatorSettings, String> {
        let settings = settings.normalized();
        settings.validate().map_err(|e| e.to_string())?;
        let path = self.data_dir.join("settings.json");
        fs::create_dir_all(&self.data_dir).map_err(|e| e.to_string())?;
        fs::write(
            &path,
            serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        *self.settings.lock().unwrap_or_else(|p| p.into_inner()) = settings.clone();
        Ok(settings)
    }
}
