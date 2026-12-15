//! `vfs-cache` — Phase 5 TTL and refresh rules (design §4.5).
//!
//! One rule per dynamic dir. Times come from the caller as millis.
//! Tests stay fixed with no clock.

#![forbid(unsafe_code)]

/// Read modes for one cached view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheMode {
    /// Frozen once. Never refetches.
    Snapshot,
    /// Always fetches. Never stores.
    Live,
    /// Stores until the TTL in millis passes.
    Cached,
    /// Stores until `invalidate` runs.
    EventDriven,
}

/// One cached value with its rule. Counts fetches for tests.
#[derive(Debug, Clone)]
pub struct Cache<T: Clone> {
    mode: CacheMode,
    ttl_ms: u64,
    value: Option<(u64, T)>,
    fetches: usize,
}

impl<T: Clone> Cache<T> {
    #[must_use]
    pub fn new(mode: CacheMode, ttl_ms: u64) -> Self {
        Self { mode, ttl_ms, value: None, fetches: 0 }
    }

    /// Read the value. Fetches only when the rule says so.
    pub fn get(&mut self, now_ms: u64, fetch: impl FnOnce() -> T) -> T {
        let fresh = match &self.value {
            None => false,
            Some((at, _)) => match self.mode {
                CacheMode::Snapshot | CacheMode::EventDriven => true,
                CacheMode::Live => false,
                CacheMode::Cached => now_ms.saturating_sub(*at) < self.ttl_ms,
            },
        };
        if fresh {
            return self.value.as_ref().expect("checked").1.clone();
        }
        self.fetches += 1;
        let value = fetch();
        if self.mode != CacheMode::Live {
            self.value = Some((now_ms, value.clone()));
        }
        value
    }

    /// Clear the stored value. Next read fetches again.
    pub fn invalidate(&mut self) {
        self.value = None;
    }

    #[must_use]
    pub fn fetches(&self) -> usize {
        self.fetches
    }

    #[must_use]
    pub fn is_fresh(&self) -> bool {
        self.value.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_holds_until_ttl_passes() {
        let mut c: Cache<Vec<String>> = Cache::new(CacheMode::Cached, 1000);
        let a = c.get(0, || vec!["x".to_string()]);
        let b = c.get(500, || vec!["y".to_string()]);
        assert_eq!(a, b);
        assert_eq!(c.fetches(), 1);
        let d = c.get(1500, || vec!["y".to_string()]);
        assert_eq!(d, vec!["y".to_string()]);
        assert_eq!(c.fetches(), 2);
    }

    #[test]
    fn snapshot_live_and_event_modes() {
        let mut snap: Cache<String> = Cache::new(CacheMode::Snapshot, 0);
        snap.get(0, || "a".to_string());
        snap.get(9999, || "b".to_string());
        assert_eq!(snap.fetches(), 1);

        let mut live: Cache<String> = Cache::new(CacheMode::Live, 0);
        live.get(0, || "a".to_string());
        live.get(0, || "a".to_string());
        assert_eq!(live.fetches(), 2);

        let mut ev: Cache<String> = Cache::new(CacheMode::EventDriven, 0);
        ev.get(0, || "a".to_string());
        ev.get(9999, || "b".to_string());
        assert_eq!(ev.fetches(), 1);
        ev.invalidate();
        ev.get(9999, || "b".to_string());
        assert_eq!(ev.fetches(), 2);
    }
}
