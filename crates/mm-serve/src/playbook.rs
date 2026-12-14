//! The `playbook` tool backend: consult/inspect over the serving registry,
//! propose through the independent VALIDATE pipeline.
//!
//! Lookup is a dumb catalog-order shortlist (Phase 2 cutover: no scoring,
//! no ranking); the applicability judgment stays with the calling model,
//! which sees the returned interface cards. Growth goes through
//! [`propose_and_validate`]: only a full pass publishes a new immutable
//! version. There is no direct model→registry write here.

use std::sync::Arc;

use mm_llm::LlmClient;
use mm_primitive_core::PrimitiveDescriptor;
use mm_primitive_registry::{PrimitiveRegistry, SearchFilter};

use crate::primitive_validate::{propose_and_validate, validation_status};

/// Serving backend for the substrate `playbook` tool.
#[derive(Clone)]
pub struct Playbook {
    registry: Arc<PrimitiveRegistry>,
    llm: Arc<dyn LlmClient>,
    model: String,
}

impl Playbook {
    /// Builds the backend over the serving registry and gateway client.
    pub fn new(registry: Arc<PrimitiveRegistry>, llm: Arc<dyn LlmClient>, model: String) -> Self {
        Self {
            registry,
            llm,
            model,
        }
    }

    fn card(descriptor: &PrimitiveDescriptor) -> serde_json::Value {
        serde_json::json!({
            "name": descriptor.name,
            "family": format!("{:?}", descriptor.family).to_lowercase(),
            "version": descriptor.version.to_string(),
            "id": descriptor.id.as_string(),
            "capability": descriptor.interface.capability,
            "appliesWhen": descriptor.interface.applies_when,
            "notWhen": descriptor.interface.not_when,
            "inputs": descriptor.interface.inputs,
            "outputs": descriptor.interface.outputs,
            "costClass": descriptor.interface.cost_class,
            "status": validation_status(descriptor),
        })
    }

    fn search(&self, query: &str, limit: usize) -> Vec<PrimitiveDescriptor> {
        self.registry.search(&SearchFilter {
            family: None,
            capability: Some(query.into()),
            constraint: None,
            cost_class: None,
            limit: Some(limit.clamp(1, 20)),
        })
    }
}

