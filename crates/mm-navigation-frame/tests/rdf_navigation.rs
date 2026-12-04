//! P9 RDF increment (§13.18): `Need`, `NeedGraph`, `Territory`, `WorkerCard`
//! reload intact, and the demand/activation audit (Q10) and open-need query
//! (Q11) are computed from the graph, not from telemetry.

mod common;

use std::collections::BTreeSet;

use cubecast::core::model::{Quad, QuadPattern, Term};
use cubecast::core::rdf::RdfStore;
use mm_navigation_frame::{
    activation_quads, need_quads, partition, q10_demand_audit, q11_open_needs, task_graph,
    territory_quads, InitialNeed, NavConfig, Resolution, SearchRequest, WorkerCard,
};

async fn quads_for_integration() -> (
    mm_navigation_frame::RunReport,
    Vec<Quad>,
    Vec<Quad>,
    Vec<Quad>,
) {
    let space = common::spec_space();
    let map = partition(&space, 12_000, 4);
    let report = common::run_space(
        &space,
        SearchRequest::new("task-rdf-1", "ledger and hold").with_needs(common::integration_needs()),
        NavConfig::default(),
    )
    .await;
    let task = "task-rdf-1";
    let cards = WorkerCard::cards(&map);
    let territories = territory_quads(task, &map, &cards);
    let needs = need_quads(task, &report.graph, &report.evidence);
    let activations = activation_quads(task, &report.graph);
    (report, territories, needs, activations)
}

fn all_quads(parts: &[&Vec<Quad>]) -> Vec<Quad> {
    parts
        .iter()
        .flat_map(|quads| (*quads).iter().cloned())
        .collect()
}

#[tokio::test]
async fn demand_and_activation_audit_equals_the_run_counters() {
    let (report, territories, needs, activations) = quads_for_integration().await;
    let quads = all_quads(&[&territories, &needs, &activations]);
    let audit = q10_demand_audit(&quads, NavConfig::default().rho);

    assert_eq!(audit.demand, report.demand.demand);
    assert_eq!(audit.routings, report.demand.routings);
    assert_eq!(audit.workers, report.demand.workers);
    assert!(audit.inequality_holds(NavConfig::default().rho));
    assert!(audit.violations.is_empty(), "{:?}", audit.violations);
    assert_eq!(audit.demand, 4);
    assert_eq!(audit.workers, 3);
}

#[tokio::test]
async fn the_graph_reloads_identically() {
    let (report, territories, needs, activations) = quads_for_integration().await;
    let quads = all_quads(&[&territories, &needs, &activations]);
    let store = cubecast::rdf::OxigraphStore::in_memory().expect("store");
    store.insert(&quads).expect("insert");
    let dump = store
        .dump_to_string(cubecast::rdf::RdfFormat::NQuads)
        .expect("dump");
    let fresh = cubecast::rdf::OxigraphStore::in_memory().expect("fresh");
    fresh
        .load_from_slice(
            cubecast::rdf::RdfFormat::NQuads,
            dump.as_bytes(),
            None,
            None,
        )
        .expect("reload");
    let back = fresh
        .get(QuadPattern {
            subject: None,
            predicate: None,
            object: None,
            graph: Some(task_graph()),
        })
        .expect("read");
    assert_eq!(back.len(), quads.len());
    assert_eq!(
        q10_demand_audit(&back, NavConfig::default().rho),
        q10_demand_audit(&quads, NavConfig::default().rho)
    );
    assert_eq!(q11_open_needs(&back), q11_open_needs(&quads));
    assert!(q11_open_needs(&back).is_empty(), "all needs resolved");
    assert_eq!(report.graph.resolved_needs().len(), 4);
}

#[tokio::test]
async fn q11_lists_exactly_the_open_needs() {
    let mut graph = mm_navigation_frame::NeedGraph::seed(
        "task-rdf-2",
        &[
            InitialNeed::new("How long is ledger retention"),
            InitialNeed::new("What does legal hold block"),
        ],
    );
    graph
        .apply(
            mm_navigation_frame::NeedUpdate::Resolve {
                id: "need:1".into(),
                evidence: vec!["ev:one".into()],
            },
            3,
        )
        .expect("resolve");
    graph
        .apply(
            mm_navigation_frame::NeedUpdate::Partial {
                id: "need:2".into(),
                evidence: vec!["ev:two".into()],
                progress: 0.4,
                narrowed: Some("What does legal hold block during deletion".into()),
            },
            3,
        )
        .expect("partial");
    let evidence = vec![
        mm_navigation_frame::evidence("billing", "one", "Ledger retention is 90 days."),
        mm_navigation_frame::evidence("legal", "two", "Legal hold blocks deletion."),
    ];
    let quads = need_quads("task-rdf-2", &graph, &evidence);
    let open = q11_open_needs(&quads);
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].id, "need:2");
    assert_eq!(open[0].resolution, Resolution::Partial);
    assert!(open[0].description.contains("during deletion"));
    assert!(!open[0].evidence.is_empty());
}

