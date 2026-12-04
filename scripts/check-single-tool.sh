#!/usr/bin/env bash
# Phase 1 exit gate O15 (§14.3): the model-facing tool registry contains
# exactly one entry named `bash`. No execute_python/node/frame/sql tool.
set -euo pipefail

# 1. Exactly one tool-def constructor (bash_tool_def), no second tool.
defs=$(rg -n "fn .*_tool_def\(\) -> RuntimeToolDef" crates --glob '*.rs' --glob '!target' || true)
count=$(printf '%s\n' "$defs" | grep -c . || true)
if [ "$count" -ne 1 ]; then
  echo "expected exactly one *_tool_def constructor (bash), found $count:" >&2
  printf '%s\n' "$defs" >&2
  exit 1
fi

# 2. No per-language / per-frame model tool names in shipped sources
# (tests/ may name them as negative assertions).
if rg -n "execute_python|execute_node|execute_frame|execute_sql|execute_shell" crates --glob 'src/*.rs' --glob 'src/**/*.rs' --glob '!target'; then
  echo "second model tool detected (see above)" >&2
  exit 1
fi

# 3. No crate outside mm-agent-yoagent constructs an AgentTool.
violators=$(rg -ln "impl\s+AgentTool\s+for|AgentTool\]" crates --glob '*.rs' --glob '!target' || true)
for file in $violators; do
  case "$file" in
    crates/mm-agent-yoagent/*) ;;
    *) echo "AgentTool outside mm-agent-yoagent: $file" >&2; exit 1;;
  esac
done

echo "single-tool guard: ok (exactly one model tool: bash)"
