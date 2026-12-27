# Reconciliation with M1 (`6ae1322`), M5 (`4d144b8`), and `v2.1.0-cfar` (`c23c66a`)

This campaign targets **concrete, formally verified reductions in non-forced schema inference
(`rows` constructor + `merge` + `write_schema`/`to_dag`)**, continuing from `c23c66a` without
duplicating active M1 or M5 experiments and without modifying the frozen `v2.1.0-cfar` interface.

## 1. Non-Overlapping Campaign Boundaries

| Campaign / Branch | Commit | Owned Surface | Key Evidence | Status Relative to This Work |
|---|---|---|---|---|
| **M5 Streaming Typed Decode** (`origin/research/m5-streaming-typed-decode`) | `4d144b8` | Normalization `decode` stage (`genson-core/src/normalise/stream.rs`) | `-46.78%` to `-48.11%` decode `Ir`, `-42.18%` to `-45.48%` decode user CPU, RSS `-0.46%` to `+0.93%`, 8/8 parity exact | **Out of scope** — M5 does NOT touch schema inference (`rows`/`merge`/`write_schema`). |
| **M1 Crossover Experiment** (`origin/research/m1-crossover-experiment`) | `6ae1322` | `force_field_types = "map"` workloads (`m1-early-map`, `m1-forced-dag-bypass`, segregated `m1-semantic-correction-postmerge`) | `c0_labels_forced`: `760.0 ms → 27.6 ms` (1T), `7.92M → 104` allocs. `c0_sitelinks_forced`: `2616.9 ms → 411.4 ms` (1T), `30.06M → 1.34M` allocs. **`0.00%` alloc reduction on non-forced production workloads** (`c0_claims_prod`, `s30_claims_prod`, `pp_claims_30`, `c0_labels_prod`, `c0_aliases_prod`) | **Out of scope** — `in-place-summary` explicitly declines (falls back to baseline) whenever `force_field_types` contains `"map"`. `cal_c0_sitelinks_infer` is tracked strictly as a non-interference control. |
| **Lean 4 Foundation** (`origin/research/genson-lean-foundation`) | `69993b0` | Core `Summary` Left-Regular Band algebra, `LowerBounds`, `Counterexamples`, `CostVocab` (39 ops) | Pure core Lean 4 proofs (`leanprover/lean4:v4.37.1`) | **Anchor** for `research/merge_reduction/lean/InPlaceMerge.lean`. |
| **Lean Distillation** (`origin/research/genson-lean-distillation`) | `b155e33` | Mathlib distillation + `AbsorbParity.lean` + `Layer2.lean` | Exact all-fuel absorb parity to `69993b0` | Referenced; we build against `69993b0` (`lake` worktree already cached at `/tmp/genson-lean-wt`). |
| **CFAR Interface `v2.1.0-cfar`** (`research/perf-swarm-5-cost-model`) | `c23c66a` | Frozen physics constants, calibration/blind validation audit, Stage 3 `CostInterface.lean` | 5/5 SHA-256 hashes verified in `research/interface/freeze_receipt.json` | **Immutable** — zero modifications to `research/interface/`, `research/distillate/results/`, `research/lean_interface/`, or `docs/journal/2026-12-26-cost-model*`. |
| **This Campaign (Merge & Alloc Reduction)** | `c23c66a` → | **Non-forced schema inference**: `rows` constructor, `merge`, `write_schema`/`to_dag` | Targets `c0_claims_prod` (`3.87M` allocs, `2,184 ms` 1T / `876 ms` 4T), `pp_claims_30` (`3.16M` allocs, `854 ms` 1T / `493 ms` 4T), `c0_labels_prod` (`423k` allocs, `186 ms` 1T), `c0_aliases_prod` (`290k` allocs, `50 ms` 1T), `s30_claims_prod` (`263k` allocs, `862 ms` 1T) | **Active target** behind opt-in `--features in-place-summary` (plus `--features merge-research` for competing arms in `examples/merge_bench.rs`). |

## 2. Why Non-Forced Inference Still Wastes Work (From M1 `6ae1322` Counters + `v2.1.0-cfar`)

Even with M1 and M5 landed, every non-forced `infer` call goes through `RowStates` → `SchemaBuilder` → `SchemaNode`/`ObjectStrategy` → `Dag`:

