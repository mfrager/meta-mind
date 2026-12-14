//! Phase 1 seed catalog (Tool + Code families first).
//!
//! Descriptions are written for model comprehension: capability,
//! applies-when, not-when, inputs/outputs, cost class. They are never
//! tuned to defeat a deterministic prefilter — relevance is an LLM
//! applicability judgment over the whole library (HEELO §6), with
//! deterministic retrieval as a scaling fallback only.

use mm_primitive_core::{
    InterfaceDescriptor, PrimitiveDescriptor, PrimitiveFamily, PrimitiveId, PrimitiveVersion,
    Provenance, ValidationProfileId,
};

/// Phase 1 (HEELO output-visibility, finding 13): the judged artifact is
/// `summary` plus every directed `messages[].payload` in order — never the
/// summary alone. Catalog outputs declare both so COMPOSE routing and VERIFY
/// judge the same contract the executor produces.
const OUTPUTS_JSON: &str = "{\"summary\":\"string\",\"messages\":[{\"to\":\"string\",\"kind\":\"string\",\"payload\":\"string\"}]}";
const SEED: &[(&str, PrimitiveFamily, &str, &str, &str)] = &[
    (
        "plan",
        PrimitiveFamily::Tool,
        "plans a request into ordered steps; produces an execution plan",
        "decomposing a multi-part request into an ordered step list",
        "grounded computation over provided numbers or source text",
    ),
    (
        "render",
        PrimitiveFamily::Code,
        "renders a page or document from a brief",
        "producing a page or document artifact from a short brief",
        "answering a question with no artifact to produce",
    ),
    (
        "post",
        PrimitiveFamily::Tool,
        "posts content to a channel under per-channel rules",
        "publishing prepared content to a named channel",
        "drafting content with no channel to publish to",
    ),
    (
        "attribute",
        PrimitiveFamily::Tool,
        "attributes clicks or events to contacts; joins links and events",
        "joining event/link data to contact records",
        "requests with no events, links, or contacts involved",
    ),
    (
        "resolve",
        PrimitiveFamily::Tool,
        "resolves contacts or identifiers to canonical records",
        "canonicalizing a contact or identifier reference",
        "requests with no identity or reference to resolve",
    ),
    (
        "send",
        PrimitiveFamily::Tool,
        "sends a sequenced message subject to consent and suppression",
        "delivering a message sequence to a consenting recipient",
        "suppressed recipients or content that was never drafted",
    ),
    (
        "extract",
        PrimitiveFamily::Code,
        "extracts typed fields from a document or mail",
        "pulling typed fields out of a provided document",
        "requests with no source document to extract from",
    ),
    (
        "check",
        PrimitiveFamily::Tool,
        "checks arithmetic totals and rule tiers; pass or hold",
        "verifying arithmetic totals or tier rules over given numbers",
        "requests with no numbers, totals, or tiers to verify",
    ),
    (
        "summarize",
        PrimitiveFamily::Tool,
        "summarizes source text into a timeline or brief",
        "condensing provided source text into a timeline or brief",
        "requests with no source text to condense",
    ),
];

fn descriptor(
    name: &str,
    family: PrimitiveFamily,
    capability: &str,
    applies_when: &str,
    not_when: &str,
) -> PrimitiveDescriptor {
    PrimitiveDescriptor {
        id: PrimitiveId::new(),
        name: name.into(),
        description: format!(
            "{capability}. Applies when {applies_when}; not when {not_when}. \
             Inputs: {{\"request\": \"string\"}}. Outputs: {OUTPUTS_JSON}. Cost: cheap. \
             Judged artifact: summary plus every message payload, in order."
        ),
        family,
        version: PrimitiveVersion::new(1, 0, 0),
        interface: InterfaceDescriptor {
            capability: capability.into(),
            applies_when: vec![applies_when.into()],
            not_when: vec![not_when.into()],
            inputs: "{\"request\":\"string\"}".into(),
            outputs: OUTPUTS_JSON.into(),
            cost_class: "cheap".into(),
        },
        resources: vec![],
        dependencies: vec![],
        constraints: vec![],
        validation_profile: ValidationProfileId("serve-seed".into()),
        provenance: Provenance {
            donor: "mm-serve seed catalog".into(),
            license: "private".into(),
            validation_run: None,
            // Provisional bootstrap data until an independent VALIDATE pass
            // (Phase 3) publishes a validation report for this entry.
        },
        withdrawn: false,
    }
}

/// The seeded catalog (order is presentation order only, not priority).
#[must_use]
pub fn catalog_descriptors() -> Vec<PrimitiveDescriptor> {
    SEED.iter()
        .map(|(name, family, capability, applies_when, not_when)| {
            descriptor(name, *family, capability, applies_when, not_when)
        })
        .collect()
}

