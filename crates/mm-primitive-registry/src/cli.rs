//! `primitives` CLI helpers (§2.5): bounded-output, `--json`-ready.
//!
//! These are pure renderers over the registry + discovery service so the
//! shell adapter and tests share one schema. No descriptor text enters the
//! system prompt; search returns compact records only.

use mm_primitive_core::{PrimitiveId, PrimitiveVersion};
use serde_json::json;

use crate::registry::{PrimitiveRegistry, SearchFilter};

/// Bounded CLI output (text + JSON).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOutput {
    /// Exit code (§2.5): 0 ok, 2 usage, 3 clarification, 4 auth, 5 fail, 6 budget, 7 unavailable.
    pub exit_code: i32,
    /// Human-bounded text (head + total, never full dumps).
    pub text: String,
    /// Machine payload.
    pub payload: serde_json::Value,
}

fn compact(descriptor: &mm_primitive_core::PrimitiveDescriptor) -> serde_json::Value {
    json!({
        "id": descriptor.id.as_string(),
        "name": descriptor.name,
        "family": descriptor.family,
        "version": descriptor.version.to_string(),
        "capability": descriptor.interface.capability,
        "cost_class": descriptor.interface.cost_class,
    })
}

/// `primitives search --family .. --query .. --limit 5 [--json]`.
#[must_use]
pub fn search(registry: &PrimitiveRegistry, filter: &SearchFilter) -> CliOutput {
    let results = registry.search(filter);
    let total = results.len();
    let items: Vec<serde_json::Value> = results.iter().take(20).map(compact).collect();
    let mut text = format!("{total} primitive(s)\n");
    for item in items.iter().take(5) {
        text.push_str(&format!(
            "- {} {} {}\n",
            item["name"].as_str().unwrap_or("?"),
            item["version"].as_str().unwrap_or("?"),
            item["capability"].as_str().unwrap_or(""),
        ));
    }
    if total > 5 {
        text.push_str(&format!("… and {} more (use --json)\n", total - 5));
    }
    CliOutput {
        exit_code: 0,
        text,
        payload: json!({"results": items, "total": total}),
    }
}

/// `primitives inspect <id> [--version x.y.z] [--interface-only]`.
#[must_use]
pub fn inspect(
    registry: &PrimitiveRegistry,
    id: &PrimitiveId,
    version: Option<&PrimitiveVersion>,
    interface_only: bool,
) -> CliOutput {
    match registry.inspect(id, version) {
        None => CliOutput {
            exit_code: 7,
            text: format!("unknown primitive {id}\n"),
            payload: json!({"error": "not found"}),
        },
        Some(descriptor) => {
            let mut payload = serde_json::to_value(&descriptor).unwrap_or(json!({}));
            if interface_only {
                payload = json!({"interface": descriptor.interface});
            }
            CliOutput {
                exit_code: 0,
                text: format!(
                    "{} {}\n{}\n",
                    descriptor.name, descriptor.version, descriptor.interface.capability
                ),
                payload,
            }
        }
    }
}

/// Dispatch one argv (used by the shell adapter and tests).
#[must_use]
pub fn run_cli(registry: &PrimitiveRegistry, argv: &[&str]) -> CliOutput {
    if argv.is_empty() {
        return CliOutput {
            exit_code: 2,
            text: "usage: primitives search|inspect\n".into(),
            payload: json!({"error": "usage"}),
        };
    }
    match argv[0] {
        "search" => {
            let mut filter = SearchFilter::default();
            let mut index = 1;
            while index < argv.len() {
                match argv[index] {
                    "--query" if index + 1 < argv.len() => {
                        filter.capability = Some(argv[index + 1].into());
                        index += 2;
                    }
                    "--limit" if index + 1 < argv.len() => {
                        filter.limit = argv[index + 1].parse().ok();
                        index += 2;
                    }
                    _ => index += 1,
                }
            }
            search(registry, &filter)
        }
        "inspect" if argv.len() > 1 => {
            let id: PrimitiveId = argv[1].parse().unwrap_or_else(|_| PrimitiveId::nil());
            inspect(registry, &id, None, false)
        }
        _ => CliOutput {
            exit_code: 2,
            text: "usage: primitives search|inspect\n".into(),
            payload: json!({"error": "usage"}),
        },
    }
}
