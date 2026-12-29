# Independent Read-Only Audit: `research/finalization-direct-compile` (`a0cc6b3`)

- **Branch / Head:** `research/finalization-direct-compile` @ `a0cc6b3123e35e79f1a4f4edf0afc3f4b068656f`
- **Base:** `43621a2fa0c7e0b51bb7ded814b5a585ff2416c5`
- **Scope:** Read-only code, proof-obligation, provenance, receipt-arithmetic, honesty, and composition audit (no files modified).

## Overall Verdict: **PASS WITH NOTES**

Zero blocking findings. Code safety, feature segregation, provenance SHA-256s, receipt parity/arithmetic (66/66 ladder, 90/90 E2E, 33/33 `cold_pipe`, 4/4 fallback, 48/48 ABBA sample hashes), zero bogus 1-`Ir` entries, honest reporting of misses/regressions, and `S1`/`M1`/`M5` non-double-counting all verify cleanly against source and raw receipts. Five non-blocking notes are detailed below.

---

## Blocking Findings

None.

---

## Non-Blocking Notes

1. **Latent cursor-desync edge case in `direct_arrow.rs` error path (`genson-core/src/schema/direct_arrow.rs:237, 273-286`).**
   In `union_branch_resolved`, when `type_resolved(ft_id, ...)` returns `Err(e)`, the error is stored in `first_err = Some(e)` and the loop continues calling `visit_pruned_resolved` on sibling fields. However, inside `type_resolved` (line `237`), `?` returns early on an error inside an inner record's fields *without* calling `visit_pruned_resolved` past the remaining fields of that inner record. That leaves `cursor` / `seen` misaligned for subsequent sibling fields and union branches. Although `first_non_null` still returns `Err`, a misaligned `cursor` can cause a wrong `plan.occ_names[*cursor]` lookup and potentially an out-of-bounds panic if `seen.insert` diverges on a later record. Recommend either returning/skipping cursor alignment cleanly when `type_resolved` fails inside a union branch, or replacing `?` on line `237` with full subtree cursor advancement.
2. **Minor doc drift in `research/finalization_compile/PROOF-OBLIGATIONS.md` (code is exact/stricter):**
   - Line `74` states root `anyOf` lowers via `conversion.rs:153-210` (`document_union` / `document_wrapper`). Ground-truth check against `avrotize-0.2.0/src/converter/definitions.rs:83-122` confirms `avrotize` actually ignores root `anyOf`, reads `type` (`None`), falls back to `json!("string")`, and returns `None` (`[]`). `direct_avro.rs:1035` (`AvroRoot::EmptyArray`) matches `avrotize 0.2.0` **identically**; update `PROOF-OBLIGATIONS.md:74`.
   - Line `58` states depth guard `< 39`; `dag_typed.rs:790, 812, 825` enforces the stricter `< 35` (`>= 35` rejects).
   - Line `107` cites `on_dag/unification.rs:564` for `make_nullable`; after additions on this branch, the segregated `compile-semantic-corrections` implementation is at `genson-core/src/schema/map_inference/on_dag/unification.rs:868-890`.
3. **Structural vs. value-level `decode_hash` in `finalise_probe.rs` (`genson-core/src/finalise_probe.rs:735-742` and `1137-1144`).**
   Both baseline `stage_cold_pipe_decode` and candidate `stage_cold_pipe_direct_arrow` compute `decode_hash` over `(batch.num_columns(), batch.len())` per batch rather than decoded cell contents. Parity is internally consistent across all 33/33 `cold_pipe` runs, but the hash validates row/column batch geometry rather than cell-level bytes.
4. **Extra baseline-only entries in `candidate_summary.json`.**
   `e2e_avro` contains 17 keys and `cold_pipe` contains 13 keys, whereas `candidate_e2e_and_cold_pipe.json` contains 15 and 11 corpora respectively. The 2 extra entries (`syn_unify_hetero_200`, `syn_many_unions_100`) hold baseline-only `base_*` fields with no candidate keys.
5. **Theoretical `u32` truncation in `dag_typed.rs:407-410`.**
   `sym_spans.len() as Sym` and `sym_buf.len() as u32` are unchecked casts (harmless for realistic schemas, worth keeping in mind if ever hardening for adversarial 4 GiB inputs).

---

## Verification Table

