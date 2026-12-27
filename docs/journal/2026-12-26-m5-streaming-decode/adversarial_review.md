# Adversarial Code & Benchmark Audit — M5 Streaming Typed Decoder

- **Branch:** `research/m5-streaming-typed-decode`
- **Pinned baseline:** `7b97888a734f96d6ccd568a9b6c2d59821e59be3` (`genson-core` 1.4.1)
- **Prior checkpoints audited:** `26600c7` (Checkpoint 1), `4f8b815` (Checkpoint 2), plus updated `run_fallback` / `ctor_and_fallback.json` / analysis outputs
- **Auditor:** Independent `research` subagent (`Adversarial Code & Benchmark Auditor`)
- **Audit Verdict:** **PASS WITH MINOR NOTES**

Zero `CRITICAL` or `HIGH` defects were found in `genson-core/src/normalise/stream.rs` semantics, memory safety, production isolation, or the headline **GO** decision. All 8 dataset/thread/purge stop-rule conditions clear `>= 15%` decode-stage user CPU saving and `<= +5%` peak RSS by wide margins (`-41.98%` to `-45.48%` decode user CPU; `-0.46%` to `+0.93%` fresh-process peak RSS).

---

## Findings & Dispositions

### CRITICAL / HIGH
None.

### MEDIUM

1. **Uncommitted working-tree changes and untracked analysis receipts at audit time**
   - *Evidence:* Modified: `genson-core/examples/m5_bench.rs`, `docs/journal/2026-12-26-m5-streaming-decode/scripts/run_m5_experiment.py`, `.../scripts/analyze_m5.py`, `.../data/ctor_and_fallback.json`. Untracked: `.../data/residuals_and_revised_prices.json`, `.../data/lean_costvocab_v39_map.json`, `.../data/lean_v39_heldout_pricing.json`.
   - *Resolution:* Committed and pushed in **Checkpoint 3** on `research/m5-streaming-typed-decode`.

2. **Transient host CPU spike in non-ABBA `c0_full.dup_key_2of16_last` fallback sub-case**
   - *Evidence:* Raw 5-run `user` times recorded in `data/ctor_and_fallback.json`:
     - `stock`: `[3.135819, 3.252377, 3.142165, 3.849698, 4.188224]` (median `3.55104s`, vs `2.96–3.03s` across other `c0_full` fallback cases)
     - `m5`: `[3.836006, 3.965327, 2.312131, 2.288000, 2.255034]` (median `2.30007s`)
     - Reported `delta_user_pct`: `-35.23%` (inflated by the elevated stock median). Minor single-run spikes also appeared in `pruned_1of16_last` (stock run 1 = `4.799s`, median `3.033s`) and `dup_key_1of16_first` (m5 run 3 = `2.286s`, median `1.860s`).
   - *Cause:* `run_fallback` executes all `stock` runs sequentially before all `m5` runs (not ABBA-interleaved).
   - *Resolution:* Raw `ctor_and_fallback.json` is preserved immutable as recorded. A clean solo confirmation run of `dup_key_2of16_last` (5 runs) measured:
     - `stock` warm runs: `[2.963022, 2.910970, 2.944005, 2.957062]` (median **`2.9505s`**)
     - `m5` warm runs: `[2.192406, 2.322242, 2.219171, 2.219360]` (median **`2.2193s`**)
     - Clean delta: **`-24.78%`**, closely matching `pruned_2of16_last` (**`-25.13%`**). Both the raw receipt and the confirmation check are reported transparently in the final journal.

