use crate::model::now_secs;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Once;
use std::time::{Duration, Instant};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ModelError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid model definition: {0}")]
    Invalid(String),
    #[error("network error: {0}")]
    Http(String),
    #[error("download server returned {0}")]
    Status(String),
    #[error("download cancelled")]
    Cancelled,
}

/// A downloadable (or installed) translation model. This same structure is
/// used by the bundled catalog, installed records and optional remote catalogs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogModel {
    /// Stable id; also the cache/model key saved with translations.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub family: String,
    #[serde(default)]
    pub description: String,
    /// Direct download URL (normally a Hugging Face `resolve/main/...gguf` link).
    pub url: String,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub quant: String,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub min_ram_gb: u32,
    /// `budget` | `phone` | `flagship` | `tablet`
    #[serde(default)]
    pub tier: String,
    #[serde(default)]
    pub recommended: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelEntry {
    #[serde(flatten)]
    pub model: CatalogModel,
    pub installed: bool,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub installed_at: Option<u64>,
    #[serde(default)]
    pub custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledModel {
    #[serde(flatten)]
    pub model: CatalogModel,
    pub file_name: String,
    pub installed_at: u64,
    #[serde(default)]
    pub custom: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct RemoteCatalog {
    #[serde(default)]
    models: Vec<CatalogModel>,
}

pub fn models_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("models")
}

fn installed_path(data_dir: &Path) -> PathBuf {
    data_dir.join("models-installed.json")
}

/// Keeps ids safe for use as file names.
pub fn sanitize_id(id: &str) -> String {
    let cleaned: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c.to_ascii_lowercase() } else { '-' })
        .collect();
    let trimmed = cleaned.trim_matches(['-', '.']).to_string();
    if trimmed.is_empty() { "model".to_string() } else { trimmed }
}

/// Resolves the on-disk GGUF file name for a model definition.
pub fn file_name_for(model: &CatalogModel) -> Result<String, ModelError> {
    let raw = if !model.file_name.trim().is_empty() {
        model.file_name.trim().to_string()
    } else {
        model
            .url
            .split(['?', '#'])
            .next()
            .unwrap_or(&model.url)
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_string()
    };
    let base = raw.rsplit('/').next().unwrap_or("").to_string();
    if !base.to_ascii_lowercase().ends_with(".gguf") || base.len() <= 5 {
        return Err(ModelError::Invalid(format!(
            "model file must be a .gguf file (got '{base}')"
        )));
    }
    if base.contains("..") {
        return Err(ModelError::Invalid("invalid file name".into()));
    }
    Ok(base)
}

pub fn validate_model(model: &CatalogModel) -> Result<(), ModelError> {
    if model.id.trim().is_empty() {
        return Err(ModelError::Invalid("model id is required".into()));
    }
    if !(model.url.starts_with("http://") || model.url.starts_with("https://")) {
        return Err(ModelError::Invalid("model URL must start with http:// or https://".into()));
    }
    file_name_for(model)?;
    Ok(())
}

pub fn load_installed(data_dir: &Path) -> Vec<InstalledModel> {
    let path = installed_path(data_dir);
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    // Stored as `{ "installed": [...] }`; accept a bare array as well.
    if let Ok(list) = serde_json::from_str::<Vec<InstalledModel>>(&raw) {
        return list;
    }
    #[derive(Deserialize)]
    struct Wrapper {
        #[serde(default)]
        installed: Vec<InstalledModel>,
    }
    serde_json::from_str::<Wrapper>(&raw).map(|w| w.installed).unwrap_or_default()
}

pub fn save_installed(data_dir: &Path, installed: &[InstalledModel]) -> Result<(), ModelError> {
    fs::create_dir_all(data_dir)?;
    #[derive(Serialize)]
    struct Wrapper<'a> {
        installed: &'a [InstalledModel],
    }
    let raw = serde_json::to_vec_pretty(&Wrapper { installed })
        .map_err(|e| ModelError::Invalid(e.to_string()))?;
    fs::write(installed_path(data_dir), raw)?;
    Ok(())
}

