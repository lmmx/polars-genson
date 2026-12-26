# Frozen Stop Rules & Acceptance Gates (Perf Swarm 5)

**Status**: **FROZEN at Checkpoint 3** (`frozen_model.json` v2.0.0 — zero per-corpus fudge factors; calibration `infer` E2E MedAPE 8.05%, `pipe` E2E MedAPE 5.22%, 1T timing MedAPE 8.1%), committed and pushed BEFORE any blind held-out timing/callgrind/alloc measurements or mechanism ablations.

## 1. Cost Model Calibration & Blind Validation Gates

- **No fudge factors**: Zero per-corpus constants or corpus-name branches permitted in `frozen_model.json`.
- **Calibration fit gate**:
  - `infer` NNLS fit: median relative error (MedAPE) ≤ 15% on 1T `Ir`.
  - `pipe` NNLS fit: median relative error (MedAPE) ≤ 15% on 1T `Ir`.
- **Blind held-out gate** (evaluated on 6 distinct held-out corpora after Checkpoint 3 push):
  - **MedAPE ≤ 20%** on 1T `Ir` across blind held-out corpora.
  - **MedAPE ≤ 25%** on 1T user CPU time and total allocations.
  - Any corpus with residual > 35% must be explained explicitly under **Unknown Physical Effects** (cache capacity, branch mispredicts, KVM page-fault jitter, straggler skew) WITHOUT retroactively refitting `frozen_model.json`.
- **Known losers (10 prior STOPs) gate**:
  - ≥ 8/10 prior STOPs must be classified consistently by the frozen model (`STOP` / `REJECT` / `BELOW-BAR`) using the same net-gain and RSS rules below.

## 2. Candidate Mechanism Acceptance / STOP Rules (M1–M5)

Every proposed optimization or redesign must pass ALL four gates:

1. **Semantic Gate (HARD — no exceptions)**:
   - 0 regressions on `scripts/check_semantics.py` (exact JSON Schema & Avro Schema hashes, field/keyword order, `required` sets, `null` vs absence, `empty_as_null`, duplicate/escaped keys, numeric boundaries, invalid-input errors, normalized rows).
   - 0 regressions on `scripts/check_wikidata_parity.py` (`normalise_claims_direct`, `normalise_map_direct`, `normalise_sitelinks`, `lookup_to_long`, `incompatibilities` check).
   - Where algorithmic equivalence is non-trivial (e.g., M1 map-path early collapse, M4 associative reduction over ordered fields), require explicit Lean-verified equivalence laws before shipping any redesign.

2. **Net Gain Gate (after explicit intermediate-construction pricing)**:
   - `NetGain = RemovedCost - (BuildIntermediate + OperateOnIntermediate + DropIntermediate)`
   - Require **≥ 10% end-to-end user CPU reduction** (or ≥ 15% of the target pipeline call) on at least one production Wikidata call OR broad general workload class, AND **≤ +2% regression** on all other core workloads.
   - Gains within run-to-run IQR overlap (noise) are `STOP` unless deterministic 1T `Ir` falls by ≥ 5%.

3. **Memory / RSS Gate**:
   - Peak RSS increase **≤ +5%** on every core workload.
   - Reject mechanisms that add retained intermediates scaling linearly with input size (e.g. L8 shredding +1× input) or double spare buffer capacity (#314 `perf/large-offsets` +17% worker RSS).

4. **Complexity / Maintenance Gate**:
   - Micro-optimizations below 3% whole-run gain with added state/unsafe/proof burden are `STOP` (consistent with Round 4 STOPs: successor caches, `FxHashSet` for `seen_hashes`, lexer fraction class).
