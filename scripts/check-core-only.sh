#!/usr/bin/env bash
# Fail when the workspace grows beyond the kept crates, a kept source
# imports a retired crate, or the kept frontend references a retired surface.
# Phase 6 deleted mm-cme and mm-process (single coordinator path); the agent
# loops track added mm-agent, mm-agent-runtime, mm-agent-yoagent,
# mm-runtime-bashkit, and mm-runtime-environment. Phase 7 adds
# mm-runtime-container (second environment backend). Cognitive substrate
# Phase 1 adds mm-graph (cubecast RDF backend); Phase 2 adds mm-plugin-abi
# (frozen C ABI) and mm-sharedlib (native loader, sole workspace unsafe
# owner alongside the ABI helpers). Phase 8 adds mm-knowledge-frame,
# Phase 9 adds mm-navigation-frame, Phase 10 adds mm-math-frame,
# Phase 11 adds mm-harness-frame, and Phase 12 adds mm-agent-frame
# (five induced family libraries).
set -euo pipefail

actual=$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import json,sys; print("\n".join(sorted(p["name"] for p in json.load(sys.stdin)["packages"])))')
# LC_ALL=C keeps the ordering identical to the Python `sorted()` below.
expected=$(printf '%s\n' \
  mm-agent mm-agent-runtime mm-agent-yoagent mm-agentstream mm-cli mm-context mm-core   mm-agent-frame mm-dev-frame mm-exec-session mm-graph mm-harness-frame mm-knowledge-frame mm-llm mm-math-frame mm-navigation-frame mm-plugin-abi mm-primitive-core mm-primitive-discovery mm-primitive-messaging mm-primitive-registry mm-primitive-runtime mm-primitive-verify mm-prompt mm-runtime-bashkit mm-runtime-container mm-runtime-environment mm-runtime-manager mm-runtime-python mm-serve mm-sharedlib mm-substrate mm-tool-frame mm-runtime-node mm-code-frame | LC_ALL=C sort)

if [ "$actual" != "$expected" ]; then
  echo "unexpected workspace members:"
  diff <(echo "$expected") <(echo "$actual") || true
  exit 1
fi

# Note: `mm-agent` is a kept crate again (agent-loop contracts), as is `mm-cli`
# (Phase 7 operator CLI); the archived crates of the same names are gone.
archived='mm_being|mm_codex|mm_data|mm_decision|mm_epistemic|mm_eventlog|mm_firewall|mm_library|mm_log|mm_memory|mm_metaanalysis|mm_metacog|mm_mistakes|mm_pi|mm_runtime\b|mm_search|mm_selfeng|mm_sm|mm_store_graph|mm_store_sqlite|mm_tools|mm_llm_agentstream'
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

# Cognitive substrate Phase 2: `unsafe` blocks are confined to the FFI
# boundary. `mm-plugin-abi` validates ptr/len handoff; `mm-sharedlib` wraps
# libloading. Matches real `unsafe` usage (blocks, fns, allows), not the
# `forbid(unsafe_code)` lint attribute every other crate carries.
unsafe_files=$(rg -l --no-messages 'allow\(unsafe_code\)|unsafe\s*\{|unsafe\s+fn|unsafe\s+extern' crates --glob '*.rs' --glob '!target' || true)
for file in $unsafe_files; do
  case "$file" in
    crates/mm-plugin-abi/*|crates/mm-sharedlib/*) ;;
    *) echo "unexpected unsafe outside the FFI boundary: $file" >&2; exit 1;;
  esac
done

echo "core-only guard: ok (35 crates, no archived imports, no retired frontend surfaces)"
