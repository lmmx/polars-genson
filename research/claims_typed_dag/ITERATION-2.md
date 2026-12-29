# Iteration 2: Eliminating the Remaining Typed-IR (`r2u1`) Bottlenecks

## 1. Targeted Bottlenecks & Refinements

Iteration 1 Callgrind profiling of `r2u1` (`dag-typed-ir,unify-dense-slab`) on `real_pp_claims_30` (`285.50M Ir` across `F1 + F2b + drop_dag`) identified four genuine algorithmic/structural bottlenecks rather than microscopic tweaks:

1. **Lazy on-demand `canon_hash` + O(1) structural fast-reject in `Dag::same`** (`genson-core/src/dag_typed_ir.rs`):
   - Iteration 1 eagerly computed a 64-bit `canon_hash` over every property and required bit of every newly interned `RecordTerm` (`35.43M Ir` self), even though `Dag::same(a, b)` with `a != b` is called on a tiny fraction of interned records.
   - Iteration 2 splits flags from hashing: `compute_rec_flags` computes only the 1-byte summary bitmask (`FLAG_NULL_SCHEMA | FLAG_CONTAINS_ANYOF | FLAG_ANY_NULLABLE`) in a linear pass; `canon_hash` is stored lazily (`0` sentinel, non-zero via `non_zero_hash`, lazily allocated `rec_canon_hashes` / `canon_hashes` so zero bytes are allocated when `same(a, b)` never meets distinct IDs). `intern_record_shared` passes precomputed flags directly in O(1) (`rec_make_twin_slow` is `#[cold]`).
   - `Dag::same(a, b)` performs O(1) structural fast-reject before touching `canon_hash`: mismatched tags, distinct `STR_TAG`/`IMM_TAG` pairs, `REC_TAG` vs `IMM_TAG`, `REC_TAG` shape mismatches (`props_len`, `is_nullable`, `req_kind == REQ_NONE`, `req_len`, 1-property key mismatch), and direct 2-key array-schema unwrapping (`{"type": ..., "items": ...}` -> `same(type_a, type_b) && same(items_a, items_b)`).
2. **Exact quotient path homomorphism (`H(p.f) == H(f).or(H(p))`) with per-symbol dot bitset** (`genson-core/src/schema/map_inference/on_dag.rs`, `on_dag/unification.rs`, `dag_typed_ir.rs`):
   - In `F2b`, the `path: Sym` threaded through unification is observed in only two places: `promotion_field_name(path)` (which inspects only the leaf component after the last `'.'`) and the `pairs` memo key.
   - Because `H(p.f) = H(f)` whenever `f` contains no `'.'` (and `H(p)` when `f` is empty), quotienting `path` to its leaf component eliminates all `self.paths` heap string allocations (`12,143` remaining `F2b` allocations in Iteration 1) and increases `self.pairs` cache reuse across identical promotion fields (e.g. `mainsnak`, `datavalue`, `qualifiers`).
   - `Dag::sym` maintains a lazy per-symbol `sym_dot_bits: Vec<u64>` bitset (`0` bytes allocated when no symbol contains `'.'`), giving O(1) `sym_has_dot(sym)` with `#[cold] fn join_with_dots` fallback whenever a field name literally contains `'.'`. Entry points normalize `path` via `normalize_promo`, while raw `field` continues to be passed unchanged to `unify_anyof_schemas` and `promoted_key`.
3. **Short-string zero-`memcmp` symbol interning** (`genson-core/src/dag_typed_ir.rs`):
   - `Dag::sym` and `lookup_sym` hash/probe short keys (`<= 8` bytes, covering the bulk of Wikidata keys like `type`, `id`, `rank`, `hash`, `value`, `P31`, `P106`, ...) using `bytes_prefix_u64_fast(b)` + `hash_sym32(b, prefix)`. On `b.len() <= 8`, bucket probes check `(en - st) == b.len() && sym_prefixes[idx] == prefix` without touching `sym_buf` or calling `libc::__memcmp`. The table-growth check is moved off the hot hit path.
