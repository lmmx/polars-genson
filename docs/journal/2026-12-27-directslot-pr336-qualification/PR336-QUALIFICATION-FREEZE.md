# DirectSlot L1-Only Qualification Against Exact PR #336: Diagnosis & Frozen Guard Forecast

> **Status:** FROZEN before implementing Layer-1 fixes/guard and before touching any fresh blind dataset (`r10`, `r30`, `r70`, `s10`, `s50`, `s70`, `s90`).
> **Common head:** `research/exact-ir-discovery` continuing from `fe3ce19c3dd9e4a632abd5a89cbc91e3604f94bf` (base `43621a2fa0c7e0b51bb7ded814b5a585ff2416c5`).
> **Exact PR #336 reference:** `lmmx/polars-genson` PR #336 @ `9a0a8cbad05e988830b93863c5721ac46cc26af3` (verbatim `Summary` imported into `genson-core/src/exact_ir/pr336_summary.rs` under `--features exact-ir`, zero default changes).
> **Scope discipline:** Layer-1 `DirectSlot_L1_only` ONLY — Layer-2 `L2Q` (`DirectSlot_L1_L2Q`) is kept strictly separate and excluded from this qualification.
> **Raw diagnostic evidence:** [`data/pr336_diag.json`](data/pr336_diag.json).

---

## 1. Common-Head Diagnosis of `fe3ce19 DirectSlot_L1_only` vs Exact PR #336 (`9a0a8cb`)

### 1.1 Resolution of the `wd_r90_claims` 4T Anomaly (`16.5ms` vs `7.1ms`)

In the 3-run `fe3ce19` benchmark, `blind_wd_r90_claims` 4T printed `16.5ms` vs `7.1ms` (`S1`). Multi-round (11 rounds per arm, interleaved, pre-built Rayon pool, full phase breakdown) common-head measurement against verbatim PR #336 (`9a0a8cb`) on this 4-core VM proves:

| `wd_r90_claims` (1,081 rows) | `baseline_master` med (IQR) | `pr336_summary` med (IQR) | `DirectSlot_L1_only` (`fe3ce19`) med (IQR) | `DirectSlot` vs PR #336 phases (`rows` / `merge` / `toDag` / `rewr`) |
|---|---:|---:|---:|---|
| **1T** | `45.61ms` (`44.6..46.0`) | `9.22ms` (`9.1..9.4`) | **`8.86ms`** (`8.7..9.0`, **`-3.9%`**) | `4.93 vs 5.26` / `0.00 vs 0.36` / **`1.11 vs 0.73`** / `2.48 vs 2.60` |
| **2T** | `11.00ms` (`10.8..11.7`) | `6.71ms` (`6.7..7.0`) | **`6.70ms`** (`6.5..6.9`, `-0.1%`) | `2.52 vs 2.78` / `0.44 vs 0.45` / **`1.02 vs 0.69`** / `2.48 vs 2.54` |
| **4T** | `9.41ms` (`9.2..9.8`) | `6.16ms` (`6.0..6.6`) | **`5.64ms`** (`5.6..5.8`, **`-8.4%`**) | `1.88 vs 1.98` / `0.50 vs 0.61` / **`0.91 vs 0.73`** / `2.15 vs 2.59` |
| **8T** (2× oversubscribed) | `10.06ms` (`9.7..10.6`) | **`6.14ms`** (`6.0..6.5`) | `7.18ms` (`7.1..7.5`, **`+16.9%`**) | **`2.30 vs 1.91`** / `0.69 vs 0.67` / **`1.10 vs 0.69`** / `2.68 vs 2.58` |

- **Finding 1 (4T `16.5ms`):** The earlier `16.5ms` 3-run median on `r90` 4T was transient OS/VM jitter; across 11 rounds on the common head, `fe3ce19 DirectSlot_L1_only` beats PR #336 at **1T (`-3.9%`), 2T (`-0.1%`), and 4T (`-8.4%`)**, and beats PR #336 on full-corpus 1T Callgrind (`119.01M` vs `119.79M Ir`, `-0.7%`; `-23.5% D1m`; `-38.9% DLm`).
- **Finding 2 (Real `r90` 8T & cross-claims regressions exposed by phase timings):** The phase breakdown exposed **four real, deterministic deficits** in `fe3ce19 DirectSlot_L1_only` vs exact PR #336:

### 1.2 Four Diagnosed Layer-1 Bottlenecks

