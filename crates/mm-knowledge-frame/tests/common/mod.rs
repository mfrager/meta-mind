//! Shared fixture: a small retention/keys specification with a contradiction,
//! a buried appendix exception, a negative claim, and unrelated sections that
//! act as distractors.
//!
//! Sections are hand-written so expected answers are checkable; the
//! distractor document is generated deterministically to give retrieval a
//! realistic pool to sort through.

#![allow(dead_code)]

use mm_knowledge_frame::{
    commit_revision, self_learn, task_learn, GroundingGate, GuidanceTask, KnowledgeConfig,
    PolicyStore, PreservationGate, RepresentationPolicy, SourceCorpus, SourceDoc, SourceIndex,
    SourceModel,
};

pub const NOW: u64 = 1_767_225_600;

fn doc(id: &str, title: &str, body: &str) -> SourceDoc {
    SourceDoc {
        id: id.into(),
        title: title.into(),
        text: body.into(),
    }
}

const SPEC: &str = "\
# Ledger Retention

**Ledger** retention is 90 days by default.

**Ledger** entries are immutable once written.

**Archive** stores cold segments for seven years.

## Eviction

Eviction requires an approved ticket from the **Steward**.

Eviction happens by renaming the active segment.

Anonymous reads are not permitted.

Retention is extended except for audit segments.

Audit segments are retained for seven years unless legal hold applies.

## Archival

Archive compaction runs weekly by an operator job.

Compaction preserves the citation chain.

The **Archive** supersedes the **Ledger** for cold reads.

## Notes

Notes describe operational habits for the team.

Every note is reviewed by the **Steward** each quarter.

Notes stay in the shared workspace.

Keys roll.

If held.
";

const APPENDIX: &str = "\
# Appendix A: Latency

Latency targets are recorded in the service catalogue.

The catalogue is refreshed by the platform team.

Dashboards show latency per region.

# Appendix B: Special Cases

The **Steward** may grant a one-time extension when a regulator requests it.

Deletion is never immediate; the marker stays visible.

Extensions are recorded in the audit trail.
";

const OPS: &str = "\
# Key Rotation

Rotation runs through the **Keyring** service.

Keys rotate every 30 days.

An operator must acknowledge each rotation.

The **Keyring** depends on the **Ledger** for audit evidence.

## Escalation

Escalation goes through the on-call channel.

The **Steward** owns escalation for audit incidents.

Incidents close only if the audit trail is intact.
";

const POLICY: &str = "\
# Deletion Policy

The **Ledger** keeps 90 days of history.

The **Ledger** does not keep 30 days of history.

Deletion requests are logged by the **Steward**.

A deletion marker is visible until the case closes.

## Legal Hold

Legal hold blocks deletion until counsel clears the case.

A hold never expires while a case is open.

Only counsel clears a hold.

Sealed cases keep their markers.

If sealed.

## Holds Review

Hold reviews happen monthly by the compliance desk.

Legal hold survives a region failover.

Counsel reviews each hold every quarter.
";

/// The hand-written corpus (five documents).
#[must_use]
pub fn spec_corpus() -> SourceCorpus {
    let mut docs = vec![
        doc("spec.md", "Retention Specification", SPEC),
        doc("appendix.md", "Specification Appendix", APPENDIX),
        doc("ops.md", "Operations Guide", OPS),
        doc("policy.md", "Deletion Policy", POLICY),
    ];
    docs.push(doc("distractors.md", "Operational Notes", &distractors()));
    SourceCorpus::new("retention-spec", "2026-11-30", docs).expect("corpus")
}

/// Generated distractor sections: they share vocabulary with the real
/// sections but never answer a guidance question.
fn distractors() -> String {
    let mut text = String::from("# Operational Notes\n\n");
    for index in 0..20 {
        text.push_str(&format!("## Note {index}\n\n"));
        text.push_str(&format!(
            "Note {index} discusses ledger retention in general terms.\n\n"
        ));
        text.push_str(&format!(
            "Note {index} mentions audit segments without stating a duration.\n\n"
        ));
        text.push_str(&format!(
            "Note {index} references key rotation as background context.\n\n"
        ));
    }
    text
}

