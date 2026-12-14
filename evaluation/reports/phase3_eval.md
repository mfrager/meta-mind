# Phase 3 small-N eval (mock-scripted ultra stand-in)

Plan §3.3, small-N. All ultra calls are `MockClient`-scripted, so
recorded cost is $0.000000 by construction — no live-model spend is
claimed. Forced `mode: primitive` isolates composition quality;
model-decided routing is covered by the turn-path tests.

## Cases

| case | routed | model calls | in/out tokens | cost | reply grounded? |
|---|---|---|---|---|---|
| A demo query (plan/check/summarize) | 3 | 5 | 80/98 | $0.000000 | yes (`42` from resident totals) |
| B single need | 1 | 3 | 48/36 | $0.000000 | yes |
| C fail → selective revise | 3 | 7 | 112/143 | $0.000000 | yes (revision rationale: ["recompute totals from the ledger lines","recompute totals from the ledger lines"]) |

## Retired-path baseline (known behavior, not re-run)

The retired deterministic path joined resident echoes with `;`:
0 model calls, $0 cost, no grounded summaries, no VERIFY, no
revision. Quality bar it clears: none beyond echoing the request.

## Library growth

`POST /api/primitive/candidates` published `dedupe@1.0.0`
(deterministic checks + LLM judge passed). Post-publish compose
telemetry: `library = {"provisional":9,"validated":1}` (9 provisional seeds + 1
validated entry).

## Resource meters (exact footer lines)

- A: [harness] turn 01m9fv1wn1jncrsbqwrq85ygz6 | context 178 tokens | total in 80 (cached 0) out 98 | $0.000000 | 0.00 min elapsed
- B: [harness] turn 01m9fv1wnhxp7bzvwcshvs2253 | context 84 tokens | total in 48 (cached 0) out 36 | $0.000000 | 0.00 min elapsed
- C: [harness] turn 01m9fv1wp078s35gck0m46k0j2 | context 255 tokens | total in 112 (cached 0) out 143 | $0.000000 | 0.00 min elapsed

## Verdict

LLM-first matches-or-betters the retired path on quality
(model-composed needs, resident-grounded replies `totals recomputed from the ledger lines: 42; timeline condensed from the provided notes; review planned in three grounded steps`,
evidence-linked VERIFY + selective revision) at honestly reported
cost ($0.000000 scripted; live spend tracked per turn by the meter).
