# Gate 4 Independent Read-Only Review (`r2u1` = `dag-typed-ir,unify-dense-slab`)

An independent read-only audit reviewed `r2u1` at CP3 (`a72115b`) against `master@ae35c7a` and `FROZEN-GATES.json` (SHA-256 `cb2d85c7e28cc3c930c7b8ad4d42d0ff29aa9ba00bf04fe5ee5a5705d455aaa7`).

## 1. Initial Audit Findings (CP3 `a72115b` -> FAIL — 2 Blocking Bugs)

Core `r2u1` architecture (`dag_typed_ir.rs` short-string interning, `sym_dot_bits`, lazy `canon_hash` + `Dag::same`, `RecordTerm` / `PO-3` deferred `required`, `U1` dense-slab `sym_slot` stamping, quotient path homomorphism, `materialize_tree_for_avro`, untouched contracts, and Gate 1–3 arithmetic) passed adversarial review, while two surgical soundness/panic bugs were identified in `genson-core/src/schema/map_inference/on_dag/unification.rs`:

1. **Out-of-bounds slice panic in `kinds_clash` (`unification.rs:2313`):** Under `compile-typed-dag` / `dag-compact` / `dag-typed-ir`, a fixed `[Sym; 4]` buffer incremented `extra_count` past `4` before slicing `extra[..extra_count as usize]`, panicking on `>= 6` distinct non-standard type names (e.g. `{"type": ["a", "b", "c", "d", "e", "f"]}`).
2. **Missed immediate unwrap in `normalise_nullable_dag` & `normalise_nullable` (`unification.rs:19-29, 76-87`):** Under `dag-typed-ir`, the `while Dag::is_arena_id(schema)` loop skipped the 6 `IMM_TAG` nullable-array immediates (`NULLABLE_ARR_BASE..NULLABLE_ARR_BASE + 6`, i.e. bare `["null", "object"|"array"|"string"|"number"|"integer"|"boolean"]`), diverging from `master@ae35c7a` on schemas containing bare nullable-type arrays inside `properties`.

Two minor non-blocking notes were also raised: typos in `ITERATION-2.md` (`6.18 KB` -> `6.16 KB`, `1.37–1.86s` -> `1.37–2.04s`) and archival of the extra `real_prune_sensors` 4T `avro` diagnostic confirmation.

## 2. Fixes & Regression Tests Applied

1. **`kinds_clash` (`unification.rs:2298-2329`):** Replaced `[Sym; 4]` with `extra_count: u8` + `extra_sym: Sym`, immediately returning `true` on a second distinct non-null non-standard type symbol (two distinct non-standard types unconditionally survive `coerced` and `!= kw::NULL` and clash).
2. **`Dag::unwrap_nullable_arr_imm` (`dag_typed_ir.rs:877-885`, `unification.rs:28, 86`):** Added a wrap-safe `u32` range unwrap `(id.wrapping_sub(NULLABLE_ARR_BASE)) < 6 => STR_TAG | (kw::OBJECT + off)` applied immediately after the `while Dag::is_arena_id(schema)` loop in both `normalise_nullable_dag` and `OnDag::normalise_nullable`.
3. **Regression tests (`genson-core/src/tests/on_dag.rs:617-708`, `test_rewrite_on_dag_edge_cases_audit`):** Added `rewrite_with_values` vs `rewrite_on_dag` parity tests (`coerce_strings ∈ {false, true}`) covering `>= 6` non-standard types, bare `["null", "string"]`, nested `["null", ["null", "string"]]`, all 6 `NULLABLE_ARR_BASE` immediates, literal `"anyOf"` property keys, and dotted/empty field names under `force_scalar_promotion`.
4. **Post-audit re-verification (`data/iter2_post_audit_check.json`):**
   - `--lib` unit tests passed across `default`, `compile-typed-dag`, `dag-compact,unify-dense-slab`, `dag-typed-ir`, and `finalise-bench,dag-typed-ir,unify-dense-slab,record-avro` (`168 passed; 0 failed`, `0` compiler warnings on `r2u1 + record-avro`).
   - Release `finalise_compile_parity` passed (`7 passed; 0 failed`, `2,000 / 2,000` decoded Arrow/pruning differential cases + active 7-row `claims_prune.jsonl`).
   - Full `--mode verify` sweep: `264 / 264` checks passed, `0` mismatches.
   - Post-audit Callgrind stage `Ir`: `real_pp_claims_30` = `206.35M` (`-86.46%` vs `base`, `-76.83%` vs `c1`); `real_prune_sensors` = `55,955` (`-48.95%` vs `base`, `-11.30%` vs `c1`).
   - Archived `real_prune_sensors` `avro` 4T confirmation (`n=16` per order): primary `+1.80%` (`11/16` wins, CPU `-3.94%`), rotated `-8.35%` (`10/16` wins, CPU `-5.51%`).

## 3. Final Re-Audit Verdict: **PASS**

The independent read-only auditor re-verified the diff, regression tests, post-audit receipt arithmetic, and untouched contracts:

| Contract / Gate | Requirement (`FROZEN-GATES.json`) | Verified Result | Status |
|---|---|---|---|
| `record_avro.rs` diff vs `ae35c7a` | `0` bytes | `0` bytes | PASS |
| `DirectSlot` (`interned.rs`) diff | `0` bytes | `0` bytes | PASS |
| `Cargo.lock` diff vs `ae35c7a` | `0` bytes | `0` bytes | PASS |
| `genson-core/Cargo.toml` defaults | `default = []` | `default = []` | PASS |
| `FROZEN-GATES.json` SHA-256 | `cb2d85c7...d455aaa7` | Exact match | PASS |
| `unsafe` in candidate code | `0` | `0` | PASS |
| Gate 0 Exactness | 100% byte/IPC/pruning + `>=1000×2` fuzz | `264/264` + `2000/2000` + audit regression tests | PASS |
| Gate 1 Stage Budget | `>=65% Ir`, `>=75%` allocs, `>=35%` vs `c1`, F1 guards `<=0%` | `5/5` claims (`-83.95%..-87.93%` / `-86.46%` post-audit), `-99.57%..-99.81%` allocs, `5/5` vs `c1` | PASS |
| Gate 2 Full-Lifetime Claims | Avro `>=3/5` (`>=20%`), Pipe `>=2/5` (`>=15%`), vs `c1` `>=2/5` (`>=10%`, `>=12/16` wins), RSS caps | `4/5` Avro, `3/5` Pipe, `2/5` Avro & `3/5` Pipe vs `c1`, RSS `<=+1.91%` / `<=+1.09%` vs `c1` | PASS |
| Gate 3 Guards & Fallback | Sensors `Ir<=0%`/`bytes<=+0.5%`/wall `<=+5%`; 11 guards; 4 fallbacks | All deterministic & wall checks pass (incl. archived 4T sensors `+1.80% / -8.35%`) | PASS |
| Gate 4 Independent Audit | Fresh read-only soundness & contract review | **PASS** after resolving both blocking findings | PASS |
