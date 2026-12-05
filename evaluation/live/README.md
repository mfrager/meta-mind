# Live-LLM validation (`evaluation/live/`)

Companion to `design/primitive/primitive_live_eval_plan.md` (the 12 phases
LV-0…LV-11) and `design/primitive/primitive_live_eval_log.md` (the
human-readable consolidated log — one section per create/run action).

## Run live (requires credentials, spends budget)

```sh
MM_LIVE_EVAL=1 cargo test -p mm-live-eval --test lv00_connectivity
```

`MM_LIVE_EVAL=1` is the explicit opt-in. `OPENAI_BASE_URL` /
`OPENAI_API_KEY` come from the repo `.env` (loaded by the harness the same
way the binary entry point loads it). Without either, the tests print a
typed `SKIPPED` reason and pass — a skipped live suite is *skipped*, never
green.

## Replay (no network, CI-safe)

Not yet wired for LV-0 (no fixtures recorded). From LV-1 on, committed
fixtures under `fixtures/` let reviewers replay verdicts without spend:

```sh
cargo test -p mm-live-eval
```

## Layout

- `fixtures/` — recorded `llm.request → llm.response` pairs per phase.
- `reports/live_lvNN.json` — machine-readable per-phase reports (verdicts,
  attempts, tokens, cost, wall time, fixture ids). No secrets, ever: model
  id and `configured`/`unconfigured` provider state only.
- `crates/mm-live-eval/` — the thin harness (`src/lib.rs` helpers) and the
  per-phase eval files (`tests/lvNN_*.rs`).
