//! P3 RDF increment (§13.18): `ToolVersion` fields, `Session` for
//! clarification, `UsageRecord` for execution.
//!
//! Graphs follow §13.18's layout: tool descriptors join the P2 catalog in
//! `urn:mm:graph:prim:catalog` (so Q1/Q2/Q5 selection sees tools);
//! clarification sessions live in `urn:mm:graph:prim:task`; per-execution
//! usage lands in `urn:mm:graph:prim:usage`. Quad constructors are
//! deterministic (hash-stable goldens); shape coverage: tool descriptors
//! carry a `descriptorHash` (S8: hash present on the described resource),
//! sessions scope question + partials to one session id (S13: one task
//! scope), usage records declare a scope with non-negative numerics (S18).

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, Term};

use mm_primitive_core::UsageRecord;

use crate::schema::ToolSchema;
use crate::session::{SessionId, ToolSession};

/// Catalog graph: tool descriptors sit beside P2's primitive records.
pub const CATALOG_GRAPH: &str = "urn:mm:graph:prim:catalog";
/// Task graph: clarification sessions.
pub const TASK_GRAPH: &str = "urn:mm:graph:prim:task";
/// Usage graph: per-execution usage records.
pub const USAGE_GRAPH: &str = "urn:mm:graph:prim:usage";

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";

fn iri(value: &str) -> Term {
    Term::Iri(Id::new(value).expect("valid IRI"))
}

fn literal(value: &str) -> Term {
    Term::string(value)
}

fn predicate(local: &str) -> Id {
    Id::new(format!("urn:mm:{local}")).expect("valid IRI")
}

fn graph(name: &str) -> GraphName {
    GraphName::Iri(Id::new(name).expect("valid IRI"))
}

fn literal_text(term: &Term) -> Option<&str> {
    match term {
        Term::Literal(literal) => Some(&literal.value),
        Term::Iri(_) | Term::BlankNode(_) => None,
    }
}

/// Canonical sha256 of a tool schema (S8: the described resource carries a
/// hash; golden tests pin it).
#[must_use]
pub fn descriptor_hash(schema: &ToolSchema) -> String {
    use sha2::{Digest, Sha256};
    let canonical = serde_json::to_string(schema).expect("tool schema serializes");
    format!("{:x}", Sha256::digest(canonical.as_bytes()))
}

/// Project one tool version into catalog quads (deterministic order).
///
/// Subject: `urn:mm:tool:<name>:<version>`. Version is assigned at
/// admission (the schema itself carries no version field); the ledger's
/// admitted version is the version recorded here.
#[must_use]
pub fn tool_quads(name: &str, version: &str, schema: &ToolSchema) -> Vec<Quad> {
    let graph = graph(CATALOG_GRAPH);
    let subject = Term::Iri(Id::new(format!("urn:mm:tool:{name}:{version}")).expect("valid IRI"));
    let mut quads = vec![
        Quad::in_graph(
            subject.clone(),
            predicate("type"),
            iri("urn:mm:ToolVersion"),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("name"),
            literal(&schema.name),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("version"),
            literal(version),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("description"),
            literal(&schema.description),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("returns"),
            literal(&schema.returns),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("sideEffects"),
            literal(&format!("{:?}", schema.side_effects).to_lowercase()),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("descriptorHash"),
            literal(&descriptor_hash(schema)),
            graph.clone(),
        ),
    ];
    for param in &schema.parameters {
        quads.push(Quad::in_graph(
            subject.clone(),
            predicate("param"),
            literal(&format!(
                "{}:{}:{}",
                param.name,
                format!("{:?}", param.param_type).to_lowercase(),
                if param.required {
                    "required"
                } else {
                    "optional"
                },
            )),
            graph.clone(),
        ));
    }
    quads.push(Quad::in_graph(
        subject,
        Id::new(RDF_TYPE).expect("valid IRI"),
        iri("urn:mm:ToolVersion"),
        graph,
    ));
    quads
}

/// Persistable clarification snapshot (no `Instant`: epoch seconds only).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SessionSnapshot {
    /// Session id.
    pub id: String,
    /// Tool awaiting the answer.
    pub tool: String,
    /// The precise question asked.
    pub question: String,
    /// Partial (already-grounded) arguments, kept bound across resume.
    pub partial: serde_json::Value,
    /// Seconds since the Unix epoch when the session was opened.
    pub opened_epoch_s: u64,
}

impl From<&ToolSession> for SessionSnapshot {
    fn from(session: &ToolSession) -> Self {
        Self {
            id: session.id.0.clone(),
            tool: session.tool.clone(),
            question: session.question.clone(),
            partial: session.partial.clone(),
            opened_epoch_s: session.opened_epoch_s,
        }
    }
}

