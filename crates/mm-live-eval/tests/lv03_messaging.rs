//! LV-3 — Messaging round-trip (O5).
//!
//! Plan: `design/primitive/primitive_live_eval_plan.md` §3 (LV-3), still on
//! LV-T1 material: the requirement carries the task.json-grounded `who`.
//! Two live residents (`greeter-requester` A, `greeter-worker` B) plus a
//! bystander C that must never be contacted.
//!
//! - `lv03_requirement_delivery`: A emits a `Requirement` to named B (the
//!   model authors the payload text; the harness builds the typed message,
//!   like LV-1's propose/dispose split). The bus delivers verbatim, a
//!   duplicate send is dropped (`Duplicate`), B applies the requirement in a
//!   second live call, and the mailbox shows exactly-once ack. Pass: payload
//!   bytes identical B-side; C untouched.
//! - `lv03_no_latent`: the same round-trip flow, then a latent/KV symbol scan
//!   over the entire live trace (requests, responses, payload, outputs,
//!   serialized messages, mailbox JSONL) plus the committed
//!   `check-no-latent.sh` gate. Each eval runs its own isolated flow so the
//!   evals stay order-independent (4 live calls total, well under budget).
//!
//! Skip contract (§0.7): both tests need `MM_LIVE_EVAL=1` and a configured
//! provider; otherwise they print a typed reason and return.

use std::collections::HashMap;

use mm_live_eval::{
    append_report_eval, complete_text, extract_json, live_gateway, skip_reason, write_fixture,
    LIVE_MODEL, LV03_BUDGET_MICROS,
};
use mm_primitive_core::{
    MessageId, MessageKind, MessagePayload, PrimitiveId, PrimitiveMessage, TaskId,
};
use mm_primitive_messaging::{Mailbox, MessageBus, SendOutcome};

/// The grounded value. It lives only in `task.json`, never in the request
/// text — the requirement must carry it verbatim (O3 on the messaging path).
const WHO: &str = "Ada Lovelace";

const RESIDENT_A: &str = "greeter-requester";
const RESIDENT_B: &str = "greeter-worker";
const BYSTANDER_C: &str = "bystander";

/// Latent/KV transport symbols (mirrors `scripts/check-no-latent.sh`; the
/// `RoPE.*reindex` alternative is covered by a case-insensitive `rope`
/// check — none of these tokens may appear in a live trace).
const LATENT_MARKERS: &[&str] = &[
    "KvCacheHandle",
    "kv_cache",
    "export_kv",
    "import_kv",
    "cross_attention",
    "cross-attention",
    "rope_reindex",
    "position_surgery",
    "shared_weights",
    "shared-weights",
];

fn latent_hit(text: &str) -> Option<String> {
    for marker in LATENT_MARKERS {
        if text.contains(marker) {
            return Some((*marker).into());
        }
    }
    if text.to_lowercase().contains("rope") {
        return Some("rope".into());
    }
    None
}

/// Ask the live model for one JSON object (one repair on parse failure).
/// Returns the parsed JSON plus summed usage.
async fn ask_json(
    gateway: &mm_agentstream::LlmGateway,
    prompt: &str,
    what: &str,
) -> (serde_json::Value, u32, u32, i64) {
    let mut current = prompt.to_string();
    let mut tokens_in = 0u32;
    let mut tokens_out = 0u32;
    let mut cost = 0i64;
    for _ in 1..=2 {
        let response = complete_text(gateway, &current, 0.0)
            .await
            .unwrap_or_else(|error| panic!("live {what} call failed: {error}"));
        tokens_in += response.usage.tokens_in;
        tokens_out += response.usage.tokens_out;
        cost += response.usage.cost_micros;
        if let Some(json) = extract_json(&response.text) {
            return (json, tokens_in, tokens_out, cost);
        }
        current = format!(
            "Your previous reply was not a JSON object. Reply with ONLY the JSON object.\n\n{prompt}"
        );
    }
    panic!("live {what} reply unparseable after 1 repair");
}

