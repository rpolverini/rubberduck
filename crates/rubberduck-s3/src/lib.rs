//! S3-compatible backend (AWS S3, Garage, MinIO, R2...) built on OpenDAL.
//!
//! Always path-style: that is what self-hosted servers expect and it needs no
//! wildcard DNS or wildcard certificate.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use opendal::{ErrorKind, Operator, services::S3};
use rubberduck_core::{Backend, Entry, Error, Result, as_dir, normalize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Part size for uploads and ranged downloads: bounds memory use for any file size.
const CHUNK: usize = 8 * 1024 * 1024;

/// Non-secret connection settings. The secret key is passed to [`S3Backend::connect`]
/// and never stored in this type, so it can be serialized and logged safely.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct S3Config {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key_id: String,
}

impl S3Config {
    /// Checks the fields before any network call. Plain `http` is allowed only for loopback.
    pub fn validate(&self) -> Result<()> {
        let rest = if let Some(r) = self.endpoint.strip_prefix("https://") {
            r
        } else if let Some(r) = self.endpoint.strip_prefix("http://") {
            let host = r.split(['/', ':']).next().unwrap_or("");
            if !matches!(host, "localhost" | "127.0.0.1" | "[::1]") {
                return Err(Error::Invalid(
                    "http:// is only allowed for localhost; use https://".into(),
                ));
            }
            r
        } else {
            return Err(Error::Invalid("endpoint must start with https://".into()));
        };
        if rest.is_empty() || rest.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(Error::Invalid("endpoint is not a valid URL".into()));
        }
        for (label, value) in [
            ("region", &self.region),
            ("bucket", &self.bucket),
            ("access key", &self.access_key_id),
        ] {
            if value.trim().is_empty() || value.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                return Err(Error::Invalid(format!(
                    "{label} is empty or contains whitespace"
                )));
            }
        }
        validate_bucket(&self.bucket)
    }
}

/// S3 bucket naming rules (3-63 chars; lowercase letters, digits, `-` and `.`; starts and
/// ends with a letter or digit). Names are case-sensitive on the server, so `Personal` is not `personal`.
fn validate_bucket(name: &str) -> Result<()> {
    let ok = (3..=63).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.ends_with(|c: char| c.is_ascii_alphanumeric());
    if ok {
        Ok(())
    } else {
        Err(Error::Invalid(
            "bucket names are 3-63 characters: lowercase letters, digits, '-' and '.' (e.g. 'personal')".into(),
        ))
    }
}

pub struct S3Backend {
    op: Operator,
}

impl S3Backend {
    /// Builds the client. Does not touch the network; the first call to a method does.
    pub fn connect(cfg: &S3Config, secret_access_key: &str) -> Result<Self> {
        cfg.validate()?;
        // Process-wide HTTP transport, signer and executor defaults; the first call wins.
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(opendal::install_default);
        if secret_access_key.is_empty() {
            return Err(Error::Invalid("secret key is empty".into()));
        }
        let builder = S3::default()
            .endpoint(&cfg.endpoint)
            .region(&cfg.region)
            .bucket(&cfg.bucket)
            .access_key_id(&cfg.access_key_id)
            .secret_access_key(secret_access_key)
            // Only the credentials the user typed: never ~/.aws or the instance metadata service.
            .disable_config_load()
            .disable_ec2_metadata();
        let op = Operator::new(builder).map_err(map_err)?;
        Ok(Self { op })
    }
}

fn map_err(e: opendal::Error) -> Error {
    if e.to_string().contains("NoSuchBucket") {
        return Error::NotFound("bucket not found: check its name (it is case-sensitive)".into());
    }
    match e.kind() {
        ErrorKind::NotFound => Error::NotFound(e.to_string()),
        ErrorKind::PermissionDenied => Error::Denied(e.to_string()),
        _ => Error::Backend(e.to_string()),
    }
}

