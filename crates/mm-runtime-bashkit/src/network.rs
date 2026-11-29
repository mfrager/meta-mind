//! Network deny-by-default: [`NetworkPolicy`] translated into a bashkit
//! [`NetworkAllowlist`].
//!
//! Rules:
//!
//! - egress disabled (the default) installs an **empty** allowlist: every
//!   egress attempt fails, whatever the script tries.
//! - egress enabled requires a non-empty manager-owned allowlist (enforced
//!   by [`mm_runtime_environment::EnvironmentConfig::validate`] before this
//!   code runs). Plain-host
//!   entries expand to both `http://` and `https://` patterns; entries
//!   already carrying a scheme are used as-is (scheme, host, and port must
//!   match exactly; a pattern path acts as a prefix).
//! - private-IP blocking stays on (bashkit default): even an allowlisted
//!   hostname resolving to 127.0.0.0/8, 10/8, 192.168/16, … is refused.
//!   There is intentionally no knob for this in [`NetworkPolicy`].

use bashkit::NetworkAllowlist;
use mm_runtime_environment::NetworkPolicy;

/// Build the effective allowlist for one environment.
///
/// The `egress == true && allowlist.is_empty()` case is rejected upstream by
/// config validation; reaching it here is a backend bug, so this function
/// fails closed with an empty allowlist rather than opening egress.
pub fn allowlist_for_policy(policy: &NetworkPolicy) -> NetworkAllowlist {
    if !policy.egress {
        return NetworkAllowlist::new();
    }
    let mut allowlist = NetworkAllowlist::new();
    for entry in &policy.allowlist {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        if entry.contains("://") {
            allowlist = allowlist.allow(entry);
        } else {
            allowlist = allowlist.allow(format!("https://{entry}"));
            allowlist = allowlist.allow(format!("http://{entry}"));
        }
    }
    allowlist
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_policy_blocks_everything() {
        let allowlist = allowlist_for_policy(&NetworkPolicy::deny());
        assert!(!allowlist.is_allowed("https://example.com/"));
        assert!(!allowlist.is_allowed("http://example.com/"));
    }

    #[test]
    fn allowlisted_host_permits_only_itself() {
        let policy = NetworkPolicy {
            egress: true,
            allowlist: vec!["example.com".into()],
        };
        let allowlist = allowlist_for_policy(&policy);
        assert!(allowlist.is_allowed("https://example.com/"));
        assert!(allowlist.is_allowed("https://example.com/api/v1"));
        assert!(allowlist.is_allowed("http://example.com/"));
        // Same suffix, different host: still blocked.
        assert!(!allowlist.is_allowed("https://notexample.com/"));
        // Unlisted subdomain of a listed host: blocked (exact host match).
        assert!(!allowlist.is_allowed("https://api.example.com/"));
    }

    #[test]
    fn explicit_scheme_entries_are_used_verbatim() {
        let policy = NetworkPolicy {
            egress: true,
            allowlist: vec!["https://example.com/api".into()],
        };
        let allowlist = allowlist_for_policy(&policy);
        assert!(allowlist.is_allowed("https://example.com/api/v1"));
        assert!(!allowlist.is_allowed("http://example.com/api/v1"));
    }

    #[test]
    fn egress_without_hosts_fails_closed() {
        let policy = NetworkPolicy {
            egress: true,
            allowlist: Vec::new(),
        };
        let allowlist = allowlist_for_policy(&policy);
        assert!(!allowlist.is_allowed("https://example.com/"));
    }
}
