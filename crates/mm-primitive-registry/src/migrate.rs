//! Migration scripts: registry schema is versioned (`mm.registry.v1`).
//! Published versions are never rewritten, only superseded (P2 §11.6).

/// Current registry schema version.
pub const REGISTRY_SCHEMA: &str = "mm.registry.v1";

/// Migration from `from` to `REGISTRY_SCHEMA`. Additive only.
#[must_use]
pub fn migrate(from: &str) -> Option<&'static str> {
    match from {
        "mm.registry.v1" => Some("noop: already current"),
        "mm.registry.v0" => Some("v0→v1: add withdrawn tombstones + resource hashes"),
        _ => None,
    }
}
