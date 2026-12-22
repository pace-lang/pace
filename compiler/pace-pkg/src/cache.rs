use flate2::read::GzDecoder;
use reqwest::Client;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tar::Archive;

use crate::resolve::build_http_client;
use crate::{pace_home_dir, validate_safe_cache_key};

const MAX_COMPRESSED_BYTES: usize = 50 * 1024 * 1024;
const MAX_EXTRACTED_BYTES: u64 = 200 * 1024 * 1024;
const CHECKSUM_MARKER_FILE: &str = ".pace-sha256";
static TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub struct CacheManager {
    cache_dir: PathBuf,
    client: Client,
}

impl Default for CacheManager {
    fn default() -> Self {
        Self::new()
    }
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if self.0.exists() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

fn validate_tar_rel_path(raw: &Path) -> Result<PathBuf, String> {
    let mut clean = PathBuf::new();
    for comp in raw.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(part) => clean.push(part),
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "Unsafe path '{}' inside package archive",
                    raw.display()
                ));
            }
        }
    }
    Ok(clean)
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn safe_extract_tar_gz(bytes: &[u8], dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest)
        .map_err(|e| format!("Failed to create extraction directory: {}", e))?;

    let decoder = GzDecoder::new(bytes);
    let mut archive = Archive::new(decoder);
    let mut total_written: u64 = 0;

    let entries = archive
        .entries()
        .map_err(|e| format!("Failed to read package archive entries: {}", e))?;

    for entry_res in entries {
        let mut entry = entry_res.map_err(|e| format!("Invalid archive entry: {}", e))?;
        let entry_type = entry.header().entry_type();

        if entry_type.is_symlink() || entry_type.is_hard_link() {
            return Err("Refusing to extract symlink or hardlink from package archive".to_string());
        }
        if !entry_type.is_file() && !entry_type.is_dir() {
            return Err("Refusing to extract special file entry from package archive".to_string());
        }

        let rel = entry
            .path()
            .map_err(|e| format!("Invalid path in package archive: {}", e))?;
        let clean_rel = validate_tar_rel_path(&rel)?;
        if clean_rel.as_os_str().is_empty() {
            continue;
        }

        let out_path = dest.join(&clean_rel);
        if entry_type.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|e| format!("Failed to create directory {}: {}", out_path.display(), e))?;
            continue;
        }

        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create directory {}: {}", parent.display(), e))?;
        }

        let size = entry.header().size().unwrap_or(0);
        total_written = total_written.saturating_add(size);
        if total_written > MAX_EXTRACTED_BYTES {
            return Err(format!(
                "Package archive exceeds maximum extracted size limit ({} MB)",
                MAX_EXTRACTED_BYTES / (1024 * 1024)
            ));
        }

        let mut out_file = File::create(&out_path)
            .map_err(|e| format!("Failed to create file {}: {}", out_path.display(), e))?;
        let mut limited = (&mut entry).take(MAX_EXTRACTED_BYTES);
        io::copy(&mut limited, &mut out_file)
            .map_err(|e| format!("Failed to write file {}: {}", out_path.display(), e))?;
    }

    Ok(())
}

impl CacheManager {
    pub fn new() -> Self {
        let cache_dir = pace_home_dir()
            .map(|h| h.join("cache"))
            .unwrap_or_else(|_| std::env::temp_dir().join("pace-cache"));
        if let Err(e) = fs::create_dir_all(&cache_dir) {
            eprintln!("Warning: Failed to create cache directory: {}", e);
        }
        Self {
            cache_dir,
            client: build_http_client(),
        }
    }

    pub fn get_package_path(&self, name: &str, version: &str) -> PathBuf {
        self.cache_dir.join(format!("{}-{}", name, version))
    }

    pub fn try_get_package_path(&self, name: &str, version: &str) -> Result<PathBuf, String> {
        validate_safe_cache_key(name, version)?;
        Ok(self.cache_dir.join(format!("{}-{}", name, version)))
    }

    /// Returns `true` if `(name, version)` exists in the cache with a matching SHA-256 marker.
    pub fn is_package_cached(&self, name: &str, version: &str, expected_sha256: &str) -> bool {
        let Ok(pkg_dir) = self.try_get_package_path(name, version) else {
            return false;
        };
        self.is_cached_valid(&pkg_dir, expected_sha256)
    }

    fn is_cached_valid(&self, pkg_dir: &Path, expected_sha256: &str) -> bool {
        if !pkg_dir.is_dir() || !pkg_dir.join("pace.toml").is_file() {
            return false;
        }
        if expected_sha256.is_empty() {
            return true;
        }
        match fs::read_to_string(pkg_dir.join(CHECKSUM_MARKER_FILE)) {
            Ok(recorded) => recorded.trim().eq_ignore_ascii_case(expected_sha256),
            Err(_) => false,
        }
    }

    pub async fn download_and_extract(
        &self,
        name: &str,
        version: &str,
        tarball_sha256: &str,
    ) -> Result<PathBuf, String> {
        let pkg_dir = self.try_get_package_path(name, version)?;
        if !tarball_sha256.is_empty() && !is_valid_sha256_hex(tarball_sha256) {
            return Err(format!(
                "Invalid lockfile checksum for package {}@{}: expected 64 hex chars, got '{}'",
                name, version, tarball_sha256
            ));
        }
        if self.is_cached_valid(&pkg_dir, tarball_sha256) {
            return Ok(pkg_dir);
        }

        let registry_url = std::env::var("PACE_REGISTRY_URL")
            .unwrap_or_else(|_| "https://pkg.pacelang.dev/api/packages".to_string());

        let url = format!("{}/{}/download/{}", registry_url, name, version);
        let resp = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("Failed to download {}: {}", name, e))?;

