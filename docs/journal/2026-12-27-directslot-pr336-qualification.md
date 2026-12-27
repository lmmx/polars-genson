# DirectSlot L1-only qualification against PR #336 on a common head

27 December 2026. Follow-up qualification of `DirectSlot_L1_only` (strictly Layer-1; Layer-2 quotient `L2Q` kept separate) continuing from `research/exact-ir-discovery@fe3ce19c3dd9e4a632abd5a89cbc91e3604f94bf` ([`2026-12-27-exact-ir-discovery.md`](2026-12-27-exact-ir-discovery.md)) against verbatim PR #336 (`lmmx/polars-genson` PR #336 @ `9a0a8cbad05e988830b93863c5721ac46cc26af3`) on their shared base `43621a2fa0c7e0b51bb7ded814b5a585ff2416c5`.

No shipped crate (`genson-core/`, `genson-cli/`, `polars-genson-py/`, `polars-jsonschema-bridge/`), root `Cargo.toml`, root `Cargo.lock`, CI workflow, or default runtime behavior is modified on `master`. All experimental code on `research/exact-ir-discovery` stays strictly behind `--features exact-ir` (`default = []`), with zero `unsafe` blocks and zero new Cargo dependencies.

## 1. Pins, checkpoints, and receipts

- **Shared base (`master` before exact-IR journal):** `43621a2fa0c7e0b51bb7ded814b5a585ff2416c5`
- **Exact PR #336 reference:** `9a0a8cbad05e988830b93863c5721ac46cc26af3` (verbatim `Summary` in `genson-core/src/exact_ir/pr336_summary.rs` under `--features exact-ir`)
- **Research branch checkpoints (`research/exact-ir-discovery`):**
  - Continuation point: `fe3ce19c3dd9e4a632abd5a89cbc91e3604f94bf`
  - Common-head phase diagnosis & frozen Layer-1 guard/fix forecast (prior to edits and prior to touching fresh blind slices): `dbcc0412c62b4af26974f7b3ea89c6bc79cc9247`
  - Qualified Layer-1 implementation, 2,600+ fuzz/contract parity tests, fresh blind & thread-count sweeps, and reviewed integration handoff (`research/exact_ir/INTEGRATION-HANDOFF.md`): `4b10c67f2cc163ac427b34798831bfe7e9d5c023`
- **Receipt SHA-256 digests (`2026-12-27-directslot-pr336-qualification/`):**
  - [`PR336-QUALIFICATION-FREEZE.md`](2026-12-27-directslot-pr336-qualification/PR336-QUALIFICATION-FREEZE.md): `76bfc1fa97473154ba23edffa30362f2b944aab82a3c3e4c4fcbfe57ff6bda09` (verbatim from `dbcc041`)
  - [`pr336_qualify.tsv`](2026-12-27-directslot-pr336-qualification/pr336_qualify.tsv): `6d8f4b41c72e6179443618eecf4b362156f15e50923df8fb660a64c6bad28dc1`
  - [`pr336_blind.tsv`](2026-12-27-directslot-pr336-qualification/pr336_blind.tsv): `89b0ccb7b3815381a848963d5a98bece5a194d4bc1a99afd5e5c779bc36fe564`
  - [`pr336_callgrind.tsv`](2026-12-27-directslot-pr336-qualification/pr336_callgrind.tsv): `ed34fa7bb6df6f62c57fd3039b4f94a5ce7df4ecd03c95e3f57c8bb0f72bdab3`
  - [`pr336_extra_cg.json`](2026-12-27-directslot-pr336-qualification/pr336_extra_cg.json): `f789cf99f3e706ecb98fc0bce1d3d1978c0ea5636a91e1789e76f3a9fed24c95`

## 2. Diagnosis of `fe3ce19` (`r90` 4T anomaly + four real Layer-1 bottlenecks)