#[async_trait]
impl Backend for S3Backend {
    async fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        let dir = as_dir(dir)?;
        let listed = self
            .op
            .list(if dir.is_empty() { "/" } else { &dir })
            .await
            .map_err(map_err)?;
        let mut out: Vec<Entry> = listed
            .into_iter()
            .filter(|e| e.path().trim_start_matches('/') != dir)
            .map(|e| {
                let meta = e.metadata();
                let path = e.path().trim_start_matches('/').to_string();
                Entry {
                    name: e.name().trim_end_matches('/').to_string(),
                    is_dir: meta.is_dir(),
                    size: meta.content_length(),
                    modified: meta.last_modified().map(|t| t.to_string()),
                    path,
                }
            })
            .collect();
        out.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(out)
    }

    async fn upload(&self, local: &Path, remote: &str) -> Result<()> {
        let remote = normalize(remote)?;
        if remote.is_empty() || remote.ends_with('/') {
            return Err(Error::Invalid("upload target must be a file path".into()));
        }
        let mut file = tokio::fs::File::open(local).await?;
        let mut writer = self
            .op
            .writer_with(&remote)
            .chunk(CHUNK)
            .await
            .map_err(map_err)?;
        let mut buf = vec![0u8; CHUNK];
        loop {
            let n = file.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            writer.write(buf[..n].to_vec()).await.map_err(map_err)?;
        }
        writer.close().await.map_err(map_err)?;
        Ok(())
    }

    async fn download(&self, remote: &str, local: &Path) -> Result<()> {
        let remote = normalize(remote)?;
        if remote.is_empty() || remote.ends_with('/') {
            return Err(Error::Invalid("download source must be a file path".into()));
        }
        let size = self
            .op
            .stat(&remote)
            .await
            .map_err(map_err)?
            .content_length();
        let reader = self.op.reader(&remote).await.map_err(map_err)?;
        // Write to a sibling temp file and rename at the end: no partial file on failure.
        let mut tmp: PathBuf = local.to_path_buf();
        let mut name = tmp
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_default();
        name.push(".part");
        tmp.set_file_name(name);
        let result = async {
            let mut out = tokio::fs::File::create(&tmp).await?;
            let mut pos = 0u64;
            while pos < size {
                let end = (pos + CHUNK as u64).min(size);
                let part = reader.read(pos..end).await.map_err(map_err)?;
                out.write_all(&part.to_vec()).await?;
                pos = end;
            }
            out.flush().await?;
            Ok::<(), Error>(())
        }
        .await;
        match result {
            Ok(()) => Ok(tokio::fs::rename(&tmp, local).await?),
            Err(e) => {
                let _ = tokio::fs::remove_file(&tmp).await;
                Err(e)
            }
        }
    }

    async fn delete(&self, remote: &str) -> Result<()> {
        let key = normalize(remote)?;
        if key.is_empty() {
            return Err(Error::Invalid("refusing to delete the whole bucket".into()));
        }
        if key.ends_with('/') {
            // S3 has no recursive delete: list everything below, then delete in batches.
            let mut paths: Vec<String> = self
                .op
                .list_with(&key)
                .recursive(true)
                .await
                .map_err(map_err)?
                .into_iter()
                .map(|e| e.path().to_string())
                .filter(|p| *p != key)
                .collect();
            paths.push(key); // the folder marker itself, if any
            self.op.delete_iter(paths).await.map_err(map_err)
        } else {
            self.op.delete(&key).await.map_err(map_err)
        }
    }

    async fn mkdir(&self, dir: &str) -> Result<()> {
        let dir = as_dir(dir)?;
        if dir.is_empty() {
            return Err(Error::Invalid("folder name is empty".into()));
        }
        self.op.create_dir(&dir).await.map_err(map_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(endpoint: &str) -> S3Config {
        S3Config {
            endpoint: endpoint.into(),
            region: "garage".into(),
            bucket: "my-bucket".into(),
            access_key_id: "GK1".into(),
        }
    }

    #[test]
    fn endpoint_rules() {
        assert!(cfg("https://s3.example.com").validate().is_ok());
        assert!(cfg("http://localhost:3900").validate().is_ok());
        assert!(cfg("http://127.0.0.1:3900").validate().is_ok());
        assert!(cfg("http://s3.example.com").validate().is_err());
        assert!(cfg("s3.example.com").validate().is_err());
        assert!(cfg("https://").validate().is_err());
        assert!(cfg("https://a b").validate().is_err());
    }

    #[test]
    fn bucket_rules() {
        for ok in ["personal", "my-bucket.1", "abc"] {
            assert!(validate_bucket(ok).is_ok(), "{ok}");
        }
        for bad in [
            "Personal",
            "ab",
            "-abc",
            "abc-",
            "a_b_c",
            "has space",
            &"a".repeat(64),
        ] {
            assert!(validate_bucket(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rejects_empty_fields_and_secret() {
        let mut c = cfg("https://s3.example.com");
        c.bucket = " ".into();
        assert!(c.validate().is_err());
        assert!(S3Backend::connect(&cfg("https://s3.example.com"), "").is_err());
    }
}
