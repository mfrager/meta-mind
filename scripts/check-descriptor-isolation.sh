#!/usr/bin/env bash
# Phase 2 exit artifact: descriptor search/inspect must never load resources.
# Runs the instrumented isolation test, then asserts no descriptor text leaks
# into the model-facing prompt surface.
set -euo pipefail

cargo test -p mm-primitive-registry --test isolation 2>&1 | tail -5

# No descriptor text (fixture names, capabilities) in the system prompt.
if rg -n "echoes the input string|grounds typed arguments|fails every invocation" \
    config/prompts crates/mm-prompt --glob '!target' 2>/dev/null; then
  echo "descriptor text leaked into the prompt surface" >&2
  exit 1
fi

echo "descriptor-isolation guard: ok (search/inspect open zero blobs)"