4. **Inlined direct-slice `RecordTerm` unification + zero-`TermMeta` tag-direct predicates** (`genson-core/src/schema/map_inference/on_dag/unification.rs`, `genson-core/src/genson_rs/node.rs`):
   - Replaced non-inlined `PropsView::for_each` closures (`542k` calls in Iteration 1) with direct slice loops in `unify_two_records_slab`.
   - Added tag-direct predicates (`is_object`, `rec_is_nullable`, `is_record_fast`, `is_map_fast`, `is_empty_record_fast`, `is_null_schema_fast`, `is_scalar_direct_fast`, `is_array_direct_fast`, `contains_anyof_fast`, `nullable_type_fast`, `base_type_fast`), `is_arena_id` guard in `normalise_nullable_dag`, stack `[Id; 2]` fast path in `unify_array_schemas`, split `#[inline(always)] make_nullable` + `#[cold] make_nullable_slow`, and single-strategy scalar/object leaf dispatch in `SchemaNode::to_dag`.

### Bugs Caught & Fixed by Callgrind During Iteration 2a -> 2b

- **Global `any_sym_has_dot: bool` tripped on root `$schema` URI (`syn_sc_claims`):** A global boolean caused `http://json-schema.org/schema#` to force `join_with_dots` on every field of `syn_sc_claims`, adding `29,735` heap allocations. Replacing it with per-symbol `sym_dot_bits` dropped `syn_sc_claims` `F2b` allocations from `29,735` to `2,142` (`-99.72%` total vs `base`).
- **Missing low-bit avalanche in Iteration 2a `hash_sym32` for big-endian prefixes:** Keys `P1..P99999` collided in low hash bits, inflating `Dag::sym` to `135.4M Ir` on `real_pp_claims_30`. Switching `b.len() <= 8` hashing to `splitmix64(prefix.swap_bytes() ^ (b.len() as u64))` cut `real_pp_claims_30` `F1` from `181.5M` to `86.76M Ir` (`-78.43%` vs `base`, `-26.80%` vs Iteration 1).

## 2. Gate-0 Exactness Verification (100% Pass, 0 Mismatches)

- **Unit tests:** `cargo test --locked -p genson-core --features finalise-bench,dag-typed-ir,unify-dense-slab,record-avro --lib` passed with `0` warnings.
- **Exact decoded differential fuzzing + active pruning (`finalise_compile_parity`):** `7 passed; 0 failed` (`2,000 / 2,000` full decoded Arrow `StructArray` + ordered pruned-value cases across `1,000` distinct seeds × `2` map encodings; active 7-row `claims_prune.jsonl` control verified exact with `pruned_values > 0`).
- **Full 26-corpus + 4-fallback byte/IPC sweep (`--mode verify`):** `264 / 264` checks passed with `0` mismatches across all 22 `finalise_bench` corpora + 4 guard schemas × 5 consumers (`json`, `avro`, `pipe native=0`, `pipe native=1`, `metadata`) for both `r2u1` and `r2u1 + record-avro` vs `base`, plus all 4 `--mode fallback` kinds.
- **Untouched contracts:** `git diff master -- genson-core/src/schema/record_avro.rs` is `0` bytes; `DirectSlot` untouched; `Cargo.lock` diff is `0` bytes; `default = []`; `0` `unsafe` blocks; `FROZEN-GATES.json` SHA-256 unchanged (`cb2d85c7e28cc3c930c7b8ad4d42d0ff29aa9ba00bf04fe5ee5a5705d455aaa7`).

## 3. Gate 1: Stage Budget (`F1 + F2b + drop_dag`) — PASS

Sources: `data/iter2_stage_ir.json`, `data/iter2_alloc.json`, `data/iter1_stage_ir.json`, `data/iter1_alloc_stage.json`.

