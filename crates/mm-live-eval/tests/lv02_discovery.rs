//! LV-2 — Discovery without loading resources (O1, O7; NC-isolation).
//!
//! Plan: `design/primitive/primitive_live_eval_plan.md` §3 (LV-2).
//! Flow under test: `search → inspect --interface-only → assess`, with the
//! live model in the assess seat and resources staying in the store.
//!
//! - `lv02_assess_proposal`: deterministic FTS retrieval + interface-only
//!   inspect produce candidates; the live model returns per-candidate
//!   `{applicable, proposed_use}` plus `top_pick`. The assessor proposes —
//!   it never activates (the eval never calls `load`; the blob-open counter
//!   proves it). Pass: top-1 is the right primitive on ≥4/5 queries.
//! - `lv02_isolation`: descriptor search opens zero blobs; the live prompt
//!   carries `ArtifactRef`-style handles (resource ids) only, so its bytes
//!   — and hence its token cost — are invariant to resource size (proven by
//!   byte-identical prompts against 1 KB vs 50 KB blob catalogs); plus the
//!   committed `check-descriptor-isolation.sh` gate. No live calls.
//!
//! Skip contract (§0.7): `lv02_assess_proposal` needs `MM_LIVE_EVAL=1` and a
//! configured provider; `lv02_isolation` is fully deterministic and always
//! runs.

use std::sync::Arc;

use mm_live_eval::{
    append_report_eval, complete_text, extract_json, live_gateway, skip_reason, transport_retries,
    word_count, write_fixture, LIVE_MODEL, LV02_BUDGET_MICROS,
};
use mm_primitive_core::{
    InterfaceDescriptor, PrimitiveDescriptor, PrimitiveFamily, PrimitiveId, PrimitiveVersion,
    Provenance, ResourceRef, ValidationProfileId,
};
use mm_primitive_discovery::{DiscoveryMode, DiscoveryService};
use mm_primitive_registry::{ArtifactStore, PrimitiveRegistry};

/// Marker embedded in every resource blob. It must never appear in caller
/// context (prompts, request messages, fixtures of prompts).
const JUNK_MARKER: &str = "LV02-JUNK-BYTES";

/// One discovery fixture: Natural-language query + expected winner.
struct QueryCase {
    query: &'static str,
    expected: &'static str,
}

fn cases() -> Vec<QueryCase> {
    vec![
        QueryCase {
            query: "echo a greeting for a named person",
            expected: "echo-args",
        },
        QueryCase {
            query: "adapt the retry helper after sleep was renamed",
            expected: "retry-adapter",
        },
        QueryCase {
            query: "which of two contradictory source briefs is newer and should be cited",
            expected: "source-citator",
        },
        QueryCase {
            query: "apply a one-line fix that ripples a type change across files",
            expected: "line-patcher",
        },
        QueryCase {
            query: "find the retry policy and its default value",
            expected: "need-finder",
        },
    ]
}

fn descriptor(
    store: &ArtifactStore,
    name: &str,
    family: PrimitiveFamily,
    description: &str,
    capability: &str,
    junk_bytes: usize,
) -> PrimitiveDescriptor {
    let mut blob = format!("{JUNK_MARKER}-{name}-").into_bytes();
    blob.resize(junk_bytes.max(blob.len() + 1), b'x');
    let hash = store.put(&blob);
    PrimitiveDescriptor {
        id: PrimitiveId::new(),
        name: name.into(),
        description: description.into(),
        family,
        version: PrimitiveVersion::new(1, 0, 0),
        interface: InterfaceDescriptor {
            capability: capability.into(),
            applies_when: vec!["the task matches the capability".into()],
            not_when: vec!["the task needs another family".into()],
            inputs: "{\"task\":\"string\"}".into(),
            outputs: "{\"result\":\"string\"}".into(),
            cost_class: "cheap".into(),
        },
        resources: vec![ResourceRef {
            id: format!("blob-{name}"),
            version: "1.0.0".into(),
            hash,
            media_type: "application/octet-stream".into(),
            size: blob.len() as u64,
        }],
        dependencies: vec![],
        constraints: vec![],
        validation_profile: ValidationProfileId("live-eval".into()),
        provenance: Provenance {
            donor: "live-eval".into(),
            license: "private".into(),
            validation_run: None,
        },
        withdrawn: false,
    }
}