3. **`REPARSE_NUM = true` (`C5a`) slightly over-approximates stock `typed.rs` integer re-parsing**
   - *Evidence:* `genson-core/src/normalise/stream.rs:1257-1262` calls `text.parse::<serde_json::Number>()` twice when `REPARSE_NUM == true`, whereas `genson-core/src/normalise/typed.rs:594-615` uses a `<= 18`-digit `i64` fast path. Thus `strict_num_reparse` (`18,845,353 Ir`, `1.45%` of `C4`, `81.8658 Ir/num`) slightly overstates stock's re-parse cost and `strict_fits_node_structural` (`30.7850 Ir/node`) slightly understates structural fit.
   - *Impact:* Negligible on headline claims (`C5a - C6` is only `1.45%` of `C4`; `C4 - C6` is `46.78%` of `C4`).
   - *Resolution:* Updated `strict_num_reparse.note` in `analyze_m5.py` and re-ran `analyze_m5.py` to disclose this explicitly; documented in final report.

4. **Missing `binary_sha256_prefix` provenance inside 4 of 6 raw receipt JSONs**
   - *Evidence:* Only `parity.json` (`67d6f39ed2653f54`) and `ctor_and_fallback.json` (`3fd7255fbc8e8cef`) embed `binary_sha256_prefix`. Checking `git diff` confirms **zero** diff in `genson-core/src/` between the two builds; all 5 diff hunks in `m5_bench.rs` (`858, 868, 905, 946, 990`) are strictly inside `add_pruned_error_field` and `run_fallback`.
   - *Resolution:* Raw receipts kept immutable; both SHA-256 prefixes (`67d6f39ed2653f54` for `parity`/`callgrind`/`allocs`/`abba`/`rss`, `3fd7255fbc8e8cef` for `ctor_fallback`) are explicitly documented in the final report.

### LOW

5. **`0.001%` rounding difference between `rss_delta_pct` and `*_raw_mb`:** `run_m5_experiment.py` computes `rss_delta_pct` from unrounded `maxrss_kb / 1024.0` while writing `stock_raw_mb`/`m5_raw_mb` rounded to 2 decimal places (`0.001pp` difference on 4 of 8 rows). Benign; noted.
6. **`Abort` enum lacks a distinct `Abort::Pruned` variant:** `stream.rs:138-158` uses `Abort::Fallback` for both non-null pruning and duplicate keys (both delegate identically to `self.fallback.normalise`). Minor observability note; no code change needed.
7. **`abba_timings.json` omits `--hash`:** Parity is independently verified across all 8 datasets/columns (including `c0_full` and `s30_full`) in `parity.json` (`exact_match: true`). Benign.
8. **Shared upper-bound price for `scanKey` and `classifyScalar` in `lean_costvocab_v39_map.json`:** Both map to `tape_lex_pure_per_tok` (`138.464 Ir/tok`, `C0 / total_tokens`). Explicitly disclosed in `source` and `lean_v39_heldout_pricing.json`'s `note`.

### INFO (Verified Clean)