/// Bundled catalog of translation-specialised GGUF models that work well for
/// French <-> English and load in the bundled llama.cpp runtime (architectures
/// `hunyuan-dense`, `gemma3`, `qwen35`; tokenizers `gpt2` and `llama`).
///
/// PLaMo 3 Translate GGUFs are intentionally absent: their `plamo3` tokenizer
/// is not implemented in llama.cpp 0.1.161, which fails with
/// "unknown tokenizer: 'plamo3'". Add them back only after upgrading the
/// runtime to a version that implements that tokenizer.
///
/// Hy-MT2 1.8B 1.25-bit is also absent: its custom tensor layout is rejected
/// by stock llama.cpp. URLs point at the official (or widely used) Hugging
/// Face GGUF repositories and are resolved to direct downloads.
pub fn bundled_catalog() -> Vec<CatalogModel> {
    let hf = "https://huggingface.co";
    let model = |id: &str, name: &str, family: &str, repo: &str, file: &str, size: u64, quant: &str, license: &str, min_ram_gb: u32, tier: &str, recommended: bool, description: &str| CatalogModel {
        id: id.to_string(),
        name: name.to_string(),
        family: family.to_string(),
        description: description.to_string(),
        url: format!("{hf}/{repo}/resolve/main/{file}"),
        file_name: file.to_string(),
        size_bytes: size,
        quant: quant.to_string(),
        languages: vec!["fr".into(), "en".into()],
        license: license.to_string(),
        min_ram_gb,
        tier: tier.to_string(),
        recommended,
    };

    vec![
        model(
            "hy-mt3-1.8b-q4",
            "Hy-MT3 1.8B (Q4_K_M)",
            "Hy-MT3",
            "tencent/Hy-MT3-1.8B-GGUF",
            "Hy-MT3-1.8B-Q4_K_M.gguf",
            1_348_000_000,
            "Q4_K_M",
            "Apache 2.0",
            4,
            "phone",
            true,
            "Tencent's latest 1.8B translation model, covering 102 languages with strong instruction following. Apache 2.0 licence.",
        ),
        model(
            "hy-mt2-1.8b-q4",
            "Hy-MT2 1.8B (Q4_K_M)",
            "Hy-MT2",
            "tencent/Hy-MT2-1.8B-GGUF",
            "Hy-MT2-1.8B-Q4_K_M.gguf",
            1_133_000_000,
            "Q4_K_M",
            "Apache 2.0",
            4,
            "phone",
            false,
            "Previous-generation 1.8B translator with an Apache 2.0 licence. A solid fallback if Hy-MT3 gives trouble.",
        ),
        model(
            "translategemma-4b-q4",
            "TranslateGemma 4B (Q4_K_M)",
            "TranslateGemma",
            "mradermacher/translategemma-4b-it-GGUF",
            "translategemma-4b-it.Q4_K_M.gguf",
            2_490_000_000,
            "Q4_K_M",
            "Gemma Terms of Use + Prohibited Use Policy",
            8,
            "flagship",
            false,
            "Google's 4B translation model. Strong literary quality on flagship phones and tablets with 8 GB of memory or more.",
        ),
        model(
            "index-translate-2b-q4",
            "Index-Translate 2B (Q4_K_M)",
            "Index-Translate",
            "IndexTeam/Index-Translate-2B-GGUF",
            "Index-Translate-2B.Q4_K_M.gguf",
            1_312_000_000,
            "Q4_K_M",
            "Apache 2.0",
            4,
            "phone",
            false,
            "Apache 2.0 translator covering 150 languages, with glossary and tone controls. A good alternative to Hy-MT3.",
        ),
    ]
}

/// Builds the catalog visible to the UI: bundled models, optional remote
/// catalog extras, and any custom models the user downloaded by URL. Each
/// entry is marked installed only when its GGUF file is actually on disk.
pub fn catalog_with(data_dir: &Path, extra: &[CatalogModel]) -> Vec<ModelEntry> {
    fn push_model(
        entries: &mut Vec<ModelEntry>,
        seen: &mut HashMap<String, usize>,
        dir: &Path,
        installed_by_id: &HashMap<&str, &InstalledModel>,
        model: CatalogModel,
        custom: bool,
    ) {
        if model.id.trim().is_empty() || seen.contains_key(&model.id) {
            return;
        }
        let record = installed_by_id.get(model.id.as_str()).copied();
        let file_name = record
            .map(|r| r.file_name.clone())
            .unwrap_or_else(|| file_name_for(&model).unwrap_or_default());
        let path = dir.join(&file_name);
        let on_disk = !file_name.is_empty() && path.is_file();
        let mut merged = model;
        if let Some(record) = record {
            if merged.size_bytes == 0 {
                merged.size_bytes = record.model.size_bytes;
            }
            if merged.description.is_empty() {
                merged.description = record.model.description.clone();
            }
        }
        let index = entries.len();
        seen.insert(merged.id.clone(), index);
        entries.push(ModelEntry {
            model: merged,
            installed: on_disk,
            path: on_disk.then(|| path.to_string_lossy().to_string()),
            installed_at: record.map(|r| r.installed_at),
            custom,
        });
    }

    let installed = load_installed(data_dir);
    let installed_by_id: HashMap<&str, &InstalledModel> =
        installed.iter().map(|m| (m.model.id.as_str(), m)).collect();
    let dir = models_dir(data_dir);
    let mut entries: Vec<ModelEntry> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();

    for model in bundled_catalog() {
        push_model(&mut entries, &mut seen, &dir, &installed_by_id, model, false);
    }
    for model in extra {
        push_model(&mut entries, &mut seen, &dir, &installed_by_id, model.clone(), true);
    }
    for record in &installed {
        if !seen.contains_key(&record.model.id) {
            push_model(&mut entries, &mut seen, &dir, &installed_by_id, record.model.clone(), record.custom);
        }
    }

    // Recommended first, then installed, then the rest; stable within groups.
    entries.sort_by(|a, b| {
        let key = |e: &ModelEntry| (!e.model.recommended, !e.installed, e.model.tier != "phone");
        key(a).cmp(&key(b))
    });
    entries
}