/// Five-primitive catalog. `junk_bytes` sizes the resource blobs; interfaces
/// are identical across sizes by construction.
fn build_catalog(junk_bytes: usize) -> (Arc<ArtifactStore>, PrimitiveRegistry) {
    let store = Arc::new(ArtifactStore::new());
    let specs = [
        (
            "echo-args",
            PrimitiveFamily::Tool,
            "Echoes a greeting for the named person back to the caller",
            "echo a greeting for a named person",
        ),
        (
            "retry-adapter",
            PrimitiveFamily::Code,
            "Rewrites retry helpers when a sleep function is renamed",
            "adapt retry helpers after a sleep function is renamed",
        ),
        (
            "source-citator",
            PrimitiveFamily::Knowledge,
            "Picks the newer of two clashing source briefs for citation",
            "cite the newer of two contradictory source briefs and flag the conflict",
        ),
        (
            "line-patcher",
            PrimitiveFamily::Dev,
            "Edits one line and ripples the type change across files",
            "apply a one-line fix with a cross-file type ripple",
        ),
        (
            "need-finder",
            PrimitiveFamily::Navigation,
            "Locates a named policy and its default inside a territory map",
            "find a retry policy and its default value in a territory",
        ),
    ];
    let descriptors: Vec<PrimitiveDescriptor> = specs
        .iter()
        .map(|(name, family, description, capability)| {
            descriptor(
                store.as_ref(),
                name,
                *family,
                description,
                capability,
                junk_bytes,
            )
        })
        .collect();
    let registry = PrimitiveRegistry::new(store.clone());
    for item in &descriptors {
        registry.register(item.clone()).expect("fixture registers");
    }
    // Registration itself opens blobs (hash check); the gate starts now.
    store.reset_opens();
    (store, registry)
}

/// Interface-only candidate record: selection-side fields plus resource
/// *handles* (ids) — never payloads, never sizes, never hashes (O1).
fn candidate_record(registry: &PrimitiveRegistry, item: &PrimitiveDescriptor) -> serde_json::Value {
    let inspected = mm_primitive_registry::cli::inspect(registry, &item.id, None, true);
    assert_eq!(
        inspected.exit_code, 0,
        "interface-only inspect must succeed for {}",
        item.name
    );
    let iface = &inspected.payload["interface"];
    serde_json::json!({
        "name": item.name,
        "family": format!("{:?}", item.family),
        "capability": iface["capability"],
        "applies_when": iface["applies_when"],
        "not_when": iface["not_when"],
        "inputs": iface["inputs"],
        "outputs": iface["outputs"],
        "cost_class": iface["cost_class"],
        "resources": item.resources.iter().map(|r| &r.id).collect::<Vec<_>>(),
    })
}

/// The single prompt builder every live LV-2 call uses (shared code path:
/// what isolation fingerprints is what assessment sends).
fn assess_prompt(query: &str, candidates: &[serde_json::Value]) -> String {
    format!(
        "You are assessing candidate primitives for a task. Assessment only: \
         do not activate, load, or invoke any candidate.\n\nTask:\n{query}\n\n\
         Candidates (interface only; resources are references, never payloads):\n\
         {}\n\nReturn ONLY a JSON object mapping each candidate name to \
         {{\"applicable\": <true|false>, \"proposed_use\": \"<one sentence: how to use it, or why it does not apply>\"}} \
         plus \"top_pick\": \"<the single best candidate name>\". No prose, no code fences.",
        serde_json::to_string_pretty(candidates).unwrap_or_default()
    )
}

/// Validate one model judgment: `top_pick` names a candidate, the expected
/// entry is applicable with a non-empty proposed use.
fn judge_mapping(text: &str, expected: &str) -> Option<(String, bool)> {
    let json = extract_json(text)?;
    let top = json
        .get("top_pick")
        .and_then(serde_json::Value::as_str)?
        .to_string();
    let entry = json.get(expected)?;
    let applicable = entry.get("applicable")?.as_bool()?;
    let proposed = entry.get("proposed_use")?.as_str()?;
    if proposed.trim().is_empty() {
        return None;
    }
    Some((top, applicable))
}

