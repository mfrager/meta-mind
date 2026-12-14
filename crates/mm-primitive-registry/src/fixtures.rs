//! Fixture primitives (§4 P2 build step 2.5): one deterministic
//! (echo/transform), one model-resident (schema grounding stub), one
//! failing-on-purpose.

use std::sync::Arc;

use mm_primitive_core::{
    envelope::{PrimitiveOutput, ResultEnvelope},
    Evidence, EvidenceId, EvidenceResult, EvidenceSource, EvidenceSubject, InterfaceDescriptor,
    PrimitiveDescriptor, PrimitiveFamily, PrimitiveId, PrimitiveVersion, Provenance, ResourceRef,
    UsageRecord, ValidationProfileId,
};

use crate::artifact::ArtifactStore;

fn resource_ref(store: &ArtifactStore, bytes: &[u8]) -> ResourceRef {
    let hash = store.put(bytes);
    ResourceRef {
        id: "blob".into(),
        version: "1.0.0".into(),
        hash,
        media_type: "application/octet-stream".into(),
        size: bytes.len() as u64,
    }
}

fn base_descriptor(
    name: &str,
    family: PrimitiveFamily,
    capability: &str,
    resource: ResourceRef,
) -> PrimitiveDescriptor {
    PrimitiveDescriptor {
        id: PrimitiveId::new(),
        name: name.into(),
        description: format!("fixture {name}"),
        family,
        version: PrimitiveVersion::new(1, 0, 0),
        interface: InterfaceDescriptor {
            capability: capability.into(),
            applies_when: vec!["fixture inputs".into()],
            not_when: vec!["non-fixture inputs".into()],
            inputs: "{\"input\":\"string\"}".into(),
            outputs: "{\"output\":\"string\"}".into(),
            cost_class: "cheap".into(),
        },
        resources: vec![resource],
        dependencies: vec![],
        constraints: vec![],
        validation_profile: ValidationProfileId("fixture".into()),
        provenance: Provenance {
            donor: "p2-fixtures".into(),
            license: "private".into(),
            validation_run: None,
        },
        withdrawn: false,
    }
}

/// Deterministic echo/transform fixture. Grounds `inputs.input` verbatim.
#[must_use]
pub fn echo_fixture(store: &ArtifactStore) -> (PrimitiveDescriptor, PrimitiveOutput) {
    let descriptor = base_descriptor(
        "echo",
        PrimitiveFamily::Tool,
        "echoes the input string",
        resource_ref(store, b"echo-impl"),
    );
    let output = PrimitiveOutput {
        result: ResultEnvelope::Success,
        summary: Some("echoed".into()),
        messages: vec![],
        artifacts: vec![],
        evidence: vec![EvidenceId::nil()],
        usage: UsageRecord {
            model_calls: 0,
            ..UsageRecord::default()
        },
        session: None,
        producer: descriptor.id,
        evidence_records: vec![Evidence {
            id: EvidenceId::nil(),
            task_id: mm_primitive_core::TaskId::nil(),
            round: 0,
            source: EvidenceSource::TestRunner,
            result: EvidenceResult::Pass,
            subject: EvidenceSubject {
                subject: "echo".into(),
                kind: "artifact".into(),
            },
            command: None,
            exit_code: Some(0),
        }],
        requested_timeout_ms: None,
    };
    (descriptor, output)
}

/// Model-resident schema-grounding stub (assessment-friendly).
#[must_use]
pub fn grounding_fixture(store: &ArtifactStore) -> PrimitiveDescriptor {
    base_descriptor(
        "schema-ground",
        PrimitiveFamily::Tool,
        "grounds typed arguments against a schema",
        resource_ref(store, b"ground-impl"),
    )
}

/// Failing-on-purpose fixture (every envelope variant is producible).
#[must_use]
pub fn failing_fixture(store: &ArtifactStore) -> PrimitiveDescriptor {
    base_descriptor(
        "always-fails",
        PrimitiveFamily::Tool,
        "fails every invocation for adversarial tests",
        resource_ref(store, b"fail-impl"),
    )
}

/// Register all three fixtures into `registry`.
pub fn register_fixtures(
    registry: &crate::registry::PrimitiveRegistry,
    store: &ArtifactStore,
) -> Vec<PrimitiveDescriptor> {
    let (echo, _) = echo_fixture(store);
    let grounding = grounding_fixture(store);
    let failing = failing_fixture(store);
    for descriptor in [&echo, &grounding, &failing] {
        let _ = registry.register(descriptor.clone());
    }
    let _ = Arc::new(store.get("noop"));
    vec![echo, grounding, failing]
}