| Corpus | `F1` (M) | `F1` vs `base` | `F2b` (M) | `dd` (M) | `F1+F2b+dd` (M) | vs `base` | vs `c1` | vs Iter 1 | `F1+F2b` Allocs (`Δ%` vs `base`) | `F1+F2b` Bytes (`Δ%` vs `base`) | `F1` Bytes vs `base` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `real_pp_claims_30` | 86.76 | -78.43% | 111.38 | 0.01 | **198.16** | **-87.00%** | **-77.75%** | -30.59% | **1,786 (-99.81%)** | **15.20 MB (-90.08%)** | -50.67% |
| `syn_sc_claims` | 63.15 | **-65.83%** | 77.02 | 0.01 | **140.18** | **-83.95%** | **-66.68%** | -25.18% | **2,294 (-99.72%)** | **10.11 MB (-88.21%)** | -59.43% |
| `real_x1818_l26_wiki` | 18.51 | -79.19% | 30.18 | 0.01 | **48.70** | **-87.49%** | **-78.66%** | -33.22% | **659 (-99.74%)** | **4.73 MB (-88.63%)** | -51.08% |
| `real_x1818_l12_wiki` | 4.74 | -80.38% | 9.21 | 0.00 | **13.96** | **-87.93%** | **-79.30%** | -34.08% | **348 (-99.57%)** | **1.17 MB (-91.28%)** | -48.62% |
| `real_claims_pq` | 4.47 | -80.07% | 9.11 | 0.00 | **13.59** | **-87.47%** | **-79.02%** | -34.44% | **269 (-99.62%)** | **1.37 MB (-89.04%)** | -29.57% |
| `real_x1818_l26_def` | 18.67 | -79.01% | 4.51 | 0.00 | **23.19** | **-75.86%** | **-71.78%** | -25.94% | **1,119 (-93.89%)** | **1.71 MB (-48.26%)** | **-50.03%** |
| `real_prune_sensors` | 0.03 | -23.89% | 0.03 | 0.00 | **0.06** | **-48.00%** | **-9.64%** | -9.75% | **70 (-74.17%)** | **6.16 KB (-58.02%)** | -43.73% |

**Gate 1 check:** `5 / 5` claims corpora clear `>= 65%` `Ir` reduction (`-83.95%` to `-87.93%`), `5 / 5` clear `>= 75%` allocation reduction (`-99.57%` to `-99.81%`, up to `518×` fewer), `5 / 5` clear `>= 35%` further `Ir` reduction over `c1` (`-66.68%` to `-79.30%`), `syn_sc_claims` `F1` is `-65.83%` (`<= 0.0%`), and `real_x1818_l26_def` `F1` bytes is `-50.03%` (`<= 0.0%`).

**Remaining `real_pp_claims_30` stage profile (`198.16M Ir`, `~5.1%` of total `lifetime_window`):** flat across irreducible operations (`unify_two_records_slab` `42.0M`, `Dag::sym` `40.9M`, `to_dag` `24.4M`, lazy `canon_hash` `21.6M`, `intern_record_from_entries` `18.6M`), indicating no further large claims-specific compilation bottleneck remains.

## 4. Gate 2: Full-Lifetime Claims (`Ir`, Bytes, 16-Process 1T/4T Wall & RSS) — PASS

Sources: `data/iter2_lt_claims.json`, `data/iter2_alloc.json`, `data/iter2_wall_claims_vs_base.json`, `data/iter2_wall_claims_vs_c1_ra.json`, `data/iter2_lt_guards_ra_fb.json`.

### 4.1 `r2u1` vs `base` (16 fresh processes per arm and width, 8 forward/reverse pairs)