/// Full round-trip flow. Returns the trace plus summed live usage.
/// Mechanics (bus, mailbox, ids) are deterministic; content (payload text,
/// applied output) is live-model authored.
#[allow(clippy::too_many_lines)]
async fn run_round_trip(
    gateway: &mm_agentstream::LlmGateway,
    task_json: &serde_json::Value,
) -> RoundTrip {
    let dir = tempfile::tempdir().expect("tempdir");
    let mailbox = Mailbox::new(dir.path());
    let bus = MessageBus::new();
    let ids: HashMap<&str, PrimitiveId> = [
        (RESIDENT_A, PrimitiveId::new()),
        (RESIDENT_B, PrimitiveId::new()),
        (BYSTANDER_C, PrimitiveId::new()),
    ]
    .into_iter()
    .collect();
    for id in ids.values() {
        bus.activate(id);
    }

    // --- Call 1: resident A authors the Requirement payload. ---
    let emit_prompt = format!(
        "You are resident {RESIDENT_A}. Read task.json below and emit a Requirement \
         message for resident {RESIDENT_B} telling them to greet the person named there. \
         The requirement text must contain the person's exact name.\n\n\
         Task file (task.json):\n{task}\n\n\
         Return ONLY a JSON object: {{\"to\": \"<resident name>\", \
         \"payload\": \"<requirement text with the exact name>\"}}. No prose, no code fences.",
        task = serde_json::to_string_pretty(task_json).unwrap_or_default()
    );
    let (emit_json, emit_in, emit_out, emit_cost) =
        ask_json(gateway, &emit_prompt, "requirement emit").await;
    let to_name = emit_json
        .get("to")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let payload_text = emit_json
        .get("payload")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    assert!(
        payload_text.contains(WHO),
        "A's requirement must carry the grounded name verbatim"
    );
    let to_id = ids
        .get(to_name)
        .unwrap_or_else(|| panic!("A addressed unknown resident `{to_name}` (want {RESIDENT_B})"));
    assert_eq!(
        to_name, RESIDENT_B,
        "A must address {RESIDENT_B}, not `{to_name}`"
    );

    // --- Deterministic send: verbatim, duplicate-safe, mirrored to file. ---
    let message = PrimitiveMessage {
        id: MessageId::new(),
        task_id: TaskId::new(),
        round: 0,
        from: ids[RESIDENT_A],
        to: *to_id,
        kind: MessageKind::Requirement,
        payload: MessagePayload::Text(payload_text.clone()),
        correlation: None,
    };
    let message_id = message.id.0.to_string();
    assert_eq!(
        bus.send(message.clone()),
        Ok(SendOutcome::Delivered),
        "first send must deliver"
    );
    assert_eq!(
        bus.send(message.clone()),
        Ok(SendOutcome::Duplicate),
        "resend of the same id must drop as duplicate (exactly-once)"
    );
    mailbox.send(&message).expect("mailbox send");
    assert_eq!(bus.pending_count(&ids[RESIDENT_B]), 1);
    assert_eq!(bus.pending_count(&ids[BYSTANDER_C]), 0);

    // --- B-side: payload bytes identical to what A sent. ---
    let drained = bus.drain_for(&ids[RESIDENT_B]);
    assert_eq!(drained.len(), 1, "B receives exactly one message");
    assert_eq!(
        serde_json::to_vec(&drained[0].payload).expect("serialize"),
        serde_json::to_vec(&message.payload).expect("serialize"),
        "payload bytes must be identical B-side"
    );

    // --- Call 2: resident B applies the requirement. ---
    let apply_prompt = format!(
        "You are resident {RESIDENT_B}. Your inbox delivered one Requirement message \
         (id {message_id}):\n{payload_text}\n\n\
         Apply it: produce the greeting output. Quote the requirement's name exactly. \
         Then acknowledge the message.\n\n\
         Return ONLY a JSON object: {{\"applied\": true, \
         \"output\": \"<greeting text with the exact name>\", \
         \"ack\": \"<the message id above>\"}}. No prose, no code fences."
    );
    let (apply_json, apply_in, apply_out, apply_cost) =
        ask_json(gateway, &apply_prompt, "requirement apply").await;
    let output = apply_json
        .get("output")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    let ack = apply_json
        .get("ack")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    assert!(
        apply_json
            .get("applied")
            .and_then(serde_json::Value::as_bool)
            == Some(true),
        "B must report applied=true"
    );
    assert!(
        output.contains(WHO),
        "B's output must quote the requirement's grounded name"
    );
    assert_eq!(ack, message_id, "B must ack the exact delivered id");

    // --- Exactly-once ack on both projections. ---
    bus.ack(&ids[RESIDENT_B], &message_id);
    mailbox
        .ack(&ids[RESIDENT_B], &message_id)
        .expect("mailbox ack");
    assert!(bus.is_acked(&ids[RESIDENT_B], &message_id));
    let entries = mailbox.list(&ids[RESIDENT_B]);
    assert_eq!(entries.len(), 1, "mailbox keeps one history entry");
    assert!(entries[0].acked, "mailbox shows the ack");
    assert_eq!(
        entries[0].message.payload, message.payload,
        "mailbox payload matches the sent bytes"
    );
    // No cross-talk to the third primitive.
    assert_eq!(bus.pending_count(&ids[BYSTANDER_C]), 0);
    assert!(
        mailbox.list(&ids[BYSTANDER_C]).is_empty(),
        "bystander inbox must stay empty"
    );

    let usage = UsageSum {
        tokens_in: emit_in + apply_in,
        tokens_out: emit_out + apply_out,
        cost_micros: emit_cost + apply_cost,
    };
    RoundTrip {
        emit_prompt,
        payload_text,
        message_id,
        apply_prompt,
        output,
        usage,
        mailbox_jsonl: std::fs::read_to_string(
            dir.path()
                .join("mailbox")
                .join(ids[RESIDENT_B].as_string())
                .join("inbox.jsonl"),
        )
        .unwrap_or_default(),
        message_json: serde_json::to_string(&message).unwrap_or_default(),
    }
}