/// Builds a blocking HTTP client with a self-contained rustls configuration
/// (Mozilla root bundle + our ring crypto provider).
///
/// We deliberately do not rely on the platform certificate verifier: on
/// Android that requires a JNI/Kotlin bootstrap, which this app does not ship.
pub fn http_client_builder(
    timeout: Option<Duration>,
    connect_timeout: Option<Duration>,
) -> Result<reqwest::blocking::ClientBuilder, ModelError> {
    ensure_tls_provider();
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let provider = rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| std::sync::Arc::new(ring_provider()));
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| ModelError::Http(format!("TLS configuration error: {e}")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let mut builder = reqwest::blocking::Client::builder()
        .use_preconfigured_tls(tls)
        .user_agent(format!(
            "Duologue/{} (+book-reader-translator)",
            env!("CARGO_PKG_VERSION")
        ));
    if let Some(timeout) = timeout {
        builder = builder.timeout(timeout);
    }
    if let Some(timeout) = connect_timeout {
        builder = builder.connect_timeout(timeout);
    }
    Ok(builder)
}

/// Fetches an external catalog JSON: `{ "models": [ { "id", "name", "url", ... } ] }`.
pub fn fetch_catalog(url: &str) -> Result<Vec<CatalogModel>, ModelError> {
    let client = http_client_builder(Some(Duration::from_secs(20)), Some(Duration::from_secs(15)))
        .map_err(|e| ModelError::Http(e.to_string()))?
        .build()
        .map_err(|e| ModelError::Http(e.to_string()))?;
    let response = client
        .get(url)
        .send()
        .map_err(|e| ModelError::Http(format!("{url}: {e}")))?;
    let status = response.status();
    let text = response.text().map_err(|e| ModelError::Http(e.to_string()))?;
    if !status.is_success() {
        return Err(ModelError::Status(format!("{status}")));
    }
    // Accept either `{ "models": [...] }` or a bare array.
    let models = serde_json::from_str::<RemoteCatalog>(&text)
        .map(|c| c.models)
        .or_else(|_| serde_json::from_str::<Vec<CatalogModel>>(&text))
        .map_err(|e| ModelError::Invalid(format!("catalog JSON is invalid: {e}")))?;
    Ok(models.into_iter().filter(|m| validate_model(m).is_ok()).collect())
}

#[allow(deprecated)]
fn ring_provider() -> rustls::crypto::CryptoProvider {
    // rustls 0.23 marks the ring provider constructor deprecated in favour of
    // aws-lc-rs, which we avoid so mobile builds do not need CMake for aws-lc.
    rustls::crypto::ring::default_provider()
}

fn ensure_tls_provider() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = ring_provider().install_default();
    });
}

