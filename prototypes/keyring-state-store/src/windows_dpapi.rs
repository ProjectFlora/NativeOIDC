//! A Windows-only state store that keeps the value in a DPAPI-protected file,
//! the alternative to chunking evaluated for Issue #493.
//!
//! [`DpapiFileStore`] encrypts each value with `CryptProtectData` (per-user
//! scope, UI forbidden) and writes it to one file per key. The file carries
//! no Credential Manager size limit, so a full state with large tokens fits
//! without splitting. The protections DPAPI gives, and the ones it does not:
//!
//! - only the same user on the same machine can unprotect the file;
//! - the file does not sync to other devices and is not backed up by the
//!   Credential Manager tooling; it lives under `%LOCALAPPDATA%` by default,
//!   which does not roam;
//! - anything running as the same user can read the file, exactly as with
//!   Credential Manager;
//! - a write replaces the file atomically (temp file, then rename), so a
//!   failed save leaves the previous value readable, and a temp file left by
//!   a failed write or rename is removed.
//!
//! The host's key is hashed into the file name, because it is opaque and could
//! contain characters no file name accepts. The hash is not keyed, so the file
//! name itself leaks which keys an app uses; the content stays protected.
//!
//! The store assumes exclusive ownership of its directory: the ordering lock
//! is per instance, and the temp file path is derived from the key alone, so
//! two instances over one directory share every temp path. One instance's
//! rename can consume another's in-progress temp file, and its failure
//! cleanup can remove it. A production adapter would need writer coordination
//! over the directory and per-write unique temp paths; the prototype is used
//! with a single instance per directory.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use native_oidc::{AuthenticationStateStore, StoreError};
use tokio::sync::Mutex;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

use crate::run_ordered;

/// A state store that keeps one DPAPI-protected file per key.
pub struct DpapiFileStore {
    directory: PathBuf,
    /// Serializes this instance's operations so that a delete cannot race a
    /// save's rename. Per instance: it does not sequence operations of other
    /// store instances over the same directory.
    lock: Arc<Mutex<()>>,
}

impl DpapiFileStore {
    /// Creates a store rooted at `directory`, creating it when missing.
    ///
    /// The directory must belong to this store alone: the ordering lock is per
    /// instance and the temp file path is derived from the key alone, so a
    /// second instance over the same directory shares every temp path and can
    /// rename or remove the first instance's in-progress temp file. Writer
    /// coordination and per-write unique temp paths are requirements before
    /// adoption (see the module documentation).
    pub fn new(directory: PathBuf) -> Result<Self, StoreError> {
        std::fs::create_dir_all(&directory).map_err(|_| StoreError::Other)?;
        Ok(Self {
            directory,
            lock: Arc::new(Mutex::new(())),
        })
    }

    /// Creates a store under `%LOCALAPPDATA%\native-oidc-prototype`, which
    /// does not roam and is per-user, matching the DPAPI scope.
    pub fn new_default() -> Result<Self, StoreError> {
        let base = std::env::var("LOCALAPPDATA").map_err(|_| StoreError::Other)?;
        Self::new(PathBuf::from(base).join("native-oidc-prototype"))
    }

    /// The file that holds `key`'s value. The opaque key is hashed into the
    /// file name.
    pub fn file_for(&self, key: &str) -> PathBuf {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        self.directory
            .join(format!("state-{:016x}.bin", hasher.finish()))
    }
}

fn protect(data: &[u8]) -> Result<Vec<u8>, StoreError> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        // DPAPI does not write through this pointer.
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &input,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(StoreError::Other);
    }
    let result =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    // DPAPI allocates the output blob with LocalAlloc: the documented way to
    // free it is LocalFree, not CoTaskMemFree.
    unsafe { LocalFree(output.pbData.cast()) };
    Ok(result)
}

fn unprotect(data: &[u8]) -> Result<Vec<u8>, StoreError> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        // DPAPI does not write through this pointer.
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(StoreError::Other);
    }
    let result =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    // DPAPI allocates the output blob with LocalAlloc: the documented way to
    // free it is LocalFree, not CoTaskMemFree.
    unsafe { LocalFree(output.pbData.cast()) };
    Ok(result)
}

/// Writes `encrypted` to the temp file `tmp`.
///
/// A write can fail after creating the temp file or after writing only part
/// of the blob (an interrupted write, a full disk); `save` removes the temp
/// file on either failure. In `cfg(test)` builds, a `partial-write-fail`
/// marker file in the temp file's directory makes the write write a prefix of
/// the blob and then fail — the partial-write failure the filesystem cannot
/// be made to produce deterministically. The marker is per directory, so
/// concurrent tests do not interfere; the production path is `std::fs::write`.
fn write_temp(tmp: &Path, encrypted: &[u8]) -> std::io::Result<()> {
    #[cfg(test)]
    {
        if let Some(dir) = tmp.parent() {
            if dir.join("partial-write-fail").exists() {
                use std::io::Write;
                let mut file = std::fs::File::create(tmp)?;
                let prefix_len = encrypted.len() / 2;
                file.write_all(&encrypted[..prefix_len])?;
                // The file stays on disk with its partial content, as an
                // interrupted writer would leave it.
                drop(file);
                return Err(std::io::Error::other("simulated partial write"));
            }
        }
    }
    std::fs::write(tmp, encrypted)
}