| Consumer | Corpus | `Ir` Δ% | Bytes Δ% | Peak Live Δ% | 1T Wall Δ% (wins) | 4T Wall Δ% (wins) | 1T / 4T RSS Δ% |
|---|---|---:|---:|---:|---:|---:|---:|
| `avro` | `real_pp_claims_30` | **-29.82%** | -25.94% | -0.82% | **-20.21% (12/16)** | **-41.25% (14/16)** | -0.90% / +1.56% |
| `avro` | `syn_sc_claims` | **-33.01%** | -23.70% | +0.00% | -18.73% (12/16) | **-36.19% (16/16)** | +0.05% / +0.34% |
| `avro` | `real_x1818_l26_wiki` | **-25.33%** | -14.36% | +0.00% | **-21.35% (12/16)** | **-22.39% (13/16)** | +0.06% / +0.50% |
| `avro` | `real_x1818_l12_wiki` | **-47.41%** | -30.57% | +0.00% | **-37.83% (14/16)** | **-40.06% (14/16)** | -6.05% / +0.13% |
| `avro` | `real_claims_pq` | **-43.79%** | -24.90% | -10.64% | **-44.13% (15/16)** | **-44.46% (16/16)** | -14.41% / -3.59% |
| `pipe` | `real_pp_claims_30` | **-15.57%** | -16.62% | +0.00% | +34.55% (8/16)\* | **-27.16% (14/16)** | -0.35% / +1.91% |
| `pipe` | `syn_sc_claims` | **-24.13%** | -20.95% | +0.00% | **-20.93% (11/16)** | **-36.21% (14/16)** | +0.01% / +0.90% |
| `pipe` | `real_x1818_l26_wiki` | **-17.03%** | -11.65% | +0.00% | -19.26% (14/16) | -8.01% (10/16) | -0.01% / -1.20% |
| `pipe` | `real_x1818_l12_wiki` | **-37.20%** | -27.25% | +0.00% | **-34.58% (16/16)** | **-35.60% (15/16)** | +0.46% / +0.58% |
| `pipe` | `real_claims_pq` | **-35.30%** | -22.22% | -5.45% | **-28.11% (15/16)** | **-37.38% (15/16)** | -4.50% / -3.08% |

\* Note on cloud-VM burst throttling: in `real_pp_claims_30` `pipe` 1T, individual samples split into two discrete clusters (`1.37–2.04s` vs `3.42–4.29s` across both arms, `8/16` wins; `r2u1`'s fast cluster was `1.37–2.04s` vs `base`'s `1.54–2.18s`), while `4T` (`-27.16%`, `14/16`) and deterministic `Ir` (`-15.57%`) were unaffected.

**Gate 2 vs `base` check:**
- Avro `Ir`: `5 / 5` clear `>= 20%`; Avro both-width wall: **`4 / 5`** clear `>= 20%` (gate `>= 3`).
- Pipe `Ir`: `5 / 5` clear `>= 15%`; Pipe both-width wall: **`3 / 5`** clear `>= 15%` (gate `>= 2`).
- Peak RSS: worst `+1.91%`, best `-14.41%` (gate `<= +5.0%`).

### 4.2 `r2u1` vs `c1` Incremental & Untouched `record-avro` Composition (`r2u1-ra` vs `base-ra`)