        if !resp.status().is_success() {
            return Err(format!(
                "Failed to download {}: HTTP {}",
                name,
                resp.status()
            ));
        }

        if let Some(header_sha) = resp
            .headers()
            .get("x-pace-sha256")
            .and_then(|v| v.to_str().ok())
            && !tarball_sha256.is_empty()
            && !header_sha.trim().eq_ignore_ascii_case(tarball_sha256)
        {
            return Err(format!(
                "Registry checksum header mismatch for package {}@{}: expected {}, got {}",
                name,
                version,
                tarball_sha256,
                header_sha.trim()
            ));
        }

        if let Some(len) = resp.content_length()
            && len > MAX_COMPRESSED_BYTES as u64
        {
            return Err(format!(
                "Package {} v{} tarball exceeds max download size ({} MB)",
                name,
                version,
                MAX_COMPRESSED_BYTES / (1024 * 1024)
            ));
        }

        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("Failed to read body: {}", e))?;

        if bytes.len() > MAX_COMPRESSED_BYTES {
            return Err(format!(
                "Package {} v{} tarball exceeds max download size ({} MB)",
                name,
                version,
                MAX_COMPRESSED_BYTES / (1024 * 1024)
            ));
        }

        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let calculated: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{:02x}", b))
            .collect();

        if !tarball_sha256.is_empty() && !calculated.eq_ignore_ascii_case(tarball_sha256) {
            return Err(format!(
                "Checksum mismatch for package {}@{}: expected {}, got {}",
                name, version, tarball_sha256, calculated
            ));
        }

        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_dir = self.cache_dir.join(format!(
            ".{}-{}.{}.{}.tmp",
            name,
            version,
            std::process::id(),
            seq
        ));

        let pkg_dir_clone = pkg_dir.clone();
        let expected_marker = tarball_sha256.to_string();
        let bytes_owned = bytes.to_vec();
        let checksum_marker = if tarball_sha256.is_empty() {
            calculated
        } else {
            tarball_sha256.to_ascii_lowercase()
        };

        tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
            let guard = TempDirGuard(tmp_dir.clone());
            safe_extract_tar_gz(&bytes_owned, &tmp_dir)?;
            if !tmp_dir.join("pace.toml").is_file() {
                return Err("Extracted package is missing pace.toml".to_string());
            }
            fs::write(tmp_dir.join(CHECKSUM_MARKER_FILE), &checksum_marker)
                .map_err(|e| format!("Failed to write cache checksum marker: {}", e))?;

            if pkg_dir_clone.exists() {
                let existing_ok = pkg_dir_clone.is_dir()
                    && pkg_dir_clone.join("pace.toml").is_file()
                    && (expected_marker.is_empty()
                        || fs::read_to_string(pkg_dir_clone.join(CHECKSUM_MARKER_FILE))
                            .is_ok_and(|m| m.trim().eq_ignore_ascii_case(&expected_marker)));
                if existing_ok {
                    return Ok(pkg_dir_clone);
                }
                let _ = fs::remove_dir_all(&pkg_dir_clone);
            }

            if let Err(rename_err) = fs::rename(&tmp_dir, &pkg_dir_clone) {
                if pkg_dir_clone.is_dir() && pkg_dir_clone.join("pace.toml").is_file() {
                    return Ok(pkg_dir_clone);
                }
                return Err(format!(
                    "Failed to commit extracted directory: {}",
                    rename_err
                ));
            }

            std::mem::forget(guard);
            Ok(pkg_dir_clone)
        })
        .await
        .map_err(|e| format!("Extraction task failed: {}", e))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;

    #[test]
    fn test_validate_tar_rel_path() {
        assert!(validate_tar_rel_path(Path::new("src/lib.pace")).is_ok());
        assert!(validate_tar_rel_path(Path::new("../escape.pace")).is_err());
        assert!(validate_tar_rel_path(Path::new("/abs/path")).is_err());
    }

    #[test]
    fn test_safe_extract_rejects_symlink() {
        let mut buf = Vec::new();
        {
            let enc = GzEncoder::new(&mut buf, Compression::default());
            let mut tar = tar::Builder::new(enc);
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            header.set_cksum();
            tar.append_link(&mut header, "src/leak.pace", "/etc/passwd")
                .unwrap();
            let enc = tar.into_inner().unwrap();
            enc.finish().unwrap();
        }

        let tmp = std::env::temp_dir().join(format!("pace_tar_sym_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let res = safe_extract_tar_gz(&buf, &tmp);
        let _ = fs::remove_dir_all(&tmp);
        assert!(res.is_err());
    }
}

#[cfg(test)]
mod sha256_tests {
    use super::*;

    #[test]
    fn test_is_valid_sha256_hex() {
        let good = "a".repeat(64);
        assert!(is_valid_sha256_hex(&good));
        assert!(is_valid_sha256_hex(&"0123456789abcdef".repeat(4)));
        assert!(!is_valid_sha256_hex(""));
        assert!(!is_valid_sha256_hex("short"));
        assert!(!is_valid_sha256_hex(&"g".repeat(64)));
    }
}