- **Zero `unsafe` & strict isolation:** `! grep -n "unsafe" genson-core/src/normalise/stream.rs` passes (0 hits). Diff against `7b97888` touches only opt-in `m5-stream` feature / `m5_bench` example in `genson-core/Cargo.toml`, `#[cfg(feature = "m5-stream")]` re-exports in `genson-core/src/normalise.rs`, visibility-only `pub(super)` in `genson-core/src/normalise/typed.rs`, and `#[cfg(feature = "alloc-stats")] pub fn record_stage` in `genson-core/src/phase.rs`. Zero diff on `polars-genson-py`, `genson-cli`, `Cargo.lock`, `.github`.
- **Anti-DCE integrity of `C0`/`C2`:** `NoopSink` feeds token counts into `black_box(total)`. `NoopColSink` mirrors the schema tree, mixes edge bytes/lengths via `mix_str`, executes `unescape_into` through `HashWrite` for escaped strings/keys, folds all nodes via `fold_acc()`, and wraps the result in `black_box(...)`.
- **Semantic edge-case parity (`stream.rs` vs `typed.rs` / `tape.rs`):** All audited edge cases match: malformed JSON & `wrap_root` misfit-before-syntax-error (all `Err(abort)` delegate to `self.fallback.normalise`); duplicate keys (`seen_mask` / `seen_words` for wide records >64 fields, stack-framed `map_keys` / depth-indexed `map_seen_sets` for nested maps >16 entries); numeric widths (`<=18`-digit integer fast path, `-0`, `.`, `e`/`E`, `>300` chars); `prune` panic-order safety (`StreamNode::can_prune()` strictly more conservative); `empty_as_null` (Array/Map only, not String); `MAX_DEPTH = 127`; `strings >= u32::MAX / 2` and `i32::MAX` buffer guards; promoted scalars & `has_int_field`; CE10 / `NullOnly` / `Never` / `Passthrough` / flattened `Nullable`; `coerce_string`.
- **LLVM ICF symbol naming in `callgrind.json`:** `StreamDecoder<NoopColSink, false>::scan_string` appears in `m5_stream_strict` `top_exclusive` (`85,412,187 Ir`) because `scan_string` is independent of `S` and LLVM merged identical machine code. Benign.
- **Control & fallback harness symmetry:** `run_pipe` compiles plan inside `stage_decode` symmetrically; `run_decode` compiles only the requested variant (preventing RSS contamination); `run_fallback` injects `"error"` into `known` before `prune_schema` (keeping Arrow fields identical while triggering true pruning fallback); ABBA uses `["A","B","B","A"]*2` with warmup dropped (12 warm samples/arm); RSS uses `["A","B","B","A"]*3` fresh `--runs 1` processes (6/arm).

---

## Independent Verification Checklist

| Check | Reported | Recomputed | Status |
|---|---|---|---|
| `baseline_crosscheck` `c0_200` `stage_decode` Ir | `1,301,390,438` (`+0.749%` vs `1,291,714,884`) | Exact match | Exact |
| `baseline_crosscheck` `s30_200` `stage_decode` Ir | `310,098,271` (`+0.674%` vs `308,020,833`) | Exact match | Exact |
| `parity.json` (8 checks incl. `c0_full`, `s30_full`, `pp_claims_30`) | All `exact_match: true` | All 8 exact (`pp_claims_30`: `fb_s=15, fb_ns=0`) | Exact |
| All 8 `stop_rule_rows` (`c0_full`/`s30_full` × `1t`/`4t` × `default`/`nopurge`) | All `PASS=True` (`-41.98%` to `-45.48%` dec CPU; `-0.46%` to `+0.93%` RSS) | Exact match (within `0.001pp` rounding on 4 RSS rows) | Exact |
| `callgrind.json` Arrow hotspots (`c0_200` stock vs m5) | Identical | `10,028,108` / `7,250,306` / `2,793,860` / `1,151,222` | Exact |
| `callgrind.json` Arrow hotspots (`s30_200` stock vs m5) | Identical | `2,852,441` / `2,338,686` / `648,232` | Exact |
| `allocs.json` non-decode stages (`pq_read`, `extract`, `conform`) | Identical | Identical alloc count & bytes on `c0_full` and `s30_full` | Exact |
| Subtractive decomposition `C0 + (C2-C0) + (C6-C2) - C6` | `0` | `0` on both `c0_200` and `s30_200` | Exact |
| `residuals_vs_frozen_v2` (`model_modified`, scale, residuals) | `false`, `14.1661`, `+13.01%` / `+78.20%` | Exact match | Exact |
| `lean_costvocab_v39_map.json` vs `OP-VOCABULARY.json` | 39 ops, 3 Layer-2 gaps, CE8 + CE1 | Exact 39-op match | Exact |
| `lean_v39_heldout_pricing.json` vs `heldout_census.json` | 8 datasets × 3 partitions | 0 mismatches across 24 sums | Exact |
| `m5_bench.rs` diff (`67d6f39ed2653f54` vs `3fd7255fbc8e8cef`) | Only `run_fallback` | 5 hunks, all inside lines `858–1059` | Exact |