/// Project one clarification session into task-graph quads (S13: question +
/// partials scoped to a single session id).
#[must_use]
pub fn session_quads(snapshot: &SessionSnapshot) -> Vec<Quad> {
    let graph = graph(TASK_GRAPH);
    let subject =
        Term::Iri(Id::new(format!("urn:mm:tool:session:{}", snapshot.id)).expect("valid IRI"));
    vec![
        Quad::in_graph(
            subject.clone(),
            predicate("type"),
            iri("urn:mm:ToolSession"),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("session"),
            literal(&snapshot.id),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("tool"),
            literal(&snapshot.tool),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("question"),
            literal(&snapshot.question),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("partial"),
            literal(&snapshot.partial.to_string()),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("openedEpoch"),
            literal(&snapshot.opened_epoch_s.to_string()),
            graph.clone(),
        ),
        Quad::in_graph(
            subject,
            Id::new(RDF_TYPE).expect("valid IRI"),
            iri("urn:mm:ToolSession"),
            graph,
        ),
    ]
}

/// Decode session snapshots from reloaded task-graph quads. Unknown or
/// malformed subjects are skipped (fail closed: a session that cannot be
/// decoded cannot be resumed).
#[must_use]
pub fn decode_sessions(quads: &[Quad]) -> Vec<SessionSnapshot> {
    use std::collections::BTreeMap;
    let mut by_subject: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for quad in quads {
        let Term::Iri(subject) = &quad.subject else {
            continue;
        };
        let key = subject.as_str().to_string();
        let Some(id) = key.strip_prefix("urn:mm:tool:session:") else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        if let Some(text) = literal_text(&quad.object) {
            by_subject
                .entry(key)
                .or_default()
                .insert(quad.predicate.as_str().to_string(), text.to_string());
        }
    }
    let mut snapshots = Vec::new();
    for (subject, fields) in by_subject {
        let Some(id) = subject.strip_prefix("urn:mm:tool:session:") else {
            continue;
        };
        let (Some(tool), Some(question), Some(partial), Some(opened)) = (
            fields.get("urn:mm:tool"),
            fields.get("urn:mm:question"),
            fields.get("urn:mm:partial"),
            fields.get("urn:mm:openedEpoch"),
        ) else {
            continue;
        };
        let Ok(partial) = serde_json::from_str(partial) else {
            continue;
        };
        let Ok(opened_epoch_s) = opened.parse::<u64>() else {
            continue;
        };
        snapshots.push(SessionSnapshot {
            id: id.to_string(),
            tool: tool.clone(),
            question: question.clone(),
            partial,
            opened_epoch_s,
        });
    }
    snapshots
}

/// One execution's usage record for the usage graph (S18: scope declared,
/// numerics non-negative — enforced by `u64` fields).
#[derive(Debug, Clone)]
pub struct ExecutionUsage {
    /// Invocation scope (`composition` or `execution`).
    pub scope: String,
    /// Tool name.
    pub tool: String,
    /// Admitted schema version.
    pub version: String,
    /// Step outcome (`ok`, `clarification`, `failed`, ...).
    pub status: String,
    /// Latency in milliseconds.
    pub latency_ms: u64,
    /// Cost record.
    pub usage: UsageRecord,
}

/// Project one execution's usage into usage-graph quads.
#[must_use]
pub fn usage_quads(record: &ExecutionUsage, execution_id: &str) -> Vec<Quad> {
    let graph = graph(USAGE_GRAPH);
    let subject =
        Term::Iri(Id::new(format!("urn:mm:tool:execution:{execution_id}")).expect("valid IRI"));
    let numeric = |name: &str, value: u64| {
        Quad::in_graph(
            subject.clone(),
            predicate(name),
            literal(&value.to_string()),
            graph.clone(),
        )
    };
    let mut quads = vec![
        Quad::in_graph(
            subject.clone(),
            predicate("type"),
            iri("urn:mm:UsageRecord"),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("scope"),
            literal(&record.scope),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("tool"),
            literal(&record.tool),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("version"),
            literal(&record.version),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("status"),
            literal(&record.status),
            graph.clone(),
        ),
        Quad::in_graph(
            subject.clone(),
            predicate("latencyMs"),
            literal(&record.latency_ms.to_string()),
            graph.clone(),
        ),
        numeric("modelCalls", record.usage.model_calls),
        numeric("inputTokens", record.usage.input_tokens),
        numeric("outputTokens", record.usage.output_tokens),
        numeric("costMicros", record.usage.cost_micros),
        numeric("wallMs", record.usage.wall_ms),
        numeric("executions", record.usage.executions),
    ];
    quads.push(Quad::in_graph(
        subject,
        Id::new(RDF_TYPE).expect("valid IRI"),
        iri("urn:mm:UsageRecord"),
        graph,
    ));
    quads
}

/// Restore a snapshot into a live session (used after reload).
#[must_use]
pub fn restored_session(snapshot: &SessionSnapshot, opened: std::time::Instant) -> ToolSession {
    ToolSession {
        id: SessionId(snapshot.id.clone()),
        tool: snapshot.tool.clone(),
        question: snapshot.question.clone(),
        partial: snapshot.partial.clone(),
        opened_epoch_s: snapshot.opened_epoch_s,
        opened,
    }
}
