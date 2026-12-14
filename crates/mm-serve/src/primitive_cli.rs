//! Phase 2 primitive CLI dispatcher (option A surface, read-only).
//!
//! Pure logic for the shell-invoked surface (`primitives search|inspect|
//! assess`, `graph status`): bounded output, JSON strings, no blob opens,
//! no activation. Loop-exec wiring (running these *inside* the yoagent
//! `bash` tool) is a documented follow-up; the same functions back the
//! prompt fragment's catalog today and the shell tomorrow.

use mm_primitive_core::PrimitiveFamily;
use mm_primitive_discovery::Assessor;

/// CLI failures (exit-code style: usage vs unavailable).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    /// Bad arguments (exit 2).
    Usage(String),
    /// Unknown primitive or empty catalog (exit 7).
    Unavailable(String),
}

impl std::fmt::Display for CliError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Usage(message) | Self::Unavailable(message) => write!(f, "{message}"),
        }
    }
}

/// Search the catalog (never opens blobs; bounded to `limit`, max 20).
pub fn search(
    registry: &mm_primitive_registry::PrimitiveRegistry,
    query: &str,
    family: Option<PrimitiveFamily>,
    limit: usize,
) -> Result<serde_json::Value, CliError> {
    if query.trim().is_empty() {
        return Err(CliError::Usage("search needs a query".into()));
    }
    let hits = registry.search(&mm_primitive_registry::SearchFilter {
        family,
        capability: Some(query.into()),
        constraint: None,
        cost_class: None,
        limit: Some(limit.clamp(1, 20)),
    });
    Ok(serde_json::json!({
        "query": query,
        "count": hits.len(),
        "primitives": hits.iter().map(|descriptor| serde_json::json!({
            "name": descriptor.name,
            "family": format!("{:?}", descriptor.family).to_lowercase(),
            "capability": descriptor.interface.capability,
            "version": descriptor.version.to_string(),
            "id": descriptor.id.as_string(),
        })).collect::<Vec<_>>(),
    }))
}

/// Full interface for one primitive by name (latest version). No blobs.
pub fn inspect(
    registry: &mm_primitive_registry::PrimitiveRegistry,
    name: &str,
) -> Result<serde_json::Value, CliError> {
    if name.trim().is_empty() {
        return Err(CliError::Usage("inspect needs a name".into()));
    }
    let hits = registry.search(&mm_primitive_registry::SearchFilter {
        family: None,
        capability: Some(name.into()),
        constraint: None,
        cost_class: None,
        limit: Some(20),
    });
    let descriptor = hits
        .iter()
        .find(|descriptor| descriptor.name == name)
        .ok_or_else(|| CliError::Unavailable(format!("unknown primitive `{name}`")))?;
    Ok(serde_json::json!({
        "name": descriptor.name,
        "family": format!("{:?}", descriptor.family).to_lowercase(),
        "version": descriptor.version.to_string(),
        "capability": descriptor.interface.capability,
        "appliesWhen": descriptor.interface.applies_when,
        "notWhen": descriptor.interface.not_when,
        "inputs": descriptor.interface.inputs,
        "outputs": descriptor.interface.outputs,
        "costClass": descriptor.interface.cost_class,
        "id": descriptor.id.as_string(),
    }))
}

/// Assess one primitive for a request (a proposal, never an activation).
pub fn assess(
    registry: &mm_primitive_registry::PrimitiveRegistry,
    name: &str,
    request: &str,
) -> Result<serde_json::Value, CliError> {
    if name.trim().is_empty() || request.trim().is_empty() {
        return Err(CliError::Usage("assess needs a name and a request".into()));
    }
    let inspected = inspect(registry, name)?;
    let assessor = mm_primitive_discovery::FixtureAssessor;
    let descriptor = registry
        .search(&mm_primitive_registry::SearchFilter {
            family: None,
            capability: Some(name.into()),
            constraint: None,
            cost_class: None,
            limit: Some(20),
        })
        .into_iter()
        .find(|descriptor| descriptor.name == name)
        .ok_or_else(|| CliError::Unavailable(format!("unknown primitive `{name}`")))?;
    let assessment = assessor.assess(&descriptor, request);
    Ok(serde_json::json!({
        "primitive": inspected,
        "request": request,
        "applicable": assessment.applicable,
        "proposedUse": assessment.proposed_use,
        "uncertainty": assessment.uncertainty,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn registry() -> mm_primitive_registry::PrimitiveRegistry {
        let store = Arc::new(mm_primitive_registry::ArtifactStore::new());
        let registry = mm_primitive_registry::PrimitiveRegistry::new(store);
        for descriptor in crate::primitive_catalog::catalog_descriptors() {
            registry.register(descriptor).unwrap();
        }
        registry
    }

    #[test]
    fn search_finds_plan_and_bounds_output() {
        let registry = registry();
        let out = search(&registry, "plan", None, 50).unwrap();
        assert!(out["count"].as_u64().unwrap() >= 1);
        assert!(out["primitives"].as_array().unwrap().len() <= 20);
        let names: Vec<&str> = out["primitives"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry["name"].as_str())
            .collect();
        assert!(names.contains(&"plan"), "{names:?}");
    }

    #[test]
    fn search_rejects_empty_query() {
        let registry = registry();
        assert!(matches!(
            search(&registry, "  ", None, 5),
            Err(CliError::Usage(_))
        ));
    }

    #[test]
    fn inspect_returns_the_interface_without_blobs() {
        let registry = registry();
        let out = inspect(&registry, "summarize").unwrap();
        assert_eq!(out["name"], "summarize");
        assert!(out["capability"].as_str().unwrap().contains("timeline"));
        assert!(inspect(&registry, "nope").is_err());
    }

    #[test]
    fn assess_reports_applicability_without_activating() {
        let registry = registry();
        let out = assess(&registry, "plan", "plan the review").unwrap();
        assert_eq!(out["applicable"], true);
        let out = assess(&registry, "post", "plan the review").unwrap();
        assert_eq!(out["applicable"], false);
    }
}
