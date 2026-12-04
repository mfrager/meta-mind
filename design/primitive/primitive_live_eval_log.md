# Primitive System — Live-LLM Validation Log (consolidated)

**Process:** live end-to-end validation of the primitive system on `nvidia/nemotron-3-ultra-550b-a55b` per `primitive_live_eval_plan.md`.
**Rule:** one `##` section per high-level action, in chronological order. Two kinds: `[Create eval]` (authored an eval, checker, fixture, or judge) and `[Run eval]` (executed evals, live or replay, including re-runs). No action without a section.
**Secrets ban:** never record the endpoint URL, the API key, or `.env` contents. Model id, verdicts, counts, costs — yes.
**Machine companions:** `evaluation/live/reports/live_lvNN.json` + `evaluation/live/fixtures/`.

## How to add a section (copy this skeleton)

```markdown
## NNN — [Create eval | Run eval] <short title> — YYYY-MM-DD (UTC)
- **Phase / eval ids:**
- **Action:** (created: file paths + what each does | ran: exact command)
- **Mode:** (create: n/a | run: live | replay)
- **Scope / seeds:**
- **Result:** (create: pre-registered pass criterion | run: per-eval pass/fail/skip + counts)
- **Cost / time:** (tokens in/out, cost, wall time; budget it counts against)
- **Fixtures / reports:** (paths written or replayed)
- **Failures / triage:** (none | (a) harness-checker bug | (b) prompt-contract bug | (c) model limitation — with next step)
```

---

## 001 — [Create eval] Plan + log scaffolding — 2026-12-04 (UTC)

- **Phase / eval ids:** plan-level (covers LV-0…LV-11); no eval authored yet.
- **Action:** created `design/primitive/primitive_live_eval_plan.md` (12-phase live validation plan: wiring via `OPENAI_BASE_URL`/`OPENAI_API_KEY` + `LlmGateway`, task material LV-T1…LV-T8, per-phase evals with pre-registered criteria, cumulative gating, budgets, replay/CI policy); created this log file.
- **Mode:** n/a (scaffolding, no model call).
- **Scope / seeds:** n/a.
- **Result:** plan specifies phase-completion as cumulative green run + JSON report + `[Run eval]` log section; final acceptance additionally requires this log to be unbroken from first eval to LV-11.
- **Cost / time:** no model spend.
- **Fixtures / reports:** none yet.
- **Failures / triage:** none. Next: LV-0 — add `[[model]]` spec for `nvidia/nemotron-3-ultra-550b-a55b` to `config/llm.toml`, then author `lv00_ping` / `lv00_single_tool` (each a `[Create eval]` section), then run them (a `[Run eval]` section).
