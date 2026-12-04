#!/usr/bin/env bash
# P3 exit artifact: static-prefix budget (Freehand A2, minimal static prefix).
# Fails when (1) tool schemas leak into the system prompt surface, or
# (2) the frozen v1 `bash` tool schema exceeds its pinned token budget.
# Every later phase inherits this gate; schema growth needs an ADR.
set -euo pipefail

# 1. No tool schemas in the system prompt (P3 exit gate: "no tool schemas
# in the system prompt"). Prompt surface = assembled fragments + prompt code.
if rg -n '"parameters"|ToolSchema|param_spec|descriptorHash|InterfaceDescriptor|additionalProperties|\$schema' \
    config/prompts crates/mm-prompt/src --glob '!*.pending-snap'; then
  echo "tool schema text leaked into the prompt surface" >&2
  exit 1
fi

# 2. The single model tool's schema stays inside its token budget.
# Pinned budget: 1000 tokens for the v1 `bash` schema + description
# (current spend is ~250; 4x headroom, growth needs an ADR).
python3 - <<'PY'
import json, re, sys

BUDGET_TOKENS = 1000

source = open("crates/mm-runtime-environment/src/tool.rs").read()
start = source.index("pub fn bash_tool_json_schema()")
brace = source.index("{", source.index("serde_json::json!", start))
depth, end = 0, None
for i in range(brace, len(source)):
    if source[i] == "{":
        depth += 1
    elif source[i] == "}":
        depth -= 1
        if depth == 0:
            end = i + 1
            break
assert end is not None, "schema body not found"
schema = json.loads(source[brace:end])

description = (
    "Execute a shell command in the run's isolated virtual-shell environment. "
    "Returns stdout, stderr, exit status, and truncation metadata. One command per call; "
    "state (cwd, variables, files) persists across calls in the same environment."
)
spend = (len(json.dumps(schema)) + len(description)) // 4
print(f"bash tool schema: ~{spend} tokens (budget {BUDGET_TOKENS})")
if spend > BUDGET_TOKENS:
    print(f"static prefix budget breached: {spend} > {BUDGET_TOKENS}", file=sys.stderr)
    sys.exit(1)
PY

echo "static-prefix guard: ok (no schemas in prompt, bash schema inside budget)"
