//! A chunking workaround for credential stores with a per-entry size limit,
//! evaluated for Issue #493 against the Windows Credential Manager limit.
//!
//! [`SplitStateStore`] wraps any [`AuthenticationStateStore`] and stores one
//! value as several entries: numbered chunks plus a small "meta" entry that
//! names the current generation. A save writes every chunk of a fresh, unique
//! generation first and updates the meta entry last, so:
//!
//! - a failed save leaves the previous value readable (the meta entry still
//!   names the last completed generation); an abandoned save does so only
//!   until its meta write is submitted to the blocking pool — once submitted,
//!   it can still commit its generation (the commit boundary below);
//! - loads read exactly one generation, never a mix;
//! - orphan chunks accumulate: a failed or abandoned save can leave the chunks
//!   of its unfinished generation behind, and a successful replacement
//!   overwrites the meta entry, orphaning the previous generation's chunks
//!   even though the save succeeded. No load reads the orphans, and a delete
//!   of the same key removes only the generation the meta entry names, so
//!   reclaiming them needs the earlier generations retained plus a cleanup
//!   retry path, which a production adapter must add before adoption.
//!
//! The ordering guarantee has a commit boundary at submission to the inner
//! store's blocking pool. A future dropped while its meta write waits for the
//! inner store never submits the write. Once the write is submitted, the task
//! completes regardless — `spawn_blocking` runs it even when the caller was
//! cancelled before the task started — and the new generation becomes visible
//! to a later load. The contract allows this ("operations take effect in the
//! order they started"). Two unit tests in the crate's `ordering_tests`
//! module cover this over a gated inner store that runs its operations
//! through the production ordering helper:
//! `an_abandoned_save_commits_when_its_meta_write_started` abandons the caller
//! at metadata publication, then loads and deletes the committed generation;
//! `a_followup_started_during_a_gated_meta_write_is_ordered_behind_it` starts
//! a delete while the write is still gated and verifies the follow-up takes
//! effect after it.
//!
//! The cost is one meta read plus one read per chunk on load, and several
//! writes on save. A production adapter would need orphan reclamation with a
//! retry path and a decision about the separator (the host's key must not
//! contain `#`, or it could collide with a generated key). The lock is
//! instance-scoped: each `SplitStateStore` serializes only its own operations,
//! so two stores over one inner store do not sequence against each other.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use native_oidc::{AuthenticationStateStore, StoreError};
use tokio::sync::Mutex;

/// Separator between the host key, the generation tag, and a chunk index.
const SEPARATOR: char = '#';

/// The key suffix of the meta entry that names the current generation.
const META_SUFFIX: &str = "meta";

/// The default chunk size in bytes, below the Windows Credential Manager
/// limit of 2560 bytes per credential blob.
pub const DEFAULT_CHUNK_SIZE: usize = 2048;

/// An [`AuthenticationStateStore`] that splits values across several entries
/// of an inner store.
pub struct SplitStateStore {
    inner: Arc<dyn AuthenticationStateStore>,
    chunk_size: usize,
    /// Serializes this instance's operations so that a delete always sees the
    /// meta entry of the last completed save. Instance-scoped: two
    /// `SplitStateStore`s over one inner store do not share it.
    lock: Mutex<()>,
    /// Makes generation tags unique within a process; combined with the
    /// start time, collisions across processes do not occur in practice.
    counter: AtomicU64,
}

impl SplitStateStore {
    /// Wraps `inner`, storing each value in chunks of at most `chunk_size`
    /// bytes.
    ///
    /// Returns [`StoreError::Other`] for a `chunk_size` below 4 bytes, the
    /// size of the largest UTF-8 sequence, which could not split on character
    /// boundaries.
    pub fn new(
        inner: Arc<dyn AuthenticationStateStore>,
        chunk_size: usize,
    ) -> Result<Self, StoreError> {
        if chunk_size < 4 {
            return Err(StoreError::Other);
        }
        Ok(Self {
            inner,
            chunk_size,
            lock: Mutex::new(()),
            counter: AtomicU64::new(0),
        })
    }

    /// The chunk size in bytes.
    pub fn chunk_size(&self) -> usize {
        self.chunk_size
    }

    fn meta_key(&self, key: &str) -> String {
        format!("{key}{SEPARATOR}{META_SUFFIX}")
    }

    fn chunk_key(&self, key: &str, tag: &str, index: usize) -> String {
        format!("{key}{SEPARATOR}{tag}{SEPARATOR}{index}")
    }

    fn next_tag(&self) -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let count = self.counter.fetch_add(1, Ordering::Relaxed);
        format!("{nanos:x}-{count:x}")
    }

    /// Splits `value` into at most `chunk_size`-byte chunks on UTF-8 character
    /// boundaries. An empty value becomes one empty chunk, so that a save
    /// always writes a generation.
    fn chunks<'a>(&self, value: &'a str) -> Vec<&'a str> {
        let mut chunks = Vec::new();
        let mut start = 0;
        let mut length = 0;
        for (index, ch) in value.char_indices() {
            let ch_len = ch.len_utf8();
            if length > 0 && length + ch_len > self.chunk_size {
                chunks.push(&value[start..index]);
                start = index;
                length = 0;
            }
            length += ch_len;
        }
        if length > 0 || chunks.is_empty() {
            chunks.push(&value[start..]);
        }
        chunks
    }
}

fn parse_meta(meta: &str) -> Option<(String, usize)> {
    let (tag, count) = meta.split_once(' ')?;
    Some((tag.to_owned(), count.parse().ok()?))
}

#[async_trait]
impl AuthenticationStateStore for SplitStateStore {
    async fn load(&self, key: &str) -> Result<Option<String>, StoreError> {
        let _guard = self.lock.lock().await;
        let meta = match self.inner.load(&self.meta_key(key)).await? {
            Some(meta) => meta,
            None => return Ok(None),
        };
        let (tag, count) = parse_meta(&meta).ok_or(StoreError::Other)?;
        let mut value = String::new();
        for index in 0..count {
            let chunk = self
                .inner
                .load(&self.chunk_key(key, &tag, index))
                .await?
                .ok_or(StoreError::Other)?;
            value.push_str(&chunk);
        }
        Ok(Some(value))
    }

    async fn save(&self, key: &str, serialized_state: &str) -> Result<(), StoreError> {
        let _guard = self.lock.lock().await;
        let chunks = self.chunks(serialized_state);
        let tag = self.next_tag();
        for (index, chunk) in chunks.iter().enumerate() {
            self.inner
                .save(&self.chunk_key(key, &tag, index), chunk)
                .await?;
        }
        // The meta entry is written last: until then, loads keep reading the
        // previous generation.
        self.inner
            .save(&self.meta_key(key), &format!("{tag} {}", chunks.len()))
            .await
    }

    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        let _guard = self.lock.lock().await;
        if let Some(meta) = self.inner.load(&self.meta_key(key)).await? {
            if let Some((tag, count)) = parse_meta(&meta) {
                for index in 0..count {
                    self.inner.delete(&self.chunk_key(key, &tag, index)).await?;
                }
            }
        }
        self.inner.delete(&self.meta_key(key)).await
    }
}