impl std::fmt::Debug for Playbook {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Playbook")
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl mm_substrate::PlaybookBackend for Playbook {
    async fn consult(&self, request: &str, limit: usize) -> Result<serde_json::Value, String> {
        // Phase 2 cutover: dumb matches in catalog order. No token-overlap
        // scoring or ranking — the calling model judges fit from the
        // returned cards. Deterministic retrieval stays only as a scaling
        // fallback outside this path.
        if request.trim().is_empty() {
            return Err("playbook consult: request must not be empty".into());
        }
        let limit = limit.clamp(1, 20);
        // Catalog order (seed presentation order), not registry relevance
        // order: the registry search ranks, we do not.
        let hits: Vec<PrimitiveDescriptor> = crate::primitive_catalog::catalog_descriptors()
            .into_iter()
            .take(limit)
            .collect();
        Ok(serde_json::json!({
            "request": request,
            "count": hits.len(),
            "entries": hits.iter().map(Self::card).collect::<Vec<_>>(),
        }))
    }

    async fn inspect(&self, name: &str) -> Result<serde_json::Value, String> {
        if name.trim().is_empty() {
            return Err("playbook inspect: name must not be empty".into());
        }
        let entry = self
            .search(name, 20)
            .into_iter()
            .find(|descriptor| descriptor.name == name)
            .ok_or_else(|| format!("unknown playbook entry `{name}`"))?;
        Ok(Self::card(&entry))
    }

    async fn propose(&self, artifacts: &str) -> Result<serde_json::Value, String> {
        if artifacts.trim().is_empty() {
            return Err("playbook propose: artifacts must not be empty".into());
        }
        let (report, published) =
            propose_and_validate(&self.llm, &self.model, &self.registry, artifacts).await?;
        let verdict = format!("{:?}", report.verdict).to_lowercase();
        let checks: Vec<serde_json::Value> = report
            .checks
            .iter()
            .map(|check| {
                serde_json::json!({
                    "name": check.name,
                    "passed": check.passed,
                    "detail": check.detail,
                })
            })
            .collect();
        Ok(serde_json::json!({
            "candidate": report.candidate_id,
            "verdict": verdict,
            "published": published.is_some(),
            "checks": checks,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mm_llm::{MockClient, ScriptedResponse};
    use mm_substrate::PlaybookBackend as Backend;

    fn playbook(script: Vec<ScriptedResponse>) -> Playbook {
        let store = Arc::new(mm_primitive_registry::ArtifactStore::new());
        let registry = Arc::new(PrimitiveRegistry::new(store));
        for descriptor in crate::primitive_catalog::catalog_descriptors() {
            registry.register(descriptor).unwrap();
        }
        let llm: Arc<dyn LlmClient> = Arc::new(MockClient::script(script));
        Playbook::new(registry, llm, "mock-small".into())
    }

    #[tokio::test]
    async fn consult_returns_catalog_order_cards_with_status() {
        // Dumb matches: catalog order, no ranking. The model judges fit.
        let out = playbook(vec![])
            .consult("summarize the timeline", 5)
            .await
            .unwrap();
        assert_eq!(out["count"].as_u64().unwrap(), 5);
        let names: Vec<&str> = out["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry["name"].as_str())
            .collect();
        assert_eq!(
            names,
            vec!["plan", "render", "post", "attribute", "resolve"]
        );
        let first = &out["entries"][0];
        assert_eq!(first["status"], serde_json::json!("provisional"));
        assert!(!first["appliesWhen"].as_array().unwrap().is_empty());
        // A wide limit still reaches `summarize`: nothing is filtered out.
        let wide = playbook(vec![]).consult("anything", 20).await.unwrap();
        let wide_names: Vec<&str> = wide["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry["name"].as_str())
            .collect();
        assert!(wide_names.contains(&"summarize"));
    }

    #[tokio::test]
    async fn inspect_returns_the_full_card_or_a_typed_error() {
        let backend = playbook(vec![]);
        let out = backend.inspect("plan").await.unwrap();
        assert_eq!(out["name"], serde_json::json!("plan"));
        assert!(!out["appliesWhen"].as_array().unwrap().is_empty());
        assert!(backend.inspect("nope").await.is_err());
        assert!(backend.inspect("  ").await.is_err());
    }

    #[tokio::test]
    async fn propose_publishes_only_on_a_full_pass() {
        let propose = ScriptedResponse::text(
            "{\"name\": \"dedupe\", \"family\": \"tool\", \"capability\": \"dedupes contact lists\", \
             \"applies_when\": [\"duplicate contacts\"], \"not_when\": [\"no contacts\"], \
             \"inputs\": \"contacts\", \"outputs\": \"deduped\", \
             \"cost_class\": \"cheap\", \"dependencies\": [\"resolve\"], \"license\": \"mit\", \
             \"donor\": \"operator\", \"tests\": [\"two dupes collapse to one\"], \
             \"version\": \"1.0.0\", \"rationale\": \"reused across campaigns\"}",
        );
        let backend = playbook(vec![
            propose,
            ScriptedResponse::text("{\"pass\": true, \"rationale\": \"contract matches\"}"),
        ]);
        let out = backend
            .propose("deduped contact lists from the campaign")
            .await
            .unwrap();
        assert_eq!(out["verdict"], serde_json::json!("pass"));
        assert_eq!(out["published"], serde_json::json!(true));
    }

    #[tokio::test]
    async fn empty_inputs_are_rejected_before_any_model_call() {
        let backend = playbook(vec![]);
        assert!(backend.consult("  ", 5).await.is_err());
        assert!(backend.propose("  ").await.is_err());
    }
}
