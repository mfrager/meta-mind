//! RDF frame graph persistence, loading, and archive retention.

use std::collections::BTreeMap;

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, QuadPattern, Term};

use crate::conversation::frame::{
    ConversationFrame, FrameFact, FrameStatus, NextAction, MAX_CONTEXT_REFS,
};
use crate::error::TalkError;
use crate::rdf::RdfStore;

/// Dedicated graph for persisted conversation frames.
pub const FRAMES_GRAPH: &str = "urn:talk:graph:frames";
const FRAME_PREFIX: &str = "urn:talk:frame:";

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const FRAME_TYPE: &str = "urn:talk:type:Frame";
const ID_PRED: &str = "urn:talk:frame_id";
const SESSION_PRED: &str = "urn:talk:session";
const GOAL_PRED: &str = "urn:talk:goal";
const STATUS_PRED: &str = "urn:talk:status";
const NEXT_PRED: &str = "urn:talk:next";
const KNOWN_PRED: &str = "urn:talk:known";
const MISSING_PRED: &str = "urn:talk:missing";
const PLAN_PRED: &str = "urn:talk:plan";
const TASKS_PRED: &str = "urn:talk:task_ids";
const RESULT_PRED: &str = "urn:talk:result";
const ARCHIVED_PRED: &str = "urn:talk:archived";
const CONTEXT_REFS_PRED: &str = "urn:talk:context_refs";
const CREATED_PRED: &str = "urn:talk:created_at";
const UPDATED_PRED: &str = "urn:talk:updated_at";

/// Persist the complete frame set atomically. All old frame quads are
/// restored if any write fails.
pub fn persist_frames(
    rdf: &RdfStore,
    frames: &[&ConversationFrame],
) -> Result<(), TalkError> {
    let graph = GraphName::Iri(iri(FRAMES_GRAPH)?);
    let deletes = rdf
        .raw_store()
        .get(QuadPattern::new().with_graph(graph))
        .map_err(|error| TalkError::Rdf(error.to_string()))?;
    let mut inserts = Vec::new();
    for frame in frames {
        inserts.extend(frame_quads(frame)?);
    }
    if deletes.is_empty() && inserts.is_empty() {
        return Ok(());
    }
    rdf.apply_quads_transactional(&deletes, &inserts)
}

/// Load all persisted frames from the frame graph. A malformed record fails
/// with a clear error that names the frame or subject.
pub fn load_frames(rdf: &RdfStore) -> Result<Vec<ConversationFrame>, TalkError> {
    let graph = GraphName::Iri(iri(FRAMES_GRAPH)?);
    let quads = rdf
        .raw_store()
        .get(QuadPattern::new().with_graph(graph))
        .map_err(|error| TalkError::Rdf(error.to_string()))?;
    let mut records: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for quad in &quads {
        let Some(subject) = term_iri(&quad.subject) else {
            return Err(TalkError::Frame(
                "malformed persisted frame: subject is not an IRI".into(),
            ));
        };
        if !subject.starts_with(FRAME_PREFIX) {
            return Err(TalkError::Frame(format!(
                "malformed persisted frame: unexpected subject {subject}"
            )));
        }
        let predicate = quad.predicate.to_string();
        let Some(object) = term_literal(&quad.object) else {
            continue;
        };
        records
            .entry(subject)
            .or_default()
            .insert(predicate, object);
    }
    let mut frames = Vec::with_capacity(records.len());
    for (subject, values) in records {
        frames.push(parse_record(&subject, &values)?);
    }
    Ok(frames)
}

fn parse_record(
    subject: &str,
    values: &BTreeMap<String, String>,
) -> Result<ConversationFrame, TalkError> {
    let id = values
        .get(ID_PRED)
        .cloned()
        .unwrap_or_else(|| decode_id(subject.strip_prefix(FRAME_PREFIX).unwrap_or("")));
    let malformed = |detail: String| TalkError::Frame(format!("malformed persisted frame {id}: {detail}"));

    let session_id = values
        .get(SESSION_PRED)
        .cloned()
        .ok_or_else(|| malformed("missing session".into()))?;
    let goal = values
        .get(GOAL_PRED)
        .cloned()
        .ok_or_else(|| malformed("missing goal".into()))?;
    if goal.trim().is_empty() {
        return Err(malformed("empty goal".into()));
    }
    let status_text = values
        .get(STATUS_PRED)
        .ok_or_else(|| malformed("missing status".into()))?;
    let status = FrameStatus::parse(status_text)
        .ok_or_else(|| malformed(format!("invalid status `{status_text}`")))?;
    let next_value: serde_json::Value = values
        .get(NEXT_PRED)
        .ok_or_else(|| malformed("missing next action".into()))
        .and_then(|raw| serde_json::from_str(raw).map_err(|error| malformed(format!("bad next action: {error}"))))?;
    let next = NextAction::from_storage_json(&next_value)
        .ok_or_else(|| malformed("invalid next action".into()))?;

    let known: Vec<FrameFact> = match values.get(KNOWN_PRED) {
        Some(raw) => serde_json::from_str::<Vec<FrameFactJson>>(raw)
            .map_err(|error| malformed(format!("bad known facts: {error}")))?
            .into_iter()
            .map(|fact| FrameFact {
                key: fact.key,
                value: fact.value,
            })
            .collect(),
        None => Vec::new(),
    };
    let missing: Vec<String> = parse_json_list(values.get(MISSING_PRED), "missing", &malformed)?;
    let plan: Vec<String> = parse_json_list(values.get(PLAN_PRED), "plan", &malformed)?;
    let task_ids: Vec<String> = parse_json_list(values.get(TASKS_PRED), "task_ids", &malformed)?;
    let context_refs: Vec<String> =
        parse_json_list(values.get(CONTEXT_REFS_PRED), "context_refs", &malformed)?;
    if context_refs.len() > MAX_CONTEXT_REFS {
        return Err(malformed(format!(
            "{} context references exceed limit {MAX_CONTEXT_REFS}",
            context_refs.len()
        )));
    }
    let result = values.get(RESULT_PRED).cloned();
    let archived = match values.get(ARCHIVED_PRED) {
        Some(raw) => match raw.as_str() {
            "true" => true,
            "false" => false,
            other => return Err(malformed(format!("bad archived flag `{other}`"))),
        },
        None => false,
    };
    let created_at = parse_number(values.get(CREATED_PRED), "created_at", &malformed)?;
    let updated_at = parse_number(values.get(UPDATED_PRED), "updated_at", &malformed)?;

    Ok(ConversationFrame {
        id,
        session_id,
        goal,
        status,
        known,
        missing,
        next,
        plan,
        task_ids,
        result,
        archived,
        context_refs,
        created_at,
        updated_at,
    })
}

