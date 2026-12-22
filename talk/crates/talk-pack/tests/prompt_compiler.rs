//! Phase 3 prompt compiler: stable prefix cache, dynamic overlay, stability.

mod common;

use common::{open_raw, set, template};
use talk_pack::prompt::compiler::compile;
use talk_pack::prompt::{changed_sections, CompiledPrompt};

fn compile_with(service: &talk_pack::data::DataService) -> CompiledPrompt {
    let snapshot = talk_pack::DataStore::snapshot(service).unwrap();
    compile(&template(), Some(&snapshot))
}

#[test]
fn stable_prefix_unchanged() {
    let (_rdf, service) = open_raw(Some(common::PROMPT));
    assert!(set(&service, "user.name", "Ada").ok);
    assert!(set(&service, "conversation.topic", "Compact RDF Runtime").ok);
    let first = compile_with(&service);
    let second = compile_with(&service);
    assert_eq!(first.stable, second.stable);
    assert_eq!(first.stable_hash, second.stable_hash);

    // A topic change updates only the dynamic overlay.
    assert!(set(&service, "conversation.topic", "Prompt Compilation").ok);
    let changed_topic = compile_with(&service);
    assert_eq!(first.stable, changed_topic.stable);
    assert_eq!(first.stable_hash, changed_topic.stable_hash);
    assert_ne!(first.dynamic, changed_topic.dynamic);
    assert!(changed_topic.dynamic.contains("Prompt Compilation"));
    assert!(!changed_topic.dynamic.contains("Compact RDF Runtime"));
    let changed = changed_sections(&first, &changed_topic);
    assert!(changed.iter().any(|name| name == "dynamic.topic"), "{changed:?}");
    assert!(changed.iter().all(|name| name.starts_with("dynamic.")), "{changed:?}");
}

#[test]
fn dynamic_overlay_has_live_values() {
    let (_rdf, service) = open_raw(Some(common::PROMPT));
    assert!(set(&service, "assistant.name", "Aisling").ok);
    assert!(set(&service, "user.name", "Ada").ok);
    assert!(set(&service, "conversation.context", "RLM Design").ok);
    assert!(set(&service, "conversation.topic", "Compact RDF Runtime").ok);
    assert!(set(&service, "conversation.activity", "Architecture Design").ok);
    assert!(set(&service, "conversation.summary", "Building a recursive agent.").ok);
    assert!(set(&service, "goals.active", "Design the minimal runtime.").ok);

    let compiled = compile_with(&service);
    assert!(compiled.stable.contains("You are Aisling, speaking with Ada."));
    assert!(compiled.dynamic.contains("Context: RLM Design"));
    assert!(compiled.dynamic.contains("Topic: Compact RDF Runtime"));
    assert!(compiled.dynamic.contains("Activity: Architecture Design"));
    assert!(compiled.dynamic.contains("Objective: Design the minimal runtime."));
    assert!(compiled.dynamic.contains("Building a recursive agent."));
    assert!(compiled.dynamic.contains("revision"));

    // Live values update in the overlay while the stable prefix stays fixed.
    assert!(set(&service, "conversation.topic", "Semantic VFS").ok);
    let updated = compile_with(&service);
    assert_eq!(compiled.stable, updated.stable);
    assert!(updated.dynamic.contains("Topic: Semantic VFS"));
    assert!(!updated.dynamic.contains("Topic: Compact RDF Runtime"));
}

#[test]
fn prompt_has_no_unstable_values() {
    let (_rdf, service) = open_raw(Some(common::PROMPT));
    assert!(set(&service, "conversation.topic", "Topic One").ok);
    let first = compile_with(&service);
    // Bump the data revision and change dynamic labels only.
    assert!(set(&service, "conversation.topic", "Topic Two").ok);
    assert!(set(&service, "conversation.activity", "Testing").ok);
    let second = compile_with(&service);

    assert_eq!(first.stable, second.stable);
    assert_eq!(first.stable_hash, second.stable_hash);
    let stable = &first.stable;
    assert!(!stable.contains("CURRENT STATE"), "{stable}");
    assert!(!stable.contains("revision "), "{stable}");
    assert!(!stable.contains("request_id"), "{stable}");
    assert!(!stable.contains("turn_id"), "{stable}");
    assert!(!stable.contains("2026-"), "{stable}");
    assert!(!stable.contains("Topic One"), "{stable}");
    assert!(!stable.contains("Topic Two"), "{stable}");
}

#[test]
fn stable_prefix_includes_stable_data_and_policies_once() {
    let (_rdf, service) = open_raw(Some(common::PROMPT));
    assert!(set(&service, "personality.style", "Curious and candid.").ok);
    assert!(set(&service, "behavior.rule", "Answer briefly.").ok);
    let compiled = compile_with(&service);
    assert!(compiled.stable.contains("personality.style: Curious and candid."));
    assert!(compiled.stable.contains("behavior.rule: Answer briefly."));
    assert_eq!(
        compiled.stable.matches("When new information appears:").count(),
        1
    );
    assert!(compiled.stable.contains("Persistent Learning Policy"));
    assert!(compiled.stable.contains("Read-Only VFS Policy"));
    assert!(compiled.stable.contains("Delegation Policy"));
    assert!(compiled.stable.contains("Frame Planning Policy"));
    assert!(compiled.dynamic.contains("/genome"));
}