#[async_trait]
impl AuthenticationStateStore for DpapiFileStore {
    async fn load(&self, key: &str) -> Result<Option<String>, StoreError> {
        let path = self.file_for(key);
        run_ordered(&self.lock, move || {
            let encrypted = match std::fs::read(&path) {
                Ok(bytes) => bytes,
                // A missing file is a normal result, not an error.
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(_) => return Err(StoreError::Other),
            };
            let plain = unprotect(&encrypted)?;
            String::from_utf8(plain)
                .map(Some)
                .map_err(|_| StoreError::Other)
        })
        .await
    }

    async fn save(&self, key: &str, serialized_state: &str) -> Result<(), StoreError> {
        let path = self.file_for(key);
        let value = serialized_state.as_bytes().to_vec();
        run_ordered(&self.lock, move || {
            let encrypted = protect(&value)?;
            let tmp = path.with_extension("bin.tmp");
            // Write the temp file first: a failed write leaves the previous
            // file unchanged. The rename replaces it atomically. A write can
            // fail after creating the temp file (or after writing only part
            // of the blob), so both failures remove the temp file; the error
            // carries no stored value.
            if write_temp(&tmp, &encrypted).is_err() {
                let _ = std::fs::remove_file(&tmp);
                return Err(StoreError::Other);
            }
            match std::fs::rename(&tmp, &path) {
                Ok(()) => Ok(()),
                Err(_) => {
                    let _ = std::fs::remove_file(&tmp);
                    Err(StoreError::Other)
                }
            }
        })
        .await
    }

    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        let path = self.file_for(key);
        run_ordered(&self.lock, move || {
            match std::fs::remove_file(&path) {
                Ok(()) => Ok(()),
                // Deleting a missing entry succeeds.
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                // The error must not carry a stored value, and DPAPI gives no
                // failure a caller could act on differently.
                Err(_) => Err(StoreError::Other),
            }
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A save whose temp write fails reports `StoreError::Other` and leaves
    /// the previous value readable. Blocking the temp path with a directory
    /// makes the write fail before it creates a file; the test below covers
    /// the partial-write failure that the same cleanup removes.
    #[tokio::test]
    async fn a_failed_temp_write_leaves_the_previous_value_readable() {
        let dir = std::env::temp_dir().join(format!(
            "native-oidc-dpapi-write-failure-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let store = DpapiFileStore::new(dir.clone()).expect("the DPAPI store constructs");
        let key = "dpapi.write-failure";
        store
            .save(key, "first")
            .await
            .expect("the first save succeeds");
        // Block the temp path so the next save's temp write fails.
        let tmp = store.file_for(key).with_extension("bin.tmp");
        std::fs::create_dir(&tmp).expect("the temp path blocks");
        assert_eq!(store.save(key, "second").await, Err(StoreError::Other));
        // The failed save left the previous value readable.
        assert_eq!(
            store.load(key).await.expect("load").as_deref(),
            Some("first")
        );
        store.delete(key).await.expect("delete");
        std::fs::remove_dir(&tmp).expect("the blocked temp path removes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A save whose temp write fails after writing part of the blob removes
    /// the partial temp file and leaves the previous value readable. The
    /// directory-blocked test above fails before a temp file exists, so it
    /// does not exercise the cleanup; the `write_temp` test hook (a
    /// `partial-write-fail` marker in the store directory) makes the write
    /// fail with a partial file on disk. Without the cleanup call this test
    /// fails on the removed temp file.
    #[tokio::test]
    async fn a_partially_written_temp_file_is_removed() {
        let dir = std::env::temp_dir().join(format!(
            "native-oidc-dpapi-partial-write-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let store = DpapiFileStore::new(dir.clone()).expect("the DPAPI store constructs");
        let key = "dpapi.partial-write";
        store
            .save(key, "first")
            .await
            .expect("the first save succeeds");

        // The marker makes the next save's temp write fail after a prefix.
        let marker = dir.join("partial-write-fail");
        std::fs::write(&marker, b"").expect("the hook marker writes");
        let failed = store.save(key, "second").await;
        std::fs::remove_file(&marker).expect("the hook marker removes");

        assert_eq!(failed, Err(StoreError::Other));
        // The partial temp file is gone and the previous value is readable.
        let tmp = store.file_for(key).with_extension("bin.tmp");
        assert!(
            !tmp.exists(),
            "the partial temp file must be removed, got {:?}",
            tmp
        );
        assert_eq!(
            store.load(key).await.expect("load").as_deref(),
            Some("first")
        );
        store.delete(key).await.expect("delete");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
