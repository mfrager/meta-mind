#!/usr/bin/env bash
# Fail CI when latent/KV-cache transport symbols appear in mm-agent-frame or
# any shared crate (Phase 12 anti-latent enforcement, §4 P12 12a.5).
# The gateway serves API providers without cache access; re-creating latent
# transport would require a private inference server and violates O14.
set -euo pipefail

symbols='KvCacheHandle|kv_cache|export_kv|import_kv|cross_attention|cross-attention|rope_reindex|RoPE.*reindex|position_surgery|shared_weights|shared-weights'

# The LATENT_CANARY line in the adversarial suite is the deliberate trip-wire
# and is exempt; every other hit fails the gate.
hits=$(rg -n --no-messages "($symbols)" crates/mm-agent-frame crates/mm-primitive-core crates/mm-primitive-messaging crates/mm-primitive-runtime crates/mm-primitive-verify crates/mm-primitive-registry crates/mm-primitive-discovery --glob '*.rs' --glob '!target' | grep -v 'LATENT_CANARY' || true)
if [ -n "$hits" ]; then
  echo "latent/KV transport symbols found (anti-latent gate):" >&2
  echo "$hits" >&2
  exit 1
fi

# The canary: this exact token must exist in the adversarial suite so the
# gate is proven to fire when tripped.
if ! rg -q --no-messages 'LATENT_CANARY_KvCacheHandle' crates/mm-agent-frame/tests/adversarial.rs; then
  echo "latent gate canary missing from mm-agent-frame adversarial suite" >&2
  exit 1
fi

echo "latent gate: ok (no KV/cache transport symbols, canary present)"