1. **`wd_r90_claims` 4T (`16.5ms` vs `7.1ms` in `fe3ce19`):** Over 11 interleaved rounds on the common head with pre-built Rayon pools and per-phase timers, `fe3ce19 DirectSlot_L1_only` beat PR #336 at 1T (`8.86` vs `9.22ms`), 2T (`6.70` vs `6.71ms`), and 4T (`5.64` vs `6.16ms`, `-8.4%`), confirming the earlier `16.5ms` 3-run median was VM noise. However, phase timings exposed an **8T regression** (`7.18` vs `6.14ms`, `+16.9%`) and four concrete Layer-1 deficits:
2. **B1 — `write_schema` (`to_dag`) key re-interning:** `fe3ce19` ran `from_utf8` + `dag.sym` twice per required key and re-interned repeated slab bytes on every object (`+24%` to `+52%` slower `to_dag` on claims; `5.81M Ir` in `core::str::from_utf8` on `c0_claims_20`).
3. **B2 — Heap `Vec<C6cFrame>` + recursive `node_is_mixed`:** Cost `5.98M Ir` in `close_object` on 500-row `s30_claims` (making `s30` 1T `+12.1%` slower than PR #336) and caused false refusal on cross-row `php_empties`.
4. **B3 — `merge_from` static probe + synchronous block drop:** Static `src_idx` hint missed on shifted suffixes and dropped worker blocks synchronously inside `merge`.
5. **B4 — Missing copy-explosion guard:** Caused `3.5×–5.3×` slowdowns on wide unique-key churn (`churn_records` 4T `213.3` vs `40.3ms`; `churn_giant` 4T `221.8` vs `62.9ms`; `late_churn` 4T `85.2` vs `42.2ms`), while narrow unique-key churn (`churn_leaves`, `text_few`) already beat both PR #336 and `master` at 1T.

## 3. Frozen Layer-1 Fixes & Cheap Copy-Explosion Guard (`dbcc041` → `4b10c67`)

Frozen before implementation and before touching any fresh blind dataset:
1. **`to_dag` 2048-slot byte cache + `dag.entries` `Sym` reuse for `required`** (zero constructor overhead; 1 allocation per `to_dag`).
2. **Zero-heap stack `Sink` frames (`DirectOpenObj` / `DirectOpenList`) + O(1) `object_row`/`list_row` `LONG_LIST` stamps + shifted-key slot cursor advance** (`o.member_pos = (idx + 1) as u32` after `OF_IN_ORDER` clears).
3. **`merge_from` advancing cursor (`next = dst_idx + 1`), `clone_from` capacity reservation, and asynchronous `rayon::spawn(move || drop(blocks))`** on parallel runs.
4. **Cheap copy-explosion guard (`GUARD_SMALL_EQUIV = 4096`, `GUARD_COPIES = 8`):** Zero work on key hits (tracks `equiv_nodes` only on dynamic node/new-prop creation), hashes only newly allocated dynamic container nodes at doubling checkpoints in **both** `ingest_block` **and** the parallel `merge` loop (catching small per-thread blocks at 4T–32T that individually stay under 4096).

## 4. Aggregate Qualification Results (93 Wall Runs + 14 Callgrind Slices)

| Suite | `N` runs | Geomean wall vs PR #336 | Geomean speedup vs `master` | Geomean alloc MB vs PR #336 | Win / Tie / Slower vs PR #336 (`±2%`) | False bails | JSON / Avro / Arrow Parity |
|---|---:|---:|---:|---:|---|---:|---|
| Diagnostic recheck (all 18 workloads) | 46 | **`-12.5%`** | `1.56×` | **`-25.2%`** | **30 / 9 / 7** | 0 | **100% exact** |
| Diagnostic Wikidata (unforced) | 20 | **`-10.5%`** | **`2.46×`** | **`-34.4%`** | 15 / 2 / 3 | 0 | **100% exact** |
| Diagnostic churn / refusal suite | 18 | **`-18.8%`** | `0.86×` | **`-17.5%`** | 12 / 4 / 2 | 0 | **100% exact** |
| **Fresh untouched blind (all 19 corpora)** | **42** | **`-8.2%`** | **`1.93×`** | **`-19.0%`** | **30 / 3 / 9** | **0** | **100% exact** |
| **Fresh blind Wikidata (34 runs)** | **34** | **`-11.6%`** | **`1.96×`** | **`-27.9%`** | **27 / 2 / 5** | **0** | **100% exact** |
| Fresh blind PR #336 synthetics | 8 | `+7.9%` | `1.80×` | `+33.1%` | 3 / 1 / 4 | 0 | **100% exact** |
| **1T–32T small-block churn stress** | **5** | **`-22.5%`** | `0.91×` | **`-28.3%`** | **4 / 0 / 1** | 0 (`fb=Y` 4T–32T) | **100% exact** |
| **Deterministic 1T Callgrind (`Ir`)** | **14** | **13/14 lower `Ir`** | **`-10%` to `-66%`** | **13/14 lower `D1m`** | **13 / 0 / 1** | — | **100% exact** |

### Key Highlights
- **`wd_r90_claims`:** Fixed `DirectSlot_L1_only` beats PR #336 at **1T (`8.32` vs `9.75ms`, `-14.7%`)**, **4T (`5.57` vs `6.91ms`, `-19.4%`)**, and **8T (`6.29` vs `6.48ms`, `-2.9%`)** (`to_dag` cut from `1.11ms` to `0.74ms`, matching PR #336), and cuts 1T Callgrind `-6.5% Ir` / `-18.8% D1m` / `-30.8% DLm`.
- **`wd_c0_claims` / `wd_s30_claims` / `wd_pp_claims_30`:** `c0` beats PR #336 by `-18.9%` (1T), `-11.3%` (4T), `-5.8%` (8T) with `-48%` 1T alloc MB (`-11.1% Ir`); `s30` 1T flipped from `+12.1%` slower to `-3.3%` faster (`-2.7% Ir`, `-89.6% DLm`); `pp_claims_30` beats PR #336 at both 1T (`316.8` vs `321.3ms`) and 4T (`224.0` vs `231.6ms`; `-8.5% Ir` on `pp_claims_10`).
- **Fresh blind Wikidata (`r10`, `r30`, `r70`, `s10`, `s50`, `s70`, `s90`, `r90` non-claims):** Zero false bails, 100% exact JSON Schema / Avro / Arrow parity, `-11.6%` geomean wall time vs PR #336 (`1.96×` vs `master`), `-27.9%` alloc MB, and deterministic `Ir` wins on every tested blind Wikidata slice (`r70_full -4.8%`, `r10_100 -5.7%`, `s90_200 -3.5%`, `s50_500 -2.4%`).
- **Wide vs narrow churn + 32T small-block guard:** `churn_records` 4T dropped `213.3 → 39.17ms` (`-1.4%` vs PR #336); `late_churn` 4T dropped `85.2 → 43.98ms` (`-3.2%`); `churn_leaves` beats PR #336 by `-61.0%` 1T / `-32.9%` 4T (`-23.4% Ir`); `text_few` beats PR #336 by `-75.9%` 1T / `-22.5%` 4T. On `small_block_churn_500` at 4T/8T/16T/32T, PR #336 missed bailout (`fb=.`, `10.9–13.2ms`, `20.7 MB`) while `DirectSlot_L1_only` caught it in merge (`fb=Y`, `7.25–8.71ms`, `-20%` to `-37%` faster).
- **Contracts & fuzz parity:** `infer_json_schema_from_strings` keeps exact distinct-schema `processed_count`; `infer_exact_ir_only` delegates forced maps, `debug`, `< 10` rows, non-`\n` delimiters, `schema_uri = Some("NULL")` (omits `$schema`), and errors identically; 7/7 `exact_ir_parity` tests (including 2,000 PR #336-style fuzz cases across 1T/2T/4T/8T) and 99/99 default `genson-core` unit tests pass.

## 5. Honest Caveats & Integration Handoff

Full self-critical review and minimal ~520-LOC extraction plan live in `research/exact_ir/INTEGRATION-HANDOFF.md` at `4b10c67f2cc163ac427b34798831bfe7e9d5c023`:
1. `blind_pr336_mixed` (random optional subsets of 20+ keys) executes `-8.1%` fewer instructions than PR #336 yet trails in wall time (`3.99` vs `1.99ms` 4T, still `2.15×` faster than `master`) due to branch mispredictions on wide-object slot checks.
2. `blind_pr336_php_empties` executes `+9.1% Ir` (`6.28M` vs `5.75M`) because `DirectSlotSink::close_object` checks flags on every `{}` whereas PR #336's `close_object` is empty.
3. `churn_giant` 1T (16 × 1.05 MB rows) bails slower than PR #336 (`163.5` vs `102.3ms` 1T; `54.96` vs `48.71ms` 4T) despite allocating half the extra memory (`+6.8` vs `+14.3 MB`); an optional intra-row guard checkpoint would remove this.
4. `2T` wall time showed VM-scheduler sensitivity on `r90_claims` (`8.49` vs `7.09ms`) and `c0_claims` (`485` vs `406ms`) while 1T, 4T, and 8T all beat PR #336; bare-metal verification is recommended before any default flip.
5. Production integration into PR #336's `infer_json_schema_only` / `infer_in_place` must retain `panic::catch_unwind(AssertUnwindSafe(...))` and keep Layer-2 `L2Q` completely separate.