/// Downloads a GGUF model to `<data_dir>/models/<file>.gguf` with progress
/// callbacks and resumable cancellation.
///
/// The file is streamed into a `.part` file first and renamed to `.gguf` only
/// after the byte count matches the server's `Content-Length`, so an
/// interrupted download never looks installed. Cancelling keeps the `.part`
/// file; calling this function again sends an HTTP `Range` request and resumes
/// where it stopped (if the server ignores `Range`, the download restarts).
pub fn download_model(
    data_dir: &Path,
    model: &CatalogModel,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<InstalledModel, ModelError> {
    validate_model(model)?;
    let id = sanitize_id(&model.id);
    let file_name = file_name_for(model)?;
    let part_len = download_file(data_dir, &model.url, &file_name, cancel, on_progress)?;

    let mut stored = model.clone();
    stored.id = id.clone();
    stored.file_name = file_name.clone();
    if stored.size_bytes == 0 {
        stored.size_bytes = part_len;
    }
    let record = InstalledModel {
        model: stored,
        file_name,
        installed_at: now_secs(),
        custom: true,
    };

    let mut installed = load_installed(data_dir);
    installed.retain(|m| m.model.id != id);
    installed.push(record.clone());
    save_installed(data_dir, &installed)?;
    Ok(record)
}

/// Streams a single file into `<data>/models/<file_name>` with resume support
/// (`.part` file + HTTP Range) and byte-count verification. Returns the final
/// file size once the file is complete.
pub fn download_file(
    data_dir: &Path,
    url: &str,
    file_name: &str,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<u64, ModelError> {
    ensure_tls_provider();
    let dir = models_dir(data_dir);
    fs::create_dir_all(&dir)?;
    let final_path = dir.join(&file_name);
    let part_path = dir.join(format!("{file_name}.part"));

    let client = http_client_builder(None, Some(Duration::from_secs(30)))
        .map_err(|e| ModelError::Http(e.to_string()))?
        .build()
        .map_err(|e| ModelError::Http(e.to_string()))?;

    let fetch_fresh = || -> Result<reqwest::blocking::Response, ModelError> {
        let response = client
            .get(url)
            .send()
            .map_err(|e| ModelError::Http(format!("{}: {e}", url)))?;
        let status = response.status();
        if !status.is_success() {
            return Err(ModelError::Status(format!("{status} for {}", url)));
        }
        Ok(response)
    };

    let existing = fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
    let mut response;
    let total: Option<u64>;
    let mut downloaded: u64;
    let append: bool;

    if existing > 0 {
        let ranged = client
            .get(url)
            .header(reqwest::header::RANGE, format!("bytes={existing}-"))
            .send()
            .map_err(|e| ModelError::Http(format!("{}: {e}", url)))?;
        let status = ranged.status();
        if status == reqwest::StatusCode::PARTIAL_CONTENT {
            total = ranged.content_length().map(|remaining| remaining + existing);
            downloaded = existing;
            append = true;
            response = ranged;
        } else if status.is_success() {
            // The server ignored the Range header: start over cleanly.
            total = ranged.content_length();
            downloaded = 0;
            append = false;
            response = ranged;
        } else if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            // The partial file does not match the remote file anymore.
            let _ = fs::remove_file(&part_path);
            response = fetch_fresh()?;
            total = response.content_length();
            downloaded = 0;
            append = false;
        } else {
            return Err(ModelError::Status(format!("{status} for {}", url)));
        }
    } else {
        response = fetch_fresh()?;
        total = response.content_length();
        downloaded = 0;
        append = false;
    }

    let mut file = if append {
        fs::OpenOptions::new().append(true).open(&part_path)?
    } else {
        fs::File::create(&part_path)?
    };
    let mut buffer = vec![0u8; 128 * 1024];
    let mut last_report = Instant::now() - Duration::from_secs(1);
    on_progress(downloaded, total);

    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            // Keep the `.part` file so the download can resume later.
            return Err(ModelError::Cancelled);
        }
        let read = match response.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                drop(file);
                // Network failure: also keep the partial file for a resume.
                return Err(ModelError::Http(e.to_string()));
            }
        };
        if let Err(e) = file.write_all(&buffer[..read]) {
            drop(file);
            return Err(ModelError::Io(e));
        }
        downloaded += read as u64;
        if last_report.elapsed() >= Duration::from_millis(250) {
            on_progress(downloaded, total);
            last_report = Instant::now();
        }
    }
    file.sync_all()?;
    drop(file);

    let part_len = fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
    if part_len == 0 {
        let _ = fs::remove_file(&part_path);
        return Err(ModelError::Http("the server returned an empty file".into()));
    }
    if let Some(expected) = total {
        if expected > 0 && part_len != expected {
            // Keep the partial file: the next attempt resumes from here.
            return Err(ModelError::Http(format!(
                "incomplete download ({part_len} of {expected} bytes)"
            )));
        }
    }

    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    fs::rename(&part_path, &final_path)?;
    on_progress(part_len, Some(part_len));
    Ok(part_len)
}

