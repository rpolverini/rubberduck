//! Saved connections: non-secret settings in a JSON file, secret keys in the OS keychain.

use std::path::{Path, PathBuf};

use rubberduck_s3::S3Config;
use serde::{Deserialize, Serialize};

const KEYRING_SERVICE: &str = "rubberduck";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Saved {
    pub id: String,
    pub name: String,
    #[serde(flatten)]
    pub cfg: S3Config,
}

pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join("connections.json"),
        }
    }

    pub fn load(&self) -> Result<Vec<Saved>, String> {
        match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| format!("connections file is corrupt: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Writes to a temp file and renames, so a crash never leaves a half-written file.
    pub fn save_all(&self, all: &[Saved]) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp = self.path.with_extension("json.tmp");
        let json = serde_json::to_vec_pretty(all).map_err(|e| e.to_string())?;
        std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }
}

fn entry(id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYRING_SERVICE, id).map_err(|e| format!("keychain: {e}"))
}

pub fn set_secret(id: &str, secret: &str) -> Result<(), String> {
    entry(id)?
        .set_password(secret)
        .map_err(|e| format!("keychain: {e}"))
}

pub fn get_secret(id: &str) -> Result<String, String> {
    entry(id)?
        .get_password()
        .map_err(|e| format!("secret key not found in the keychain: {e}"))
}

pub fn delete_secret(id: &str) {
    if let Ok(e) = entry(id) {
        let _ = e.delete_credential();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_without_secrets() {
        let dir = std::env::temp_dir().join(format!("rd-store-{}", std::process::id()));
        let store = Store::new(&dir);
        assert!(store.load().unwrap().is_empty());
        let saved = Saved {
            id: "1".into(),
            name: "n".into(),
            cfg: S3Config {
                endpoint: "https://e".into(),
                region: "r".into(),
                bucket: "b".into(),
                access_key_id: "k".into(),
            },
        };
        store.save_all(std::slice::from_ref(&saved)).unwrap();
        let text = std::fs::read_to_string(dir.join("connections.json")).unwrap();
        assert!(!text.to_lowercase().contains("secret"));
        assert_eq!(store.load().unwrap()[0].cfg, saved.cfg);
        let _ = std::fs::remove_dir_all(dir);
    }
}
