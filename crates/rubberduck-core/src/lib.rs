//! Backend-agnostic model shared by every RubberDuck storage module.
//!
//! A new protocol (SFTP, WebDAV...) only has to implement [`Backend`]; the UI
//! never sees anything but [`Entry`] and [`Error`].

use std::path::Path;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("access denied: {0}")]
    Denied(String),
    #[error("backend error: {0}")]
    Backend(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// One item of a remote listing. `path` is the full key; folders end with `/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<String>,
}

#[async_trait]
pub trait Backend: Send + Sync {
    /// Lists the direct children of `dir` ("" is the root).
    async fn list(&self, dir: &str) -> Result<Vec<Entry>>;
    /// Streams a local file to `remote`, replacing it if it exists.
    async fn upload(&self, local: &Path, remote: &str) -> Result<()>;
    /// Streams `remote` to `local`. Must not leave a partial file behind on failure.
    async fn download(&self, remote: &str, local: &Path) -> Result<()>;
    /// Deletes a file, or a folder (and everything below it) if `remote` ends with `/`.
    async fn delete(&self, remote: &str) -> Result<()>;
    /// Creates an (empty) folder.
    async fn mkdir(&self, dir: &str) -> Result<()>;
}

/// Normalizes a user-visible remote path into a key: no leading `/`, no `//`,
/// no `.`/`..` segments, no control characters. A trailing `/` is preserved.
pub fn normalize(path: &str) -> Result<String> {
    if path.chars().any(char::is_control) {
        return Err(Error::Invalid("path contains control characters".into()));
    }
    let mut out = String::new();
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        if seg == "." || seg == ".." {
            return Err(Error::Invalid("path must not contain '.' or '..'".into()));
        }
        out.push_str(seg);
        out.push('/');
    }
    if !path.ends_with('/') && !out.is_empty() {
        out.pop();
    }
    Ok(out)
}

/// Folder form of a path: "" for the root, otherwise always ending with `/`.
pub fn as_dir(path: &str) -> Result<String> {
    let mut p = normalize(path)?;
    if !p.is_empty() && !p.ends_with('/') {
        p.push('/');
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_paths() {
        assert_eq!(normalize("/a//b/c").unwrap(), "a/b/c");
        assert_eq!(normalize("a/b/").unwrap(), "a/b/");
        assert_eq!(normalize("/").unwrap(), "");
        assert_eq!(as_dir("a/b").unwrap(), "a/b/");
        assert_eq!(as_dir("").unwrap(), "");
    }

    #[test]
    fn rejects_traversal_and_control_chars() {
        assert!(normalize("a/../b").is_err());
        assert!(normalize("./a").is_err());
        assert!(normalize("a\nb").is_err());
    }
}