- **`infer:c0_claims_prod`** (10,000 rows, 374.8 MB, `processed_count=9,660`):
  - `row_key_hash_hit = 15,443,133`, `row_obj_hash_hit = 3,502,245`, `prop_linear_probe = 30,867,332`
  - `required_sort_key = 653,469` & `state_hash_obj_req_rehash = 653,469` (re-sorts and re-xxhashes every `required` string on every unique object!)
  - `ordermap_lookup = 726,545`, `ordermap_insert = 51,646`, `absorb_interned_visit = 250,374`, `absorb_interned_skip = 492,240` (allocates `FxHashSet<u64>` `Absorbed` on every visited `SchemaNode`!)
  - `required_intersect_key = 220,172` (allocates a temporary `KeySet<&str>` per object merge!)
  - `dag_sym_lookup = 287,645` (re-hashes key strings into `Dag` even though they are already interned!)
  - Total: **3,873,179** allocations (`4.58M` in `cost_bench` 4T incl. harness/Avro), **404.5 MB** churn (`433.2 MB` 4T), **519.2 MB** peak live.
- **`infer:pp_claims_30`** (30 rows, 96.9 MB):
  - `row_key_hash_hit = 2,168,014`, `prop_linear_probe = 2,547,350`, `prop_wide_map_insert = 2,049,089`
  - `dag_sym_lookup = 752,894`, `to_dag_node = 314,513`, `absorb_interned_visit = 319,631`, `ordermap_insert = 81,132`, `ordermap_lookup = 78,050`
  - `required_sort_key = 272,671`, `state_hash_obj_req_rehash = 272,671`, `required_intersect_key = 61,536`
  - Total: **3,159,327** allocations, **540.0 MB** churn, **324.8 MB** peak live.
- **`infer:c0_labels_prod`** (10,000 rows, 13.2 MB, `processed_count=9,910`):
  - `ordermap_lookup = 565,961`, `required_sort_key = 566,554`, `state_hash_obj_req_rehash = 566,554`
  - `row_key_hash_hit = 528,183`, `prop_wide_map_insert = 542,081`
  - Total: **422,977** allocations, **130.3 MB** churn.

M1 (`6ae1322`) verified `0.00%` reduction across all five of these workloads because none of them use `force_field_types = "map"` (except `mainsnak: "record"` on claims).

## 3. Exact Workload Split (Frozen Before Candidate Evaluation)

### Training Set (7 corpora — used for Constructor-First Ladder & Mechanism Ablation)
1. `cal_c0_claims_infer` (`c0.parquet`, `claims`, `claims_infer`, 10,000 rows; Callgrind head 20)
2. `cal_c0_labels_infer` (`c0.parquet`, `labels`, `map_labels`, 10,000 rows; Callgrind head 20)
3. `cal_c0_aliases_infer` (`c0.parquet`, `aliases`, `map_aliases`, 10,000 rows; Callgrind head 20)
4. `cal_syn_wide_infer` (`cal_syn_wide_record.ndjson`, `default_ndjson`, 2,000 rows; Callgrind 200)
5. `cal_syn_narrow_infer` (`cal_syn_narrow_ndjson.ndjson`, `default_ndjson`, 100,000 rows; Callgrind 2,000)
6. `cal_syn_hetero_unions` (`cal_syn_hetero_unions.ndjson`, `default_ndjson`)
7. `cal_syn_deep_escaped` (`cal_syn_deep_escaped.ndjson`, `default_ndjson`)

### Strictly Held-Out Set (11 corpora + 1 M1 non-interference control — opened ONLY after candidate freeze `M-C2`)
1. `val_s30_claims_infer` (`s30.parquet`, `claims`, `claims_infer`, 7,301 rows)
2. `val_pp_claims_infer` (`pp_claims_200.parquet`, `claims`, `claims_infer`, 30 rows)
3. `val_r50_desc_infer` (`r50.parquet`, `descriptions`, `map_descriptions`, 7,000 rows)
4. `val_b1_nested_infer` (`b1_syn_nested_arrays.ndjson`, `default_ndjson`, 100,000 rows)
5. `ho_s30_labels_infer` (`s30.parquet`, `labels`, `map_labels`, 7,301 rows)
6. `ho_s30_desc_infer` (`s30.parquet`, `descriptions`, `map_descriptions`, 7,301 rows)
7. `ho_r50_labels_infer` (`r50.parquet`, `labels`, `map_labels`, 7,000 rows)
8. `ho_adversarial_map_churn` (`ho_adversarial_map_churn.ndjson`, `default_ndjson`)
9. `ho_github_events` (`ho_github_events_and_usual.ndjson`, `default_ndjson`)
10. `ho_b1_mixed_records` (`b1_syn_mixed_records.ndjson`, `default_ndjson`)
11. `ho_b1_heavy_skew` (`b1_syn_heavy_skew.ndjson`, `default_ndjson`)
- **Non-interference control:** `cal_c0_sitelinks_infer` (`c0.parquet`, `sitelinks`, `sitelinks_forced`, 10,000 rows) — MUST decline `in-place-summary` cleanly and match baseline identically.