| Consumer | Corpus | `r2u1` vs `c1` `Ir` Δ% | `r2u1` vs `c1` 1T / 4T Wall Δ% (wins) | `r2u1` vs `c1` RSS Δ% | `r2u1-ra` vs `base-ra` `Ir` Δ% | `r2u1-ra` vs `base-ra` 1T / 4T Wall Δ% (wins) |
|---|---|---:|---:|---:|---:|---:|
| `avro` | `real_pp_claims_30` | **-17.14%** | -13.78% (11/16) / **-27.67% (13/16)** | +0.03% / +1.09% | **-30.78%** | **-24.01% (13/16) / -47.16% (15/16)** |
| `avro` | `syn_sc_claims` | **-15.67%** | +13.79% (5/16) / **-14.55% (13/16)** | +0.01% / -0.00% | **-33.17%** | **-20.15% (13/16) / -40.21% (15/16)** |
| `avro` | `real_x1818_l26_wiki` | **-15.23%** | **-23.24% (15/16)** / -11.15% (10/16) | -0.01% / -0.98% | **-25.19%** | **-22.45% (15/16) / -19.04% (12/16)** |
| `avro` | `real_x1818_l12_wiki` | **-32.28%** | **-35.77% (16/16) / -28.66% (14/16)** | +0.47% / +0.02% | **-47.49%** | **-46.81% (16/16) / -38.28% (14/16)** |
| `avro` | `real_claims_pq` | **-29.95%** | **-32.09% (14/16) / -30.71% (16/16)** | -4.84% / +0.36% | **-43.54%** | **-41.82% (15/16) / -33.80% (14/16)** |
| `pipe` | `real_pp_claims_30` | -8.24% | -36.14% (10/16) / **-23.18% (12/16)** | +0.29% / +1.03% | — | — |
| `pipe` | `syn_sc_claims` | **-10.69%** | **-18.49% (12/16) / -21.87% (14/16)** | +0.05% / +0.14% | — | — |
| `pipe` | `real_x1818_l26_wiki` | -9.80% | -9.23% (11/16) / -9.45% (14/16) | -0.09% / +0.10% | — | — |
| `pipe` | `real_x1818_l12_wiki` | **-23.86%** | **-20.71% (15/16) / -20.43% (15/16)** | +0.36% / +0.43% | — | — |
| `pipe` | `real_claims_pq` | **-23.04%** | **-27.57% (14/16) / -19.09% (14/16)** | +0.46% / +0.17% | — | — |

**Gate 2 vs `c1` check:** `5 / 5` Avro + `3 / 5` Pipe clear `>= 10%` further `Ir` reduction (gate `>= 3`); **`2 / 5` Avro** (`real_x1818_l12_wiki`, `real_claims_pq`) and **`3 / 5` Pipe** (`syn_sc_claims`, `real_x1818_l12_wiki`, `real_claims_pq`) clear `>= 10%` both-width wall with `>= 12/16` wins on both widths (gate `>= 2`); worst RSS delta vs `c1` is `+1.09%` (gate `<= +2.0%`). Composition with untouched `record-avro` improves all 5 claims by `-25.19%` to `-47.49%` `Ir` and `10 / 10` width-corpus pairs with `12–16/16` wins (plus `real_prune_sensors` `-24.22%` `Ir`, `real_x1818_l26_def` `-6.49%` `Ir`).

## 5. Gate 3: Small-Schema, Non-Claims, & Exotic Fallback Guards — PASS

Sources: `data/iter2_lt_claims.json`, `data/iter2_lt_guards_ra_fb.json`, `data/iter2_alloc.json`, `data/iter2_alloc_extra_guards.json`, `data/iter2_wall_guards.json`, `data/iter2_wall_sensors_confirm.json`, `data/iter2_wall_fallback.json`.

### 5.1 Small-Schema Control (`real_prune_sensors`, `~0.4–0.7ms` process runtime)

| Consumer | `Ir` Δ% (gate `<=0%`) | Bytes Δ% (gate `<=+0.5%`) | Initial 1T pri / rot | Initial 4T pri / rot | Confirm 1T pri / rot | Confirm 4T pri / rot |
|---|---:|---:|---:|---:|---:|---:|
| `avro` | **-17.15%** | **-14.69%** | -3.24% / -0.91% | +23.18% / +4.97% | -2.87% / +2.39% | +6.01% (11/16) / +4.35% |
| `pipe` | **-11.98%** | **-4.44%** | -6.17% / -4.39% | -6.09% / +9.21% | -1.82% / -3.82% | +2.83% / -0.09% |
| `metadata` | **-11.76%** | **-4.41%** | +4.10% / +1.77% | +4.10% / -8.07% | -8.38% / +0.27% | -4.90% / -9.52% |