struct UsageSum {
    tokens_in: u32,
    tokens_out: u32,
    cost_micros: i64,
}

struct RoundTrip {
    emit_prompt: String,
    payload_text: String,
    message_id: String,
    apply_prompt: String,
    output: String,
    usage: UsageSum,
    mailbox_jsonl: String,
    message_json: String,
}

impl RoundTrip {
    /// Every live or bus text this flow produced — the scan surface.
    fn trace_texts(&self) -> Vec<(&str, &str)> {
        vec![
            ("emit_prompt", &self.emit_prompt),
            ("payload", &self.payload_text),
            ("message_json", &self.message_json),
            ("apply_prompt", &self.apply_prompt),
            ("output", &self.output),
            ("mailbox_jsonl", &self.mailbox_jsonl),
        ]
    }
}

#[tokio::test]
async fn lv03_requirement_delivery() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let task_json = serde_json::json!({"who": WHO});
    let started = std::time::Instant::now();
    let trip = run_round_trip(&gateway, &task_json).await;
    let wall_ms = started.elapsed().as_millis() as u64;
    assert!(
        trip.usage.cost_micros <= LV03_BUDGET_MICROS,
        "LV-3 delivery spend {} exceeds budget {LV03_BUDGET_MICROS}",
        trip.usage.cost_micros
    );

    let fixture = serde_json::json!({
        "eval": "lv03_requirement_delivery",
        "model": LIVE_MODEL,
        "task": "LV-T1 (requirement carries the grounded who)",
        "payload": trip.payload_text,
        "message_id": trip.message_id,
        "b_output": trip.output,
        "tokens_in": trip.usage.tokens_in,
        "tokens_out": trip.usage.tokens_out,
        "cost_micros": trip.usage.cost_micros,
        "wall_ms": wall_ms,
    });
    let fixture_path = write_fixture("lv03_delivery", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv03_requirement_delivery",
        "verdict": "pass",
        "attempts": 1,
        "payload_bytes_identical_b_side": true,
        "duplicate_dropped": true,
        "exactly_once_ack": true,
        "bystander_untouched": true,
        "tokens_in": trip.usage.tokens_in,
        "tokens_out": trip.usage.tokens_out,
        "cost_micros": trip.usage.cost_micros,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv03", eval).expect("report write failed");
    eprintln!(
        "LV-3 delivery PASS (payload {} bytes verbatim, ack {}, {} micros) → {}",
        trip.payload_text.len(),
        trip.message_id,
        trip.usage.cost_micros,
        path.display()
    );
}

#[tokio::test]
async fn lv03_no_latent() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let task_json = serde_json::json!({"who": WHO});
    let started = std::time::Instant::now();
    let trip = run_round_trip(&gateway, &task_json).await;
    let wall_ms = started.elapsed().as_millis() as u64;

    // The live trace must carry no latent/KV transport symbols.
    for (label, text) in trip.trace_texts() {
        assert!(
            latent_hit(text).is_none(),
            "live trace `{label}` contains a latent symbol"
        );
    }
    assert!(
        trip.usage.cost_micros <= LV03_BUDGET_MICROS,
        "LV-3 no-latent spend {} exceeds budget {LV03_BUDGET_MICROS}",
        trip.usage.cost_micros
    );

    // The committed gate stays authoritative over the sources.
    let root = mm_live_eval::workspace_root();
    let status = std::process::Command::new("bash")
        .arg(root.join("scripts/check-no-latent.sh"))
        .current_dir(&root)
        .status()
        .expect("gate script failed to run");
    assert!(status.success(), "gate check-no-latent.sh failed");

    let fixture = serde_json::json!({
        "eval": "lv03_no_latent",
        "model": LIVE_MODEL,
        "trace_labels_scanned": trip.trace_texts().iter().map(|(label, _)| label).collect::<Vec<_>>(),
        "latent_hits": 0,
        "gate": "check-no-latent.sh green",
        "tokens_in": trip.usage.tokens_in,
        "tokens_out": trip.usage.tokens_out,
        "cost_micros": trip.usage.cost_micros,
        "wall_ms": wall_ms,
    });
    let fixture_path = write_fixture("lv03_nolatent", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv03_no_latent",
        "verdict": "pass",
        "attempts": 1,
        "trace_labels_scanned": trip.trace_texts().len(),
        "latent_hits": 0,
        "gate": "check-no-latent.sh green",
        "tokens_in": trip.usage.tokens_in,
        "tokens_out": trip.usage.tokens_out,
        "cost_micros": trip.usage.cost_micros,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv03", eval).expect("report write failed");
    eprintln!(
        "LV-3 no-latent PASS ({} trace texts clean, gate green, {} micros) → {}",
        trip.trace_texts().len(),
        trip.usage.cost_micros,
        path.display()
    );
}
