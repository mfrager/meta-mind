//! RDF schedule persistence under the protected scheduler namespace.

use std::collections::BTreeMap;

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, QuadPattern, Term};

use crate::error::TalkError;
use crate::rdf::RdfStore;
use crate::runtime::{TaskId, TaskKind};
use crate::scheduler::schedule::{Schedule, ScheduleHistoryEntry, ScheduleKind};

/// Dedicated graph for persisted schedule definitions and bounded history.
pub const SCHEDULES_GRAPH: &str = "urn:talk:graph:schedules";
const ENTRY_PREFIX: &str = "urn:talk:scheduler:entry:";
const RECORD_PRED: &str = "urn:talk:record";
const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const ENTRY_TYPE: &str = "urn:talk:type:Schedule";
const ID_PRED: &str = "urn:talk:schedule_id";

pub fn persist_schedules(rdf: &RdfStore, schedules: &[Schedule]) -> Result<(), TalkError> {
    let graph = GraphName::Iri(iri(SCHEDULES_GRAPH)?);
    let deletes = rdf
        .raw_store()
        .get(QuadPattern::new().with_graph(graph))
        .map_err(|error| TalkError::Rdf(error.to_string()))?;
    let mut inserts = Vec::new();
    for schedule in schedules {
        inserts.extend(record_quads(schedule)?);
    }
    if deletes.is_empty() && inserts.is_empty() {
        return Ok(());
    }
    rdf.apply_quads_transactional(&deletes, &inserts)
}

pub fn load_schedules(rdf: &RdfStore) -> Result<Vec<Schedule>, TalkError> {
    let graph = GraphName::Iri(iri(SCHEDULES_GRAPH)?);
    let quads = rdf
        .raw_store()
        .get(QuadPattern::new().with_graph(graph))
        .map_err(|error| TalkError::Rdf(error.to_string()))?;
    let mut records: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for quad in &quads {
        let Some(subject) = term_iri(&quad.subject) else {
            return Err(TalkError::Schedule(
                "malformed persisted schedule: subject is not an IRI".into(),
            ));
        };
        if !subject.starts_with(ENTRY_PREFIX) {
            return Err(TalkError::Schedule(format!(
                "malformed persisted schedule: unexpected subject {subject}"
            )));
        }
        if let Some(object) = term_literal(&quad.object) {
            records
                .entry(subject.clone())
                .or_default()
                .insert(quad.predicate.to_string(), object);
        }
    }
    let mut schedules = Vec::with_capacity(records.len());
    for (subject, values) in records {
        let id = values
            .get(ID_PRED)
            .cloned()
            .unwrap_or_else(|| subject.strip_prefix(ENTRY_PREFIX).unwrap_or("").to_string());
        let raw = values.get(RECORD_PRED).ok_or_else(|| {
            TalkError::Schedule(format!(
                "malformed persisted schedule {id}: missing record"
            ))
        })?;
        let value: serde_json::Value = serde_json::from_str(raw).map_err(|error| {
            TalkError::Schedule(format!(
                "malformed persisted schedule {id}: bad JSON: {error}"
            ))
        })?;
        schedules.push(parse_record(&value, &id)?);
    }
    Ok(schedules)
}