| Area | Check | Exact Location / Reference | Verified Value | Status |
|---|---|---|---|---|
| **1. Feature contracts** | Default features empty | `genson-core/Cargo.toml:33` | `default = []` | PASS |
| | No dependency version changes | `git diff 43621a2..a0cc6b3 -- Cargo.toml Cargo.lock genson-core/Cargo.toml` | Only 8 lines added in `[features]`; 0 dep/lockfile edits | PASS |
| | Mutual-exclusion guard | `genson-core/src/lib.rs:4-14` | `compile_error!` guards `compile-semantic-corrections` vs `compile-typed-dag`, `compile-direct-avro`, `compile-direct-arrow` | PASS |
| | Zero `unsafe` in new compilers | `dag_typed.rs`, `direct_avro.rs`, `direct_arrow.rs`, plus full `genson-core/src/` diff | `0` matches in all 3 files and `0` in `git diff -- genson-core/src/` | PASS |
| | Semantic corrections gated | `schema/core.rs:287-306`, `on_dag/unification.rs:849-917` | `is_untyped_array` and `make_nullable` strictly gated behind `#[cfg(feature = "compile-semantic-corrections")]`; `compile-typed-dag` preserves drop-null-on-multitype quirk | PASS |
| **2. Proof / exactness** | `dag_type_rank` parity | `dag_typed.rs:241-243, 432-448` vs `schema.rs:126-138` | Delegates to `crate::schema::type_string_rank`; returns `100` otherwise | PASS |
| | `sym` & `sort_string_items` | `dag_typed.rs:397-421, 943-956` | Bytewise UTF-8 slice comparison via `sym_buf.as_bytes()` | PASS |
| | `to_dag_with_keywords` → `required_to_dag_fast` | `object.rs:898-932, 937-986, 1004-1015` | `props_obj` order matches `self.properties.iter()`; reuses `Sym`s and sorts `&str` | PASS |
| | Single-pass `f2 ∘ f1` + `core.rs:289` | `direct_avro.rs:950-1013, 1154-1172` | `collect_anyof_scalars` runs pre-`f2`; `is_untyped_array` matches string `"array"` only | PASS |
| | `lower_record_obj` empty `field_name` | `direct_avro.rs:1174-1198` vs `avrotize-0.2.0/src/converter/conversion.rs:611-614` | Falls back to `parent_rec_name`, identical to `avrotize` | PASS |
| | `arr.dedup()` & root `type_id == UNSET` | `direct_avro.rs:561, 1035` vs `avrotize-0.2.0/src/converter/definitions.rs:83-122` | Adjacent dedup + `AvroRoot::EmptyArray` match `avrotize` (see Note 2) | PASS |
| | `type_id` array element & `["null","null"]` guards | `dag_typed.rs:691-699`, `direct_avro.rs:1267` | Non-string `type` elements and `non_null_cnt == 0` rejected by `F_SUBTREE_EXOTIC` | PASS |
| | `visit_pruned_resolved` & `Bytes` error | `direct_arrow.rs:84-112, 423` vs `parquet.rs:534` | `Err("Unsupported Avro type: bytes".to_string())` matches (see Note 1) | PASS |
| **3. Provenance & math** | `frozen_predictions.json` unchanged | `git diff 475403e..a0cc6b3 -- research/finalization_compile/frozen_predictions.json` | `0` diff bytes | PASS |
| | Baseline SHA-256s in `frozen_predictions.json` | `research/finalization_compile/data/` | `baseline_census.json`: `5a6e90069bd48310ab1077959b0373d0152bdb50c0e8be1296658647289809dd`; `baseline_ladder_cg.json`: `f185933d4f6ce3dc94903eb2ff911932465225c3b7350f260b3e13d2654992a9`; `baseline_ladder_alloc.json`: `f886adf295ed7d07eb3701984f3987a258240f4a09f87084fd9eb7c1e34d117c`; `baseline_e2e_and_cold_pipe.json`: `2e4fc522221b45aa9e0fcb3c4acf27978ad3b8dba77fd4d001e83c4ed449ce56`; `primitive_costs.json`: `ea6862eb454c2282cfaba63d6c72c067d9cdf306ef02134c626d445cc8437285` (5/5 exact match) | PASS |
| | `candidate_provenance.json` binaries | `research/finalization_compile/data/candidate_provenance.json` | All `14` binaries present (`base/c1/c2/c3` × `cg/alloc/rel` + `cp1_base_{cg,alloc}`) | PASS |
| | Ladder parity (`f0_checksum`, `avro_*`, `arrow_*` + `c1` `json_schema_*`) | `baseline_ladder_cg.json` vs `candidate_ladder_cg.json` | **`66/66`** (`0` fails; `c2/c3` skip `json_schema_hash`/`bytes`, recorded as `0`) | PASS |
| | E2E parity (`schema_hash`) | `baseline_e2e_and_cold_pipe.json` vs `candidate_e2e_and_cold_pipe.json` | **`90/90`** (`0` fails) | PASS |
| | `cold_pipe` parity (`schema_hash` & `decode_hash`) | `cold_pipe_cg.schema_hash`, `cold_pipe_alloc.decode_hash` vs `candidate_e2e_and_cold_pipe.json` | **`33/33`** `schema_hash`, **`33/33`** `decode_hash` (`0` fails; see Note 3) | PASS |
| | Fallback parity & break-even | `candidate_fallback.json` | **`4/4`** `hash_match=true`; `delta_pct` & `c2_vs_c1_delta_pct` exact to 3 decimals; `p_early=p_last=0`, `a*_min=0.0` | PASS |
| | No bogus `1 Ir` entries | `candidate_ladder_cg.json` | **`0`** entries with `val == 1` (smallest non-zero is `8` for `stage_f2a_preprocess`) | PASS |
| | `candidate_summary.json` recomputation | C1 (6), C2 (7), C3 (6), `e2e_avro` (15), `cold_pipe`+`C3+M5` (11), `abba_rss` (16 pairs) | **`0` diffs** across all metrics, `F1`/`F2+dd` splits, allocs/bytes, `round(decode_ir * 0.4678)`, raw sample medians, and `48/48` ABBA sample hash parity (see Note 4) | PASS |
| **4. Honesty & composition** | 6 stop rules & band hits | `MODEL-VS-ACTUAL.md` §1–§2 | All 6 gates evaluated; C1 **`1/6 IN`** (`5/6 OUT`: `real_pp_claims_30`, `real_x1818_l26_wiki`, `real_claims_pq`, `real_x1818_l12_wiki`, `real_x1818_l26_def`); C2 **`7/7 IN`**; C3 **`6/6 IN`** | PASS |
| | Pre-gate F1 fix & C3 claims `cold_pipe` rejection | `MODEL-VS-ACTUAL.md` §5.1–§5.2; `finalise_bench.rs:1080,1096-1106,1199-1204`; `finalise_probe.rs:678,702,745` | Exact harness lines verified (`build_merged_builder`, `opt_rows`, `emit_json_string` + `hash_bytes` inside `measured(...)`); regression claim explicitly rejected | PASS |
| | Special RSS / alloc / jitter notes | `MODEL-VS-ACTUAL.md` §2.1, §3.3 | `syn_sc_narrow` 4T raw RSS oscillates `[37.7..41.6 MB]` across all 4 arms; `real_pp_claims_30` 1T `c3` bimodal `[1652.0, 1579.6, 808.9, 1121.6, 815.2]`; `real_x1818_l26_def` `F1` bytes `2.64 MB → 4.93 MB` (`+60.96%` total, allocs `-72.86%`, `peak_live` `104.48 MB → 103.91 MB`) | PASS |
| | Fallback `c2 vs base` & `c2 vs c1` | `MODEL-VS-ACTUAL.md` §4; `finalise_probe.rs:756-775` | Both comparisons disclosed; `F4`/`F5a` deletion inside `c2` fallback path accurately explained | PASS |
| | Regime 3 negative disclosure | `MODEL-VS-ACTUAL.md` §6 vs `baseline_e2e_and_cold_pipe.json` | Exact match: `syn_sc_narrow` `0.046%` (`0.018%` cp), `real_labels_pq_forced` `0.005%`, `real_labels_pq_map` `0.144%` (`0.067%` cp, `unattr=1.30M`), `syn_sc_usual` `0.355%`, `syn_sc_events` `0.481%` (`0.195%` cp, `unattr=4.43M`) | PASS |
| | `S1` / `M1` / `M5` non-double-counting | `COMPOSITION-S1-M1-M5.md` §1–§5 | `S1` excludes `C1`'s `F1` overlap; `M1` forced-map only (`0.00%` on claims/entities/wide); `M5` disjoint on `Decode` with exact `0.4678` multiplier and `0` double counting | PASS |