| # | Bottleneck | Concrete Phase / Callgrind Evidence (`fe3ce19` vs PR #336) | Root Cause |
|---|---|---|---|
| **B1** | **`write_schema` (`node_to_dag`) key re-interning** | `wd_r90_claims`: `1.11 vs 0.73ms` (`+52%`); `wd_r50_claims`: `2.95 vs 2.08ms` (`+42%`); `wd_c0_claims`: `21.55 vs 17.39ms` (`+24%`, 4T `+33%`); `wd_pp_claims_30`: **`41.85 vs 28.94ms` (`+45%`, `+13ms`)**; `churn_leaves`: `158.9 vs 111.3ms`; Callgrind `wd_c0_claims_20`: `5.81M Ir` in `core::str::from_utf8` alone! | `obj_to_dag` runs `from_utf8` + `dag.sym` **twice** per required property (`properties` + `required`) and re-hashes identical repeated slab key bytes across every object (`386,645` props vs `1,746` distinct keys on `pp_claims_30`). |
| **B2** | **Heap `Vec<C6cFrame>` push/pop + recursive `node_is_mixed` (`LONG_LIST`)** | `wd_s30_claims` 1T: `274.7 vs 245.1ms` (`+12.1%`); Callgrind `s30` 500-row: `281.1M` vs `278.4M Ir`, with **`5.98M Ir` in `DirectSlotSink::close_object`** (vs `0` in PR #336's `close_object`); `wd_r90_claims` 8T `rows`: `2.30 vs 1.91ms`; plus `node_is_mixed` falsely refuses cross-row `php_empties`. | `DirectSlotSink` pushed/popped a 104-byte `C6cFrame` onto a `Vec` on every `{`/`}` and walked the subtree recursively on `len >= 10` arrays, whereas PR #336 uses zero-heap stack `Sink::Object`/`Sink::List` frames + O(1) `object_row`/`list_row` stamps. |
| **B3** | **`merge_from` static `src_idx` probe & synchronous block drops** | `wd_c0_claims` 4T `merge`: `56.16 vs 54.91ms`; `wd_pp_claims_30` 4T `merge`: `29.06 vs 26.10ms`; `wd_r50_claims` 4T `merge`: `2.63ms`. | `merge_obj_into_node` probed static `src_idx` instead of advancing cursor `next = dst_idx + 1`, did not pre-reserve `clone_from` objects, and dropped all 15–31 worker `DirectSlotArena` blocks synchronously inside `merge`. |
| **B4** | **Missing copy-explosion guard on wide unique-key churn** | `churn_records` 4T: **`213.3 vs 40.3ms` (`5.3×` slower!)**; `churn_giant` 4T: **`221.8 vs 62.9ms` (`3.5×` slower!)**; `late_churn` 4T: **`85.2 vs 42.2ms` (`2.0×` slower!)**. Meanwhile on narrow unique-key churn (PR #336's `SLOWER` regimes), `DirectSlot` *beats* both PR #336 and `baseline`: `churn_leaves` 1T `275.9 vs 705.2ms` PR #336 / `526.8ms` base; `text_few` 1T `85.7 vs 358.3ms` PR #336 / `101.9ms` base. | `DirectSlotArena` had no copy-explosion bailout (`fb = .`), so 30-field unique-key records expanded `60k × 31 = 1.86M` props + `5.2 MB` slab instead of bailing to `RowStates`. |

---

## 2. Frozen Design: Layer-1 Fixes + Cheap Copy-Explosion Guard (Zero L2Q Mixing)

We freeze **four strictly Layer-1 mechanisms** (no changes to `OnDag`, no L2Q, no default build changes, exact preservation of `processed_count`, forced-map delegation, and JSON/Avro/Arrow output semantics):

### 2.1 Fix 1 — `to_dag` Key Re-Interning Cache (`consumer.rs`, zero constructor cost)
1. Reuse already-interned `Sym` values from `dag.entries[pstart + idx].0` when emitting `required` (eliminating the second `from_utf8` + `dag.sym` per required key).
2. Maintain a per-`to_dag` **2048-slot direct-mapped byte-slice cache** (`Vec<DagKeySlot>`, 24 KB, 1 allocation per `to_dag` call) keyed by fast byte hash `h & 2047`: on `(slot.len == len && slab.slice(slot.off, len) == kb)`, return `slot.sym` directly (**zero `from_utf8`, zero `Dag::sym` probe**); on miss, validate UTF-8 once, call `dag.sym`, and update the slot.

### 2.2 Fix 2 — Zero-Heap `Sink` Frames & O(1) `LONG_LIST` Row Stamps (`c6_ctor.rs`)
1. Replace `Vec<C6cFrame>` with `tape::Sink` associated types `type Object = DirectOpenObj` (compact stack frame) and `type List = DirectOpenList` (`8B`), plus direct register-resident target state (`target_child`, `target_kind`, `parent_id`, `prop_idx`) on `DirectSlotSink`. Keeps `DirectSlot`'s 4-instruction zero-dereference scalar leaf fast path (`target_child < 32`) and 12-byte `CompactProp` + `in_order` bitmask elision while deleting all `Vec::push`/`pop`/`last_mut` traffic.
2. Add `object_row: u32` and `list_row: u32` to dynamic `C6Node`s (zero bytes for all 32 canonical scalar singletons `0..32`) and `mixed: u32` to `DirectSlotSink`, replacing O(subtree) `node_is_mixed` with PR #336's exact O(1) `len >= LONG_LIST && self.mixed != list.mixed` check.

### 2.3 Fix 3 — `merge_from` Advancing Cursor & Background Drop (`consumer.rs`)
1. Track advancing cursor `next = dst_idx + 1` in `merge_obj_into_node` (matching PR #336's `absorb_object`).
2. Pre-reserve `props` capacity in `clone_from` and move consumed per-block arenas (`blocks`) into `rayon::spawn(move || drop((acc, blocks)))` on parallel runs instead of freeing them synchronously inside `merge`.

### 2.4 Fix 4 — Frozen Cheap Copy-Explosion Guard (`DirectSlotArena::has_copy_explosion`)
- **Trigger (zero cost on key hits):** Maintain `equiv_nodes: usize` (incremented only when allocating a dynamic container node or inserting a new property/scalar-array-item — **zero operations on key/scalar hits!**). Check ONLY at doubling checkpoints:
  - `GUARD_SMALL_EQUIV = 4096`
  - `GUARD_COPIES = 8`
  - Checked in `ingest_row_text` ONLY when `equiv_nodes >= GUARD_SMALL_EQUIV.max(looked_at_equiv * 2)`.
  - **Cross-block protection (fixes PR #336's 32-thread many-small-block gap):** Also checked in the parallel `merge` loop whenever `acc.equiv_nodes >= GUARD_SMALL_EQUIV.max(acc.looked_at_equiv * 2)` so small per-thread blocks that individually stay below `4096` are caught during merge before `to_dag`!
- **Algorithm (3×–29× fewer iterations than PR #336's `Summary::repeats()`):**
  - Scans ONLY dynamic container nodes `from..nodes.len()` in reverse order (children before parents; bounds-guarded for total safety).
  - For each dynamic node `nid`: hashes `(n.scalars, n.ord, arr_shape, props_key_bytes_and_child_shapes)`, counting virtual scalar leaf properties (`pr.child < 32`) as `1` equiv node each (`self_equiv = 1 + scalar_leaves`, `parts = props.len() + has_arr`).
  - Accumulates `added_equiv = sum(self_equiv)`, `distinct_size = sum_first_seen(1 + parts) + outside_roots`, where `outside_roots = (nodes.len() - from) - inside_dyn`.
  - Bails out (returns `None` → clean fallback to shipped `infer_json_schema_from_strings`) iff `added_equiv > distinct_size * GUARD_COPIES`.
- **Why it separates real Wikidata from churn cleanly:**
  - Real Wikidata claims reach ratio `<= 6.9` (strictly `< 8`), so `wd_c0_claims`, `wd_s30_claims`, `wd_pp_claims_30`, `wd_r50_claims`, `wd_r90_claims`, and all fresh blind Wikidata chunks (`r10`, `r30`, `r70`, `s10`, `s50`, `s70`, `s90`) NEVER falsely bail (`fb = .`).
  - Wide unique-key churn (`churn_records` ratio ≈ 30, `churn_giant` ≈ 30, `late_churn` ≈ 10.5) bails immediately on the first 4096-equiv checkpoint (`fb = Y`), collapsing `213ms → ~42ms`!
  - Narrow unique-key churn (`churn_leaves` ratio ≈ 2, `text_few` ratio ≈ 6, `adv_unique_keys` ≈ 3) stays in `DirectSlot` where canonical scalar singletons + Fix 1 (`to_dag` cache) beat BOTH PR #336 AND `baseline_master`!

---

## 3. Frozen Pre-Implementation Predictions (Before Editing Code or Running Fresh Blind Slices)

| Regime / Workload | Predicted vs Verbatim PR #336 (`9a0a8cb`) | Predicted vs `baseline_master` (`43621a2`) |
|---|---|---|
| `wd_c0_claims` (1T / 4T) | **Faster** (`-20% to -30%` 1T wall, `-10% to -18%` 4T wall; `toDag` `21.6 → ≤15.5ms`, beating PR #336 `17.4ms`; `-6% to -10%` `Ir`) | **`2.1×–2.5×` faster 1T**, **`1.5×–1.7×` faster 4T**, `-84%` allocs |
| `wd_s30_claims` (1T / 4T) | **Faster** (eliminates `+29.6ms` 1T gap: `275 → ≤235ms` beating PR #336 `246ms`; `-5% to -12%` `Ir`) | **`1.45×–1.65×` faster 1T & 4T**, `-96%` allocs |
| `wd_pp_claims_30` (1T / 4T) | **Faster or parity** (`toDag` `41.9 → ≤26ms` beating PR #336 `28.9ms`; total 1T `≤295ms` vs `303ms`, 4T `≤225ms` vs `224ms`) | **`4.5×–5.2×` faster 1T**, **`1.45×–1.55×` faster 4T** |
| `wd_r90_claims` (1T / 2T / 4T / 8T) | **Faster across ALL 1T/2T/4T/8T** (`toDag` `1.11 → ≤0.68ms`; 4T `≤5.4ms` vs `6.16ms`; 8T `≤6.1ms` closing the `+1.04ms` 8T gap) | **`1.6×–5.0×` faster** across 1T–8T |
| `wd_c0_{labels,descriptions,aliases,sitelinks_unforced}` | **Faster** (`-10% to -30%` 1T/4T wall, `-4% to -18%` `Ir`, `2×–5×` fewer allocs) | **`2.5×–8.5×` faster** |
| `churn_records`, `churn_giant`, `late_churn` | **Parity (`fb = Y`, within `±15%` of PR #336 & `baseline_master`)** — eliminating the `3.5×–5.3×` regression! | Within `1.0×–1.3×` of `baseline_master` |
| `churn_leaves`, `text_few` (PR #336's `SLOWER` shapes) | **`2.5×–4.5×` faster at 1T**, **`1.5×–2.2×` faster at 4T**, `2×–4×` less RSS | **Faster than `baseline_master` at 1T AND parity/faster at 4T** (`toDag` cache cuts `churn_leaves` 4T `284 → ≤190ms`!) |
| `php_empties` | **Exact non-refusal (`fb = .`)**, faster than PR #336 and `baseline_master` | Faster than `baseline_master` |
| **Fresh untouched blind Wikidata slices** (`r10`, `r30`, `r70`, `s10`, `s50`, `s70`, `s90` claims + `r50`/`r90` labels/desc/aliases/sitelinks) | **Zero false bails (`fb = .`), 100% exact JSON/Avro/Arrow parity, faster or tied on every chunk across 1T & 4T, lower `Ir`/`D1m`/`DLm` and lower allocation MB** | **`1.4×–6.0×` faster** across chunks |
| **Count, forced-map, debug, error, `< 10` rows contracts** | **100% identical to PR #336 & `baseline_master`**: `infer_json_schema_from_strings` keeps exact `processed_count` (never uses DirectSlot); `infer_exact_ir_only` delegates forced maps, `debug`, `< 10` rows, non-`\n` delimiters, and errors verbatim | 100% exact parity |

---

## 4. Untouched Fresh Blind Qualification Matrix (Locked Before Testing)

The following datasets on disk (`/tmp/perf-swarm-5-data/bench-data/`, SHA-256 verified against `lmmx/wikidata-pq@bench-data@e8c97e1d`) have **not been benchmarked or tuned against** and form our locked fresh blind test suite:
1. `r10.parquet` (`claims`, `labels`, `descriptions`, `aliases`, `sitelinks` unforced)
2. `r30.parquet` (`claims`)
3. `r70.parquet` (`claims`)
4. `s10.parquet` (`claims`)
5. `s50.parquet` (`claims`)
6. `s70.parquet` (`claims`)
7. `s90.parquet` (`claims`)
8. `r90.parquet` (`labels`, `descriptions`, `aliases`, `sitelinks` unforced)
9. Fresh PR #336 held-out synthetics (`nested`, `mixed`, `skew`, `php_empties`)
10. Thread-count sweep (`1T`, `2T`, `4T`, `8T`) on `r90_claims`, `r70_claims`, `s90_claims`, `c0_claims`, `churn_records`, `churn_leaves`, and `text_few` (plus a 16T/32T small-block churn stress test verifying the cross-block merge guard!).