Zero-alloc `Dag::new()` completely eliminates `c1`'s `+16.78%` bytes and `+74.4% / +76.0%` wall regressions on `real_prune_sensors`; no consumer regresses `> +5.0%` across both widths in primary and rotated orders (note also that an additional diagnostic 4T `avro` pair measured `-3.76%` with `10/16` wins and `-6.87%` CPU time; sub-millisecond 4T jitter is dominated by Rayon worker wakeups).

### 5.2 All 11 Non-Claims Guards (`avro`, 16 fresh processes per arm & width)

| Corpus | `Ir` Δ% (gate `<=+1%`) | Bytes Δ% (gate `<=+2%`) | 1T Wall Δ% (wins) | 4T Wall Δ% (wins) | 1T / 4T RSS Δ% |
|---|---:|---:|---:|---:|---:|
| `syn_sc_narrow` | +0.46% | -0.07% | +0.96% (7/16) | +7.57% (7/16) | +0.42% / +0.14% |
| `syn_sc_events` | +0.19% | -0.41% | -3.65% (10/16) | -5.09% (11/16) | +0.41% / +0.35% |
| `real_labels_pq_map` | +0.01% | -0.21% | +6.48% (8/16) | +2.47% (4/16) | +0.37% / +1.96% |
| `real_labels_pq_forced` | +0.18% | -0.00% | +0.88% (8/16) | +0.86% (7/16) | -0.10% / +1.03% |
| `real_x1818_l26_def` | **-6.38%** | **-0.68%** (gate `<=+0.5%`) | -4.49% (10/16) | -2.58% (12/16) | +0.01% / -0.08% |
| `real_x1818_l12_def` | **-12.44%** | -1.74% | -6.96% (12/16) | -13.86% (15/16) | -5.81% / +0.30% |
| `syn_wide_norewrite_2000` | **-2.09%** | -1.34% | +2.68% (5/16) | -4.46% (11/16) | +0.34% / +0.09% |
| `guard_clean` | **-5.28%** | -2.67% | -2.22% (12/16) | -4.47% (15/16) | +1.35% / +1.00% |
| `guard_first` | **-5.28%** | -2.67% | -7.08% (11/16) | -9.41% (12/16) | +1.09% / +0.17% |
| `guard_last` | **-5.28%** | -2.67% | -1.33% (11/16) | -3.26% (13/16) | +1.31% / +0.54% |
| `guard_depth` | **-5.11%** | -2.76% | -8.12% (13/16) | -2.97% (9/16) | +0.74% / +0.48% |

All 11 non-claims guards pass every Gate 3 threshold (`Ir <= +0.46%`, bytes strictly `<= 0.00%`, zero sustained both-width wall regression `> +5.0%`, `real_x1818_l26_def` bytes `-0.68%`).

### 5.3 Exotic Fallback Probes (`run_fallback_schema_probe`, `r2u1-ra` vs `base-ra`)

| Kind | `Ir` Δ% (gate `<=+1%`) | Initial `n=16` Wall Δ% (wins) | Confirm `n=32` Wall Δ% (wins) |
|---|---:|---:|---:|
| `early_root` | **-2.59%** | +1.68% (8/16) | **-0.66% (22/32)** |
| `last_prop` | **-2.67%** | +8.40% (6/16) | **+0.24% (20/32)** |
| `depth_36` | **-6.56%** | +2.39% (5/16) | **+2.11% (17/32)** |
| `admitted_wide` | **-2.67%** | +1.28% (7/16) | **-6.31% (24/32)** |

All 4 exotic fallback probes have negative deterministic `Ir` overhead (`-2.59%` to `-6.56%`) and clear the `<= +5.0%` wall gate (`-6.31%` to `+2.11%` with `17–24/32` wins).

## 6. Next Step

`r2u1` (`dag-typed-ir,unify-dense-slab`) passes Gates 0, 1, 2, and 3 on all criteria. Next: commit and push CP3, then invoke a fresh read-only independent audit (Gate 4) covering soundness of `PO-1`..`PO-4` and Iteration 2 refinements, untouched contracts, and receipt arithmetic before creating the isolated opt-in candidate branch.
