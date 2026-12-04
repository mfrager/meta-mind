//! Perf: activation p95 < 300 ms; a 500-region corpus constructs inside the
//! 20-minute budget; large-corpus staging stays linear.

mod common;

use std::path::Path;
use std::time::Instant;

use mm_knowledge_frame::ingest::stage_corpus;
use mm_knowledge_frame::{
    ActivationService, KnowledgeConfig, RepresentationPolicy, SourceCorpus, SourceDoc, SourceIndex,
};

#[test]
fn activation_p95_under_three_hundred_ms() {
    let (index, model) = common::published_fixture();
    let service = ActivationService::new(KnowledgeConfig::default());
    let queries = [
        "How long is ledger retention?",
        "What does eviction require?",
        "Which service handles rotation?",
        "What happens on legal hold?",
        "Do keys roll?",
        "How often does archive compaction run?",
    ];
    let mut durations = Vec::new();
    for round in 0..120 {
        let query = queries[round % queries.len()];
        let started = Instant::now();
        let bundle = service.activate(&model, &index, query).expect("activate");
        durations.push(started.elapsed());
        assert!(bundle.budget_used <= 24_000);
    }
    durations.sort();
    let p95 = durations[durations.len() * 95 / 100];
    assert!(
        p95.as_millis() < 300,
        "activation p95 was {p95:?} over {} runs",
        durations.len()
    );
}

#[test]
fn five_hundred_region_corpus_constructs_under_budget() {
    let mut text = String::new();
    for index in 0..500 {
        text.push_str(&format!("# Section {index}\n\n"));
        text.push_str(&format!(
            "Component {index} requires an owner from the platform team.\n\n"
        ));
        text.push_str(&format!(
            "Component {index} stores its state in the shared ledger.\n\n"
        ));
    }
    let corpus = SourceCorpus::new(
        "big-spec",
        "v1",
        vec![SourceDoc {
            id: "big.md".into(),
            title: "Big Spec".into(),
            text,
        }],
    )
    .expect("corpus");
    let started = Instant::now();
    let index = SourceIndex::build(&corpus).expect("index");
    let (model, report) = mm_knowledge_frame::construct(
        &index,
        RepresentationPolicy::initial(&index.version),
        &KnowledgeConfig::default(),
    );
    let elapsed = started.elapsed();
    assert_eq!(report.regions, 500);
    assert!(model.units.len() >= 1_000);
    assert!(
        elapsed.as_secs() < 20 * 60,
        "500-page construct took {elapsed:?}"
    );
    let audit = mm_knowledge_frame::audit(&model, &index);
    assert!(audit.unsupported.is_empty());
}

#[test]
fn staging_two_hundred_documents_is_linear() {
    let dir = tempfile::tempdir().expect("tempdir");
    let docs: Vec<SourceDoc> = (0..200)
        .map(|index| SourceDoc {
            id: format!("doc{index}.md"),
            title: format!("Document {index}"),
            text: format!(
                "# Document {index}\n\nDocument {index} describes retention for shard {index}.\n\nDocument {index} is reviewed monthly.\n"
            ),
        })
        .collect();
    let corpus = SourceCorpus::new("staging", "v1", docs).expect("corpus");
    let started = Instant::now();
    stage_corpus(dir.path(), &corpus).expect("stage");
    let elapsed = started.elapsed();
    let count = std::fs::read_dir(dir.path().join("source"))
        .expect("source dir")
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "md"))
        .count();
    assert_eq!(count, 200);
    assert!(elapsed.as_secs() < 60, "staging took {elapsed:?}");
    assert!(Path::new(&dir.path().join("source").join("manifest.json")).is_file());
}