/// Guidance tasks used for task-guided learning.
#[must_use]
pub fn guidance_tasks() -> Vec<GuidanceTask> {
    vec![
        task("g1", "How long is ledger retention?", "90 days"),
        task("g2", "What does eviction require?", "approved ticket"),
        task("g3", "Are anonymous reads permitted?", "not permitted"),
        task("g4", "What is the retention exception?", "audit segments"),
        task(
            "g5",
            "How does eviction happen?",
            "renaming the active segment",
        ),
        task("g6", "How long are audit segments retained?", "seven years"),
        task("g7", "Which service handles rotation?", "Keyring"),
        task("g8", "How often does archive compaction run?", "weekly"),
        task("g9", "What happens on legal hold?", "blocks deletion"),
        task("g10", "Who approves eviction?", "Steward"),
        task("g11", "Do keys roll?", "keys roll"),
    ]
}

/// Held-out questions never shown to learning, split by region class.
///
/// `touched` regions are revised by TaskLearn in the fixture; `untouched`
/// regions are not.
#[must_use]
pub fn heldout_tasks() -> Vec<(GuidanceTask, bool)> {
    vec![
        (task("h1", "When do keys rotate?", "every 30 days"), false),
        (
            task(
                "h2",
                "What does the keyring depend on?",
                "Ledger audit evidence",
            ),
            false,
        ),
        (
            task("h3", "What shows latency per region?", "Dashboards"),
            false,
        ),
        (task("h4", "Who reviews each legal hold?", "Counsel"), false),
        (task("h5", "Do keys roll?", "keys roll"), true),
        (
            task("h6", "What do notes describe?", "operational habits"),
            true,
        ),
        (
            task("h7", "Who reviews every note?", "Steward each quarter"),
            true,
        ),
        (task("h8", "Where do notes stay?", "shared workspace"), true),
    ]
}

fn task(id: &str, question: &str, expected: &str) -> GuidanceTask {
    GuidanceTask {
        id: id.into(),
        question: question.into(),
        expected_answer: expected.into(),
        regions: Vec::new(),
    }
}

/// Build index → construct → self-learn → task-learn (uncommitted result).
#[must_use]
pub fn learn_fixture() -> (
    SourceIndex,
    SourceModel,
    mm_knowledge_frame::ConstructReport,
    mm_knowledge_frame::SelfLearnReport,
    mm_knowledge_frame::TaskLearnReport,
) {
    let corpus = spec_corpus();
    let index = SourceIndex::build(&corpus).expect("index");
    let config = KnowledgeConfig::default();
    let policy = RepresentationPolicy::initial(&index.version);
    let (draft, construct_report) = mm_knowledge_frame::construct(&index, policy, &config);
    let grounding = GroundingGate::new(config.grounding_require_span);
    let (draft, self_report) = self_learn(&draft, &index, &config, &grounding);
    let preservation = PreservationGate::new(config.preservation_block_on_loss);
    let (model, task_report) = task_learn(
        &draft,
        &index,
        &guidance_tasks(),
        &config,
        &grounding,
        &preservation,
        NOW,
    )
    .expect("task learn");
    (index, model, construct_report, self_report, task_report)
}

/// Publish a learned model through the revision path.
#[must_use]
pub fn publish(model: &SourceModel, index: &SourceIndex) -> SourceModel {
    if model.is_committed() {
        return model.clone();
    }
    let config = KnowledgeConfig::default();
    let grounding = GroundingGate::new(config.grounding_require_span);
    let preservation = PreservationGate::new(config.preservation_block_on_loss);
    // Re-commit the current unit set: the commit records the publication.
    let (published, _report) = commit_revision(
        &SourceModel {
            commit: None,
            ..model.clone()
        },
        index,
        model.units.clone(),
        &grounding,
        &preservation,
        NOW,
    )
    .expect("publish");
    published
}

/// Learned and published fixture.
#[must_use]
pub fn published_fixture() -> (SourceIndex, SourceModel) {
    let (index, model, _, _, _) = learn_fixture();
    (index.clone(), publish(&model, &index))
}

/// Policy store seeded with the fixture policy.
#[must_use]
pub fn policy_store(index: &SourceIndex) -> PolicyStore {
    let mut store = PolicyStore::new();
    store.publish(
        &index.source_id,
        RepresentationPolicy::initial(&index.version),
    );
    store
}