/// Names in catalog order (for the prompt fragment and tests).
#[must_use]
pub fn catalog_names() -> Vec<String> {
    SEED.iter().map(|(name, ..)| (*name).to_owned()).collect()
}

/// Tool description for the system prompt: what the playbook is, what its
/// operations return, and when calling tends to help. Descriptive only —
/// no prescribed workflow, no step order, no reminders. The catalog itself
/// stays out of the prompt; entries arrive at runtime through consult.
#[must_use]
pub fn playbook_fragment() -> String {
    String::from(
        "The playbook is a shared library of reusable procedures. Each entry states what it does, \
         when it applies, when it does not, and its inputs, outputs, and cost. Entries marked \
         validated passed independent review; provisional entries are bootstrap data and need care.\n\
         consult with a short description of the task returns the closest entries; inspect with a \
         name returns one entry in full. Judge fit yourself from the returned cards: the shortlist \
         is text overlap only.\n\
         After completing work worth reusing, propose with a description of what was done returns \
         a validation report; only a passing report publishes a new entry. propose writes to the \
         shared library and requires confirm:true.\n",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn names_are_unique_and_ordered() {
        let names = catalog_names();
        assert_eq!(names.len(), SEED.len());
        let unique: HashSet<_> = names.iter().collect();
        assert_eq!(unique.len(), names.len());
        assert_eq!(names[0], "plan");
    }

    #[test]
    fn descriptors_register_cleanly_with_empty_resources() {
        use std::sync::Arc;
        let store = Arc::new(mm_primitive_registry::ArtifactStore::new());
        let registry = mm_primitive_registry::PrimitiveRegistry::new(store);
        for descriptor in catalog_descriptors() {
            registry.register(descriptor).unwrap();
        }
        assert_eq!(
            registry
                .search(&mm_primitive_registry::SearchFilter::default())
                .len(),
            SEED.len()
        );
    }

    #[test]
    fn descriptors_carry_model_comprehension_fields() {
        for descriptor in catalog_descriptors() {
            assert!(
                !descriptor.interface.applies_when.is_empty(),
                "{} missing applies_when",
                descriptor.name
            );
            assert!(
                !descriptor.interface.not_when.is_empty(),
                "{} missing not_when",
                descriptor.name
            );
            assert!(
                descriptor.description.contains("Applies when"),
                "{} description not model-facing",
                descriptor.name
            );
        }
    }

    #[test]
    fn no_prefilter_tuning_hack_remains() {
        let source = include_str!("primitive_catalog.rs");
        let lowered = source.to_lowercase();
        // Built via concat so the literals never appear verbatim in this
        // file (include_str scans the test itself).
        for banned in [
            concat!("av", "oid"),
            concat!("stop", "word"),
            concat!("not", "ably"),
        ] {
            assert!(
                !lowered.contains(banned),
                "prefilter-tuning hack still present"
            );
        }
    }

    #[test]
    fn declared_outputs_match_the_judged_contract() {
        // Phase 1 (finding 13): every seed descriptor must declare both
        // `summary` and `messages` outputs — the judged artifact is summary
        // plus every message payload, never the summary alone.
        for descriptor in catalog_descriptors() {
            let outputs: serde_json::Value =
                serde_json::from_str(&descriptor.interface.outputs).expect("outputs JSON");
            assert!(
                outputs.get("summary").is_some(),
                "{} outputs missing summary",
                descriptor.name
            );
            assert!(
                outputs.get("messages").is_some(),
                "{} outputs missing messages (summary-only skew)",
                descriptor.name
            );
            assert!(
                descriptor.description.contains("Judged artifact"),
                "{} description missing judged-artifact line",
                descriptor.name
            );
        }
    }
    #[test]
    fn fragment_describes_the_playbook_without_host_story() {
        let fragment = playbook_fragment();
        assert!(fragment.contains("playbook"));
        assert!(fragment.contains("consult"));
        assert!(fragment.contains("inspect"));
        assert!(fragment.contains("propose"));
        assert!(fragment.contains("confirm:true"));
        // The catalog itself stays out of the prompt: entries arrive at
        // runtime through consult, so no entry name is listed here.
        for name in catalog_names() {
            assert!(!fragment.contains(&name), "{name} leaked into the prompt");
        }
        assert!(
            fragment.lines().count() <= 30,
            "keep the static prefix small"
        );
        assert!(
            !fragment.contains("host-composed") && !fragment.contains("host decides"),
            "fragment must not prescribe host-composed workflow"
        );
    }
}