#[tokio::test]
async fn rho_violations_and_missing_demand_are_detected_from_the_graph() {
    let (report, territories, needs, activations) = quads_for_integration().await;
    let quads = all_quads(&[&territories, &needs, &activations]);
    let victim = report.graph.needs[0].id.clone();
    let victim_iri = mm_navigation_frame::need_iri("task-rdf-1", &victim);
    let mut extra = Vec::new();
    for routing in 10..14 {
        extra.push(activation_quads(
            "task-rdf-1",
            &mm_navigation_frame::NeedGraph {
                task: "task-rdf-1".into(),
                revision: 0,
                initial_demand: 4,
                needs: vec![mm_navigation_frame::InformationNeed {
                    attempts: vec![mm_navigation_frame::Attempt {
                        routing,
                        territory: "territory:x".into(),
                        evidence: 1,
                        progress: 1.0,
                        actions: 1,
                        empty: false,
                        resolution: Resolution::Unresolved,
                        rationale: "injected".into(),
                        recovery: None,
                    }],
                    ..report.graph.needs[0].clone()
                }],
                changes: Vec::new(),
            },
        ));
    }
    let tampered = all_quads(&[
        &territories,
        &needs,
        &activations,
        &extra[0],
        &extra[1],
        &extra[2],
        &extra[3],
    ]);
    let audit = q10_demand_audit(&tampered, 3);
    assert!(
        audit
            .violations
            .iter()
            .any(|violation| violation.contains("routings")),
        "expected a rho violation for {victim_iri}: {:?}",
        audit.violations
    );
    assert!(!audit.inequality_holds(3));

    // A missing `demandNeed` leaves an activation with no demand: the routing
    // count drops, so the audit no longer matches the recorded run.
    let without_demand: Vec<Quad> = quads
        .iter()
        .filter(|quad| quad.predicate.as_str() != "urn:mm:prim:demandNeed")
        .cloned()
        .collect();
    let orphan = q10_demand_audit(&without_demand, 3);
    assert_eq!(orphan.routings, 0);
    assert!(orphan.routings < report.demand.routings);
}

#[tokio::test]
async fn records_have_types_and_no_blank_nodes() {
    let (_report, territories, needs, activations) = quads_for_integration().await;
    let quads = all_quads(&[&territories, &needs, &activations]);
    assert!(quads
        .iter()
        .all(|quad| !matches!(quad.subject, Term::BlankNode(_))));

    let typed: BTreeSet<String> = quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:prim:type")
        .filter_map(|quad| match &quad.object {
            Term::Iri(id) => Some(id.as_str().to_string()),
            _ => None,
        })
        .collect();
    for required in [
        "urn:mm:prim:NeedGraph",
        "urn:mm:prim:Need",
        "urn:mm:prim:Territory",
        "urn:mm:prim:WorkerCard",
        "urn:mm:prim:Activation",
        "urn:mm:prim:Evidence",
    ] {
        assert!(typed.contains(required), "missing type {required}");
    }

    // Every subject is typed (S2) and every top-level record names its task.
    let subjects: BTreeSet<String> = quads
        .iter()
        .filter_map(|quad| match &quad.subject {
            Term::Iri(id) => Some(id.as_str().to_string()),
            _ => None,
        })
        .collect();
    let typed_subjects: BTreeSet<String> = quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:prim:type")
        .filter_map(|quad| match &quad.subject {
            Term::Iri(id) => Some(id.as_str().to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(subjects, typed_subjects);

    let task_named: BTreeSet<String> = quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:prim:partOfTask")
        .filter_map(|quad| match &quad.subject {
            Term::Iri(id) => Some(id.as_str().to_string()),
            _ => None,
        })
        .collect();
    let top_level: BTreeSet<String> = quads
        .iter()
        .filter(|quad| {
            quad.predicate.as_str() == "urn:mm:prim:type"
                && matches!(
                    &quad.object,
                    Term::Iri(id) if matches!(
                        id.as_str(),
                        "urn:mm:prim:Need"
                            | "urn:mm:prim:NeedGraph"
                            | "urn:mm:prim:Territory"
                            | "urn:mm:prim:WorkerCard"
                            | "urn:mm:prim:Activation"
                            | "urn:mm:prim:Evidence"
                    )
                )
        })
        .filter_map(|quad| match &quad.subject {
            Term::Iri(id) => Some(id.as_str().to_string()),
            _ => None,
        })
        .collect();
    assert!(top_level.is_subset(&task_named));
}

#[test]
fn worker_cards_and_territories_are_graph_records() {
    let space = common::spec_space();
    let map = partition(&space, 12_000, 4);
    let cards = WorkerCard::cards(&map);
    let quads = territory_quads("task-rdf-3", &map, &cards);
    let worker_cards = quads
        .iter()
        .filter(|quad| {
            quad.predicate.as_str() == "urn:mm:prim:type"
                && matches!(&quad.object, Term::Iri(id) if id.as_str() == "urn:mm:prim:WorkerCard")
        })
        .count();
    assert_eq!(worker_cards, map.territories.len());
    let links = quads
        .iter()
        .filter(|quad| quad.predicate.as_str() == "urn:mm:prim:inTerritory")
        .count();
    assert_eq!(links, map.territories.len());
}
