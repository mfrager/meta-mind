//! Content-addressed resource writes. A descriptor is readable only
//! after its blob is committed and hashed; `load` is hash-stable.

use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex,
};

use sha2::{Digest, Sha256};

/// Write `bytes`, return lowercase hex sha256.
#[must_use]
pub fn hash_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(char::from_digit((byte >> 4) as u32, 16).unwrap());
        out.push(char::from_digit((byte & 0xf) as u32, 16).unwrap());
    }
    out
}

/// Content-addressed blob store (hash → bytes).
#[derive(Debug, Default)]
pub struct ArtifactStore {
    blobs: Mutex<HashMap<String, Vec<u8>>>,
    opens: AtomicU64,
}

impl ArtifactStore {
    /// Empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Commit bytes, return their hash.
    pub fn put(&self, bytes: &[u8]) -> String {
        let hash = hash_bytes(bytes);
        self.blobs
            .lock()
            .expect("store lock")
            .insert(hash.clone(), bytes.to_vec());
        hash
    }

    /// Read by hash (`None` when missing). Counts as a blob open.
    #[must_use]
    pub fn get(&self, hash: &str) -> Option<Vec<u8>> {
        self.opens.fetch_add(1, Ordering::Relaxed);
        self.blobs.lock().expect("store lock").get(hash).cloned()
    }

    /// Number of blob opens (descriptor-isolation gate reads this).
    #[must_use]
    pub fn opens(&self) -> u64 {
        self.opens.load(Ordering::Relaxed)
    }

    /// Reset the open counter (per search/inspect assertion).
    pub fn reset_opens(&self) {
        self.opens.store(0, Ordering::Relaxed);
    }
}

/// Instrumented view shared with the registry for the isolation gate.
#[derive(Debug, Clone)]
pub struct InstrumentedStore {
    inner: std::sync::Arc<ArtifactStore>,
}

impl InstrumentedStore {
    /// Wrap a store.
    #[must_use]
    pub fn new(inner: std::sync::Arc<ArtifactStore>) -> Self {
        Self { inner }
    }

    /// Blob opens since the last reset.
    #[must_use]
    pub fn opens(&self) -> u64 {
        self.inner.opens()
    }

    /// Reset the counter.
    pub fn reset_opens(&self) {
        self.inner.reset_opens();
    }
}