/// Removes the final and partial files for a model file name.
fn remove_model_files(dir: &Path, file_name: &str) -> Result<(), ModelError> {
    let final_path = dir.join(file_name);
    if final_path.exists() {
        fs::remove_file(final_path)?;
    }
    let part_path = dir.join(format!("{file_name}.part"));
    if part_path.exists() {
        fs::remove_file(part_path)?;
    }
    Ok(())
}

/// Removes an installed model's GGUF file and its installed record.
pub fn delete_model(data_dir: &Path, id: &str) -> Result<(), ModelError> {
    let id = sanitize_id(id);
    let mut installed = load_installed(data_dir);
    let Some(position) = installed.iter().position(|m| m.model.id == id) else {
        // No installed record (e.g. a GGUF copied in by hand or left over from
        // an interrupted install): still remove the matching file if present.
        let bundled_name = bundled_catalog()
            .into_iter()
            .find(|m| sanitize_id(&m.id) == id)
            .and_then(|m| file_name_for(&m).ok());
        if let Some(name) = bundled_name {
            let dir = models_dir(data_dir);
            let before = dir.join(&name).exists() || dir.join(format!("{name}.part")).exists();
            if before {
                remove_model_files(&dir, &name)?;
                return Ok(());
            }
        }
        return Err(ModelError::Invalid(format!("model '{id}' is not installed")));
    };
    let record = installed.remove(position);
    remove_model_files(&models_dir(data_dir), &record.file_name)?;
    save_installed(data_dir, &installed)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("brt-models-{name}-{}-{}", std::process::id(), now_secs()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn catalog_marks_installed_models() {
        let dir = temp_dir("catalog");
        let entries = catalog_with(&dir, &[]);
        assert!(entries.len() >= 4);
        assert!(entries.iter().any(|e| e.model.id == "hy-mt3-1.8b-q4" && e.model.recommended));
        assert!(entries.iter().all(|e| !e.installed));

        // Simulate an installed Hy-MT3 file.
        let models = models_dir(&dir);
        fs::create_dir_all(&models).unwrap();
        fs::write(models.join("Hy-MT3-1.8B-Q4_K_M.gguf"), b"fake").unwrap();
        let entries = catalog_with(&dir, &[]);
        let hy = entries.iter().find(|e| e.model.id == "hy-mt3-1.8b-q4").unwrap();
        assert!(hy.installed);
        assert!(hy.path.as_deref().unwrap().ends_with("Hy-MT3-1.8B-Q4_K_M.gguf"));
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn validates_ids_and_file_names() {
        assert_eq!(sanitize_id("Hy-MT3 1.8B/Q4"), "hy-mt3-1.8b-q4");
        assert_eq!(sanitize_id("!!!"), "model");
        let mut m = bundled_catalog().remove(0);
        assert!(validate_model(&m).is_ok());
        m.url = "file:///etc/passwd".into();
        assert!(validate_model(&m).is_err());
        m.url = "https://example.com/model.gguf".into();
        m.file_name = "not-a-model.bin".into();
        assert!(validate_model(&m).is_err());
    }

    #[test]
    fn derives_file_name_from_url() {
        let m = CatalogModel {
            id: "x".into(),
            name: "x".into(),
            family: String::new(),
            description: String::new(),
            url: "https://example.com/repo/resolve/main/new-model-Q4_K_M.gguf?download=true".into(),
            file_name: String::new(),
            size_bytes: 0,
            quant: String::new(),
            languages: vec![],
            license: String::new(),
            min_ram_gb: 0,
            tier: String::new(),
            recommended: false,
        };
        assert_eq!(file_name_for(&m).unwrap(), "new-model-Q4_K_M.gguf");
    }

    #[test]
    fn custom_models_are_merged_after_bundled() {
        let dir = temp_dir("custom");
        let extra = vec![CatalogModel {
            id: "future-model-3b-q4".into(),
            name: "Future Model 3B".into(),
            family: String::new(),
            description: String::new(),
            url: "https://example.com/future-model-3b-Q4_K_M.gguf".into(),
            file_name: String::new(),
            size_bytes: 0,
            quant: "Q4_K_M".into(),
            languages: vec!["fr".into(), "en".into()],
            license: String::new(),
            min_ram_gb: 0,
            tier: "phone".into(),
            recommended: false,
        }];
        let entries = catalog_with(&dir, &extra);
        assert!(entries.iter().any(|e| e.model.id == "future-model-3b-q4" && e.custom));
        fs::remove_dir_all(dir).ok();
    }
}
