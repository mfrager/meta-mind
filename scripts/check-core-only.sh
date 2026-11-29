#!/usr/bin/env bash
# Fail when the workspace grows beyond the seven kept crates, a kept source
# imports a retired crate, or the kept frontend references a retired surface.
# Phase 5 adds mm-process (durable multi-step work); it is a kept crate, not
# an archived one.
set -euo pipefail

actual=$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import json,sys; print("\n".join(sorted(p["name"] for p in json.load(sys.stdin)["packages"])))')
expected=$(printf '%s\n' \
  mm-agentstream mm-cme mm-core mm-llm mm-process mm-prompt mm-serve | sort)

if [ "$actual" != "$expected" ]; then
  echo "unexpected workspace members:"
  diff <(echo "$expected") <(echo "$actual") || true
  exit 1
fi

archived='mm_agent\b|mm_being|mm_cli|mm_codex|mm_data|mm_decision|mm_epistemic|mm_eventlog|mm_firewall|mm_library|mm_log|mm_memory|mm_metaanalysis|mm_metacog|mm_mistakes|mm_pi|mm_runtime|mm_search|mm_selfeng|mm_sm|mm_store_graph|mm_store_sqlite|mm_tools|mm_llm_agentstream'
if rg -n "($archived)" crates --glob '*.rs' --glob '!target'; then
  echo "a kept crate references an archived crate" >&2
  exit 1
fi

retired_frontend='llm_feed|llm_activity|/api/llm-activity|@/agentgui|@/components/(inspector|trees|mindmap|docs|files|kit|sessions|state)|@/lib/store/(llm-log|inspector|status)|@/lib/api/(llm-activity|inspector|trees|data|files|focus|state)|@/lib/wire/(chat|inspector|focus|llm_activity)'
if rg -n "($retired_frontend)" frontend/src --glob '*.{ts,tsx}'; then
  echo "a kept frontend source references a retired surface" >&2
  exit 1
fi

# Phase 1 v3 contract: every fixtures/v3/*.jsonl line must carry the full v3
# envelope. This is fixture-local (Rust stays at SCHEMA_VERSION=2) and fails
# the guard before a malformed future-contract line can land.
python3 - <<'PY'
import json, glob, sys
required = ["v", "seq", "id", "sessionId", "at", "type", "source", "actor", "data"]
bad = 0
for path in sorted(glob.glob("crates/mm-agentstream/tests/fixtures/v3/*.jsonl")):
    with open(path) as f:
        for lineno, line in enumerate(f, 1):
            line = line.strip()
            if not line:
                continue
            try:
                obj = json.loads(line)
            except json.JSONDecodeError as e:
                print(f"{path}:{lineno}: invalid JSON: {e}")
                bad += 1
                continue
            for field in required:
                if field not in obj:
                    print(f"{path}:{lineno}: missing envelope field `{field}`")
                    bad += 1
            if obj.get("v") != 3:
                print(f"{path}:{lineno}: expected v=3, saw {obj.get('v')!r}")
                bad += 1
if bad:
    sys.exit(1)
print("v3 fixtures: envelope ok")
PY

echo "core-only guard: ok (7 crates, no archived imports, no retired frontend surfaces)"