/// Deterministic flow for one query: FTS search → interface-only inspect.
/// Returns the candidates and asserts the expected winner is retrievable
/// (fixture contract — checked before any live spend on that query).
///
/// `top_m` covers the whole fixture catalog: FTS tie-breaking follows random
/// catalog id order, so truncating at a tie would make the candidate set
/// itself nondeterministic. The step under test is interface-only handling
/// plus assess judgment (5 candidates is the harder judgment), not ranking.
fn flow_candidates(
    registry: &PrimitiveRegistry,
    service: &DiscoveryService,
    query: &str,
    expected: &str,
) -> Vec<serde_json::Value> {
    let (ranked, _metrics) = service.discover(query, DiscoveryMode::Retrieval, 5);
    assert!(
        !ranked.is_empty(),
        "retrieval returned no candidates for query `{query}`"
    );
    assert!(
        ranked.iter().any(|item| item.name == expected),
        "fixture contract broken: `{expected}` not retrieved for `{query}`"
    );
    // Normalized by name: FTS tie-breaking follows catalog id order, and
    // ids are random per catalog — presentation order must not depend on it.
    let mut ranked = ranked;
    ranked.sort_by(|a, b| a.name.cmp(&b.name));
    ranked
        .iter()
        .map(|item| candidate_record(registry, item))
        .collect()
}

#[tokio::test]
async fn lv02_assess_proposal() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    // 50 KB blobs: the live prompt must not care how big resources are.
    let (store, registry) = build_catalog(50_000);
    let mut service = DiscoveryService::new();
    service.rebuild(registry_search_all(&registry));

    let mut queries = Vec::new();
    let mut total_micros = 0i64;
    let mut passed = 0usize;
    for case in cases() {
        let started = std::time::Instant::now();
        let candidates = flow_candidates(&registry, &service, case.query, case.expected);
        let prompt = assess_prompt(case.query, &candidates);
        // Live-trace assertion: caller context carries handles only.
        assert!(
            !prompt.contains(JUNK_MARKER),
            "assess prompt leaks resource bytes for `{}`",
            case.query
        );
        let response = complete_text(&gateway, &prompt, 0.0)
            .await
            .unwrap_or_else(|error| panic!("assess call failed for `{}`: {error}", case.query));
        total_micros += response.usage.cost_micros;
        // The request message is the live trace: handles only, never bytes.
        let request_text = serde_json::to_string(&prompt).unwrap_or_default();
        assert!(
            !request_text.contains(JUNK_MARKER),
            "live request carries resource bytes for `{}`",
            case.query
        );
        // One repair on unparseable replies; a wrong-but-parseable judgment
        // stands as the model's answer (a miss, not a re-ask).
        let mut current_text = response.text.clone();
        let mut judged: Option<(String, bool)> = None;
        for _ in 1..=2 {
            judged = judge_mapping(&current_text, case.expected);
            if judged.is_some() {
                break;
            }
            let retry = complete_text(
                &gateway,
                &format!(
                    "Your previous reply was not the required JSON mapping. \
                     Reply with ONLY the JSON object.\n\n{prompt}"
                ),
                0.0,
            )
            .await
            .unwrap_or_else(|error| panic!("assess retry failed for `{}`: {error}", case.query));
            total_micros += retry.usage.cost_micros;
            current_text = retry.text.clone();
        }
        let mut verdict = "miss".to_string();
        let mut top_pick = String::new();
        if let Some((pick, applicable)) = judged {
            top_pick = pick;
            if top_pick == case.expected && applicable {
                verdict = "pass".to_string();
            }
        }
        if verdict == "pass" {
            passed += 1;
        }
        queries.push(serde_json::json!({
            "query": case.query,
            "expected": case.expected,
            "candidates": candidates.iter().map(|c| &c["name"]).collect::<Vec<_>>(),
            "top_pick": top_pick,
            "verdict": verdict,
            "tokens_in": response.usage.tokens_in,
            "tokens_out": response.usage.tokens_out,
            "cost_micros": response.usage.cost_micros,
            "wall_ms": started.elapsed().as_millis() as u64,
        }));
    }
    // No activation anywhere on the path: zero blob opens across search,
    // inspect, and all five live assessments.
    assert_eq!(
        store.opens(),
        0,
        "discovery opened {} resource blob(s)",
        store.opens()
    );
    assert!(
        passed >= 4,
        "assessor top-1 right on {passed}/5 queries (need ≥4)"
    );
    assert!(
        total_micros <= LV02_BUDGET_MICROS,
        "LV-2 assess spend {total_micros} exceeds budget {LV02_BUDGET_MICROS}"
    );

    let fixture = serde_json::json!({
        "eval": "lv02_assess_proposal",
        "model": LIVE_MODEL,
        "blob_bytes_each": 50_000,
        "queries": queries,
        "passed": passed,
        "total": cases().len(),
        "blob_opens": store.opens(),
        "transport_retries": transport_retries(),
        "total_cost_micros": total_micros,
    });
    let fixture_path = write_fixture("lv02_assess", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv02_assess_proposal",
        "verdict": "pass",
        "attempts": 5,
        "queries_passed": passed,
        "queries_total": cases().len(),
        "blob_opens": store.opens(),
        "transport_retries": transport_retries(),
        "total_cost_micros": total_micros,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv02", eval).expect("report write failed");
    eprintln!(
        "LV-2 assess PASS ({passed}/5 top-1, {} blob opens, {total_micros} micros) → {}",
        store.opens(),
        path.display()
    );
}

