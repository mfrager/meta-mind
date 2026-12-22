//! RDF task history graph persistence.

use std::collections::BTreeMap;

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, QuadPattern, Term};

use crate::error::TalkError;
use crate::rdf::RdfStore;
use crate::runtime::{TaskId, TaskKind, TaskStatus};
use crate::tasks::task::TaskRecord;

/// Dedicated graph for bounded task history and process views.
pub const TASKS_GRAPH: &str = "urn:talk:graph:tasks";
const TASK_PREFIX: &str = "urn:talk:task:";
const RECORD_PRED: &str = "urn:talk:record";
const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const TASK_TYPE: &str = "urn:talk:type:Task";
const ID_PRED: &str = "urn:talk:task_id";

/// Persist the complete task record set atomically.
pub fn persist_tasks(rdf: &RdfStore, records: &[TaskRecord]) -> Result<(), TalkError> {
    let graph = GraphName::Iri(iri(TASKS_GRAPH)?);
    let deletes = rdf
        .raw_store()
        .get(QuadPattern::new().with_graph(graph))
        .map_err(|error| TalkError::Rdf(error.to_string()))?;
    let mut inserts = Vec::new();
    for record in records {
        inserts.extend(record_quads(record)?);
    }
    if deletes.is_empty() && inserts.is_empty() {
        return Ok(());
    }
    rdf.apply_quads_transactional(&deletes, &inserts)
}

/// Load persisted task records. Malformed records fail with a clear error.
pub fn load_tasks(rdf: &RdfStore) -> Result<Vec<TaskRecord>, TalkError> {
    let graph = GraphName::Iri(iri(TASKS_GRAPH)?);
    let quads = rdf
        .raw_store()
        .get(QuadPattern::new().with_graph(graph))
        .map_err(|error| TalkError::Rdf(error.to_string()))?;
    let mut records: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for quad in &quads {
        let Some(subject) = term_iri(&quad.subject) else {
            return Err(TalkError::Task(
                "malformed persisted task: subject is not an IRI".into(),
            ));
        };
        if !subject.starts_with(TASK_PREFIX) {
            return Err(TalkError::Task(format!(
                "malformed persisted task: unexpected subject {subject}"
            )));
        }
        let Some(object) = term_literal(&quad.object) else {
            continue;
        };
        records
            .entry(subject)
            .or_default()
            .insert(quad.predicate.to_string(), object);
    }
    let mut tasks = Vec::with_capacity(records.len());
    for (subject, values) in records {
        let id = values
            .get(ID_PRED)
            .cloned()
            .unwrap_or_else(|| subject.strip_prefix(TASK_PREFIX).unwrap_or("").to_string());
        let malformed = |detail: String| {
            TalkError::Task(format!("malformed persisted task {id}: {detail}"))
        };
        let raw = values
            .get(RECORD_PRED)
            .ok_or_else(|| malformed("missing record".into()))?;
        let value: serde_json::Value = serde_json::from_str(raw)
            .map_err(|error| malformed(format!("bad record JSON: {error}")))?;
        tasks.push(parse_record(&value, &malformed)?);
    }
    Ok(tasks)
}

fn parse_record(
    value: &serde_json::Value,
    malformed: &impl Fn(String) -> TalkError,
) -> Result<TaskRecord, TalkError> {
    let id = value
        .get("id")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| malformed("missing id".into()))?;
    let kind_text = value
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| malformed("missing kind".into()))?;
    let kind = TaskKind::parse(kind_text)
        .ok_or_else(|| malformed(format!("invalid kind `{kind_text}`")))?;
    let status_text = value
        .get("status")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| malformed("missing status".into()))?;
    let status = TaskStatus::parse(status_text)
        .ok_or_else(|| malformed(format!("invalid status `{status_text}`")))?;
    let text_field = |name: &str| {
        value
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    };
    let number = |name: &str| value.get(name).and_then(serde_json::Value::as_u64);
    let bool_field = |name: &str| {
        value
            .get(name)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    };
    Ok(TaskRecord {
        id: TaskId::new(id),
        kind,
        status,
        name: text_field("name").unwrap_or_default(),
        session_id: text_field("session_id"),
        parent_id: text_field("parent_id").map(TaskId::new),
        schedule_id: text_field("schedule_id"),
        model_profile: text_field("model_profile"),
        created_at: number("created_at").unwrap_or(0),
        started_at: number("started_at"),
        finished_at: number("finished_at"),
        updated_at: number("updated_at").unwrap_or(0),
        result: text_field("result"),
        error_code: text_field("error_code"),
        error: text_field("error"),
        protected: bool_field("protected"),
        stage: text_field("stage"),
        cancel_reason: text_field("cancel_reason"),
    })
}

fn record_quads(record: &TaskRecord) -> Result<Vec<Quad>, TalkError> {
    let subject = format!("{TASK_PREFIX}{}", encode_id(record.id.as_str()));
    let json = serde_json::json!({
        "id": record.id.as_str(),
        "kind": record.kind.as_str(),
        "status": record.status.as_str(),
        "name": record.name,
        "session_id": record.session_id,
        "parent_id": record.parent_id.as_ref().map(TaskId::as_str),
        "schedule_id": record.schedule_id,
        "model_profile": record.model_profile,
        "created_at": record.created_at,
        "started_at": record.started_at,
        "finished_at": record.finished_at,
        "updated_at": record.updated_at,
        "result": record.result,
        "error_code": record.error_code,
        "error": record.error,
        "protected": record.protected,
        "stage": record.stage,
        "cancel_reason": record.cancel_reason,
    });
    Ok(vec![
        make_quad(
            &subject,
            RDF_TYPE,
            Term::Iri(iri(TASK_TYPE)?),
            TASKS_GRAPH,
        )?,
        make_quad(
            &subject,
            ID_PRED,
            Term::string(record.id.as_str()),
            TASKS_GRAPH,
        )?,
        make_quad(
            &subject,
            RECORD_PRED,
            Term::string(json.to_string()),
            TASKS_GRAPH,
        )?,
    ])
}

fn encode_id(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn iri(value: &str) -> Result<Id, TalkError> {
    Id::new(value).map_err(|error| TalkError::Rdf(format!("bad IRI {value:?}: {error}")))
}

fn make_quad(subject: &str, predicate: &str, object: Term, graph: &str) -> Result<Quad, TalkError> {
    Ok(Quad {
        subject: Term::Iri(iri(subject)?),
        predicate: iri(predicate)?,
        object,
        graph: GraphName::Iri(iri(graph)?),
    })
}

fn term_iri(term: &Term) -> Option<String> {
    match term {
        Term::Iri(id) => Some(id.to_string()),
        _ => None,
    }
}

fn term_literal(term: &Term) -> Option<String> {
    match term {
        Term::Literal(literal) => Some(literal.value.clone()),
        _ => None,
    }
}