#[derive(serde::Deserialize)]
struct FrameFactJson {
    key: String,
    value: String,
}

fn parse_json_list(
    raw: Option<&String>,
    name: &str,
    malformed: &impl Fn(String) -> TalkError,
) -> Result<Vec<String>, TalkError> {
    match raw {
        Some(raw) => serde_json::from_str(raw)
            .map_err(|error| malformed(format!("bad {name}: {error}"))),
        None => Ok(Vec::new()),
    }
}

fn parse_number(
    raw: Option<&String>,
    name: &str,
    malformed: &impl Fn(String) -> TalkError,
) -> Result<u64, TalkError> {
    let raw = raw.ok_or_else(|| malformed(format!("missing {name}")))?;
    raw.parse::<u64>()
        .map_err(|error| malformed(format!("bad {name}: {error}")))
}

fn frame_quads(frame: &ConversationFrame) -> Result<Vec<Quad>, TalkError> {
    let subject = format!("{FRAME_PREFIX}{}", encode_id(&frame.id));
    let known = serde_json::to_string(
        &frame
            .known
            .iter()
            .map(|fact| FrameFactJsonJson {
                key: fact.key.clone(),
                value: fact.value.clone(),
            })
            .collect::<Vec<_>>(),
    )
    .map_err(|error| TalkError::Frame(format!("cannot encode known facts: {error}")))?;
    let list = |items: &[String]| -> Result<String, TalkError> {
        serde_json::to_string(items)
            .map_err(|error| TalkError::Frame(format!("cannot encode frame list: {error}")))
    };
    let next = serde_json::to_string(&frame.next.to_storage_json())
        .map_err(|error| TalkError::Frame(format!("cannot encode next action: {error}")))?;
    Ok(vec![
        make_quad(&subject, RDF_TYPE, Term::Iri(iri(FRAME_TYPE)?))?,
        make_quad(&subject, ID_PRED, Term::string(&frame.id))?,
        make_quad(&subject, SESSION_PRED, Term::string(&frame.session_id))?,
        make_quad(&subject, GOAL_PRED, Term::string(&frame.goal))?,
        make_quad(&subject, STATUS_PRED, Term::string(frame.status.as_str()))?,
        make_quad(&subject, NEXT_PRED, Term::string(next))?,
        make_quad(&subject, KNOWN_PRED, Term::string(known))?,
        make_quad(&subject, MISSING_PRED, Term::string(list(&frame.missing)?))?,
        make_quad(&subject, PLAN_PRED, Term::string(list(&frame.plan)?))?,
        make_quad(
            &subject,
            TASKS_PRED,
            Term::string(list(&frame.task_ids)?),
        )?,
        make_quad(
            &subject,
            ARCHIVED_PRED,
            Term::string(if frame.archived { "true" } else { "false" }),
        )?,
        make_quad(
            &subject,
            CONTEXT_REFS_PRED,
            Term::string(list(&frame.context_refs)?),
        )?,
        make_quad(
            &subject,
            CREATED_PRED,
            Term::string(frame.created_at.to_string()),
        )?,
        make_quad(
            &subject,
            UPDATED_PRED,
            Term::string(frame.updated_at.to_string()),
        )?,
    ])
}

#[derive(serde::Serialize)]
struct FrameFactJsonJson {
    key: String,
    value: String,
}

fn iri(value: &str) -> Result<Id, TalkError> {
    Id::new(value).map_err(|error| TalkError::Rdf(format!("bad IRI {value:?}: {error}")))
}

fn make_quad(subject: &str, predicate: &str, object: Term) -> Result<Quad, TalkError> {
    Ok(Quad {
        subject: Term::Iri(iri(subject)?),
        predicate: iri(predicate)?,
        object,
        graph: GraphName::Iri(iri(FRAMES_GRAPH)?),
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

fn decode_id(encoded: &str) -> String {
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'_' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (
                (bytes[index + 1] as char).to_digit(16),
                (bytes[index + 2] as char).to_digit(16),
            ) {
                out.push(((high << 4) | low) as u8);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn encode_id(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' {
            out.push(byte as char);
        } else {
            out.push_str(&format!("_{byte:02x}"));
        }
    }
    out
}