/// All descriptors currently registered (DiscoveryService indexes snapshots).
fn registry_search_all(registry: &PrimitiveRegistry) -> Vec<PrimitiveDescriptor> {
    use mm_primitive_registry::SearchFilter;
    registry.search(&SearchFilter::default())
}

#[test]
fn lv02_isolation() {
    // Deterministic: no live calls, always runs.
    let (small_store, small_registry) = build_catalog(1_000);
    let (large_store, large_registry) = build_catalog(50_000);
    assert!(
        large_registry
            .search(&mm_primitive_registry::SearchFilter::default())
            .iter()
            .map(|d| d.resources.iter().map(|r| r.size).sum::<u64>())
            .sum::<u64>()
            > 10 * small_registry
                .search(&mm_primitive_registry::SearchFilter::default())
                .iter()
                .map(|d| d.resources.iter().map(|r| r.size).sum::<u64>())
                .sum::<u64>(),
        "large catalog must dwarf the small one for the invariance check to mean anything"
    );

    let mut small_service = DiscoveryService::new();
    small_service.rebuild(registry_search_all(&small_registry));
    let mut large_service = DiscoveryService::new();
    large_service.rebuild(registry_search_all(&large_registry));

    // Zero blob opens across every deterministic flow, on both catalogs.
    for case in cases() {
        let small_candidates =
            flow_candidates(&small_registry, &small_service, case.query, case.expected);
        let large_candidates =
            flow_candidates(&large_registry, &large_service, case.query, case.expected);
        // Token-invariance: identical interfaces ⇒ byte-identical prompts,
        // so live token cost cannot depend on resource size.
        let small_prompt = assess_prompt(case.query, &small_candidates);
        let large_prompt = assess_prompt(case.query, &large_candidates);
        assert_eq!(
            small_prompt, large_prompt,
            "prompt varies with blob size for `{}`",
            case.query
        );
        assert!(
            !large_prompt.contains(JUNK_MARKER),
            "prompt carries resource bytes for `{}`",
            case.query
        );
        assert_eq!(
            word_count(&small_prompt),
            word_count(&large_prompt),
            "prompt word count varies with blob size for `{}`",
            case.query
        );
    }
    assert_eq!(small_store.opens(), 0, "small catalog opened blobs");
    assert_eq!(large_store.opens(), 0, "large catalog opened blobs");

    // The committed gate stays authoritative: instrumented isolation test +
    // no descriptor text in the model-facing prompt surface.
    let root = mm_live_eval::workspace_root();
    let status = std::process::Command::new("bash")
        .arg(root.join("scripts/check-descriptor-isolation.sh"))
        .current_dir(&root)
        .status()
        .expect("gate script failed to run");
    assert!(
        status.success(),
        "gate check-descriptor-isolation.sh failed"
    );

    let eval = serde_json::json!({
        "id": "lv02_isolation",
        "verdict": "pass",
        "attempts": 1,
        "blob_opens_small": small_store.opens(),
        "blob_opens_large": large_store.opens(),
        "prompts_byte_identical_across_sizes": true,
        "gate": "check-descriptor-isolation.sh green",
    });
    let path = append_report_eval("lv02", eval).expect("report write failed");
    eprintln!(
        "LV-2 isolation PASS (0 blob opens, prompts size-invariant, gate green) → {}",
        path.display()
    );
}