fn parse_record(value: &serde_json::Value, fallback_id: &str) -> Result<Schedule, TalkError> {
    let id = value
        .get("id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or(fallback_id)
        .to_string();
    let malformed = |detail: String| {
        TalkError::Schedule(format!("malformed persisted schedule {id}: {detail}"))
    };
    let kind_text = value
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| malformed("missing kind".into()))?;
    let kind = ScheduleKind::parse(kind_text)
        .ok_or_else(|| malformed(format!("invalid kind `{kind_text}`")))?;
    let expression = value
        .get("expression")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| malformed("missing expression".into()))?
        .to_string();
    let timezone = value
        .get("timezone")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| malformed("missing timezone".into()))?
        .to_string();
    let target = value
        .get("target")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| malformed("missing target".into()))?
        .to_string();
    let task_kind_text = value
        .get("task_kind")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| malformed("missing task kind".into()))?;
    let task_kind = TaskKind::parse(task_kind_text)
        .ok_or_else(|| malformed(format!("invalid task kind `{task_kind_text}`")))?;
    let overlap = value
        .get("overlap")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| malformed("missing overlap policy".into()))?
        .to_string();
    let missed_policy = value
        .get("missed_policy")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| malformed("missing missed policy".into()))?
        .to_string();
    let number = |name: &str| value.get(name).and_then(serde_json::Value::as_u64);
    let history = match value.get("history").and_then(serde_json::Value::as_array) {
        Some(items) => {
            let mut parsed = Vec::with_capacity(items.len());
            for item in items {
                parsed.push(parse_history(item, &malformed)?);
            }
            parsed
        }
        None => Vec::new(),
    };
    let schedule = Schedule {
        id: id.clone(),
        kind,
        expression,
        timezone,
        target,
        task_kind,
        model_profile: value
            .get("model_profile")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
        enabled: value
            .get("enabled")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true),
        overlap,
        missed_policy,
        next_run: number("next_run"),
        last_run: number("last_run"),
        last_task_id: value
            .get("last_task_id")
            .and_then(serde_json::Value::as_str)
            .map(TaskId::new),
        queued: number("queued").unwrap_or(0) as u32,
        history,
    };
    schedule.validate()?;
    if schedule.task_kind != crate::scheduler::schedule::task_kind_for_target(&schedule.target)? {
        return Err(malformed(format!(
            "task kind does not match target `{}`",
            schedule.target
        )));
    }
    match schedule.kind {
        ScheduleKind::Cron => {}
        ScheduleKind::At => {
            crate::scheduler::schedule::parse_at(&schedule.expression, &schedule.timezone)?;
        }
        ScheduleKind::In => {
            crate::scheduler::schedule::parse_in_duration(&schedule.expression)?;
        }
    }
    Ok(schedule)
}

fn parse_history(
    value: &serde_json::Value,
    malformed: &impl Fn(String) -> TalkError,
) -> Result<ScheduleHistoryEntry, TalkError> {
    let Some(object) = value.as_object() else {
        return Err(malformed("history entry is not an object".into()));
    };
    let status = object
        .get("status")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| malformed("history entry missing status".into()))?
        .to_string();
    let number = |key: &str| object.get(key).and_then(serde_json::Value::as_u64);
    let text = |key: &str| {
        object
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    };
    Ok(ScheduleHistoryEntry {
        task_id: text("task_id"),
        status,
        started_at: number("started_at"),
        finished_at: number("finished_at"),
        error_code: text("error_code"),
        error: text("error"),
    })
}

fn record_quads(schedule: &Schedule) -> Result<Vec<Quad>, TalkError> {
    let subject = format!("{ENTRY_PREFIX}{}", encode_id(&schedule.id));
    let history: Vec<serde_json::Value> = schedule
        .history
        .iter()
        .map(|entry| {
            serde_json::json!({
                "task_id": entry.task_id,
                "status": entry.status,
                "started_at": entry.started_at,
                "finished_at": entry.finished_at,
                "error_code": entry.error_code,
                "error": entry.error,
            })
        })
        .collect();
    let json = serde_json::json!({
        "id": schedule.id,
        "kind": schedule.kind.as_str(),
        "expression": schedule.expression,
        "timezone": schedule.timezone,
        "target": schedule.target,
        "task_kind": schedule.task_kind.as_str(),
        "model_profile": schedule.model_profile,
        "enabled": schedule.enabled,
        "overlap": schedule.overlap,
        "missed_policy": schedule.missed_policy,
        "next_run": schedule.next_run,
        "last_run": schedule.last_run,
        "last_task_id": schedule.last_task_id.as_ref().map(TaskId::as_str),
        "queued": schedule.queued,
        "history": history,
    });
    Ok(vec![
        make_quad(
            &subject,
            RDF_TYPE,
            Term::Iri(iri(ENTRY_TYPE)?),
            SCHEDULES_GRAPH,
        )?,
        make_quad(
            &subject,
            ID_PRED,
            Term::string(&schedule.id),
            SCHEDULES_GRAPH,
        )?,
        make_quad(
            &subject,
            RECORD_PRED,
            Term::string(json.to_string()),
            SCHEDULES_GRAPH,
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
