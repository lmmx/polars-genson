# Compositional Storage-Effects Account for Cross-Stage Genson Organisations

**Base commit:** `master@ae35c7a083bca502cd70203b94f80daa5fc5581a`
**Methodological lineage:** `lmmx/mibz2` storage-effects and Weft/Exo investigations through `37a2eab` (`2026-12-29-exo-and-weft`, `2026-12-29-storage-effects`, `2026-12-29-evacuation-contract`, `2026-12-29-tour-observations`) and `lmmx/polars-genson` CFAR v2.2/v2.3/v2.4 (`8c359c3`, `research/cfar-v2-3-merge@fa70da6`, `research/cfar-v2-4@08aa0f1`), `DirectSlot` (`58ba50b`, PR #336), `claims-typed-dag` (`research/claims-typed-dag@04b31e6`), `record-avro` (`#337`), and `StreamPlan` (`#335`).

> **Scope discipline.** No unmerged research candidate (`DirectSlot` / PR #336, `R2+U1` typed DAG, `C2`/`C3` direct compile) is assumed to be a production default. All baselines start from shipped `master@ae35c7a`, with opt-in merged features (`GENSON_STREAM_DECODE=1` from `#335`, `--features record-avro` from `#337`) and archived research measurements explicitly labeled as comparators.

---

## 1. The Actual Pipeline on `master@ae35c7a` and Its Intermediate Materialisations

When a caller executes Genson's end-to-end cold pipeline — inferring a schema from JSON rows and normalising those rows into typed Arrow arrays plus Avro metadata (`normalise_from_parquet(..., typed=True)` without `avro_schema`, `normalise_json_typed`, or the fallback after a strict `avro_schema` misfit) — `master@ae35c7a` executes six stages separated by eleven intermediate materialisations:

| Stage | Current Default (`master@ae35c7a`) | Materialised Intermediates | Full-Corpus Passes |
|---|---|---|---|
| **S0 (Input)** | `read_string_column_arrays` (+ optional `extract_invariants`) | `StringColumn` (`Vec<ArrayRef>`), `Vec<Option<&str>>` (+ optional `slim_rows: Vec<Option<String>>`) | 1 (or 2 with extract) |
| **S1 (Infer Front)** | `process_json_strings_interned` (`>= 10` rows) | **M1:** `blocks: Vec<(RowStates, Vec<RowState>)>` (all blocks live simultaneously); **M2:** `SchemaBuilder` tree (`SchemaNode`, `IndexMap`, `IndexSet`) | **Pass 1: full JSON lex** (`tape::read`) |
| **S2 (DAG Rewrite)** | `SchemaBuilder::to_dag` → `OnDag::rewrite_objects` | **M3:** generic `Dag` (`terms`, `ids`, `indexes`, `canonical`, `names`, `syms`) | Schema-sized |
| **S3 (Avro/Arrow Compile)** | `Dag::to_value` → `reorder_unions` → `to_avro_schema` → `clone` → `prune_schema` → `avro_record_fields` → `NormalisePlan::new` → `to_typed` | **M4:** JSON Schema `Value`; **M5:** cloned JSON Schema `Value`; **M6:** Avro `Value` (even with `#337` `record-avro`); **M7:** cloned pruned Avro `Value`; **M8:** `NormalisePlan` (`Plan<'s>`); **M9:** Arrow `Fields`; **M10:** `ArrowPlan` (+ `StreamPlan` when `#335` enabled) | Multiple schema walks |
| **S4 (Typed Decode)** | `ArrowPlan::normalise` (default) or `StreamPlan::normalise` (`#335` opt-in) | **M11:** per-row `Vec<Tok>` token tape (omitted under `#335`); **M12/M13:** on fallback, `serde_json::Value` input + normalised `Value` → `arrow::json::Decoder` | **Pass 2: full JSON lex** (`tape::lex` or stream lex) |
| **S5 (Output/Conform)** | `conform` (when `target` given) → `struct_batches` / Parquet | Rebuilt `StructArray` / widened 64-bit offsets (64-bit direct decode already tried & rejected in `2026-10-25-large-offsets.md` at +17% RSS) | Batch-level |

**Where prior work stops:**
- `DirectSlot` (PR #336) eliminates **M1/M2** during schema-only inference (`infer_json_schema_only`), leaving S2, S3, and **Pass 2 (S4)** untouched.
- `claims-typed-dag` (`R2+U1`) compresses **M3** and S2 (`F1+F2b`), leaving S1 (`rows + merge`), S3, and **Pass 2 (S4)** untouched.
- `record-avro` (`#337`) skips **M4/M5** on simple record trees, still materialises **M6–M10**, and leaves **Pass 1 + Pass 2** untouched.
- `StreamPlan` (`#335`) eliminates **M11** (`Vec<Tok>`) inside S4, leaving **Pass 1 (S1)** + **M1–M10** untouched.

On `Regime 3` cold pipelines (`flat_parquet`, `syn_sc_narrow`, `real_labels_pq_map`, `syn_sc_events`), **S1 + S4 account for 99.8%–99.98% of total instructions**, and every single byte of JSON text is lexed **twice**. On `Wall 1` cold pipelines (`syn_wide_norewrite_2000`, `syn_deep_12_norewrite`, `real_x1818_l12_def`, `real_prune_sensors`), **S1 + S3 + S4 account for 90%–98%** of total instructions.

---

## 2. Compositional Observation Account (Stage-by-Stage and Continuation-by-Continuation)

Following `mibz2/docs/journal/2026-12-29-storage-effects/` and `2026-12-29-tour-observations/`, we work **backwards from every reachable continuation (including fallbacks)** to determine the exact observations required at each boundary, when each observation is ready, and which intermediate storage can be reused or omitted.

### 2.1 Boundary Observation Table

| Boundary | Normal Consumer(s) | Fallback Continuation(s) | Minimal Required Observations | Ready Time | Omittable / Reusable Storage |
|---|---|---|---|---|---|
| **S0 → S1/S4** (`rows: &[Option<&str>]`) | Lexer (inference and/or decode) | Any row/block fallback (`Tape`, `Value`, full re-infer) | Immutable borrowed UTF-8 row slices `&[Option<&str>]` | Before S1; stays **immutable** ($I$) until final batch finishes | Never needs copying unless `extract_invariants` mutates a row |
| **S1 → S2** (Layer-1 summary) | `OnDag::rewrite_objects` (map inference, `unify_maps`, `force_*`, `wrap_scalars`) | `infer_json_schema_from_strings` needing `processed_count` (distinct-schema count); `debug=True` needing `Rewrite::Values`; invalid JSON error reporting | Exact Layer-1 tree: per-object `(key, child)` in first-seen order, `required` subset, strategy set in schema order, `int` vs `float` flag. **Does NOT need `processed_count`** in `normalise_from_parquet` / `normalise_json_typed` unless `debug=True`. | After all blocks scan rows (or after prefix + full-corpus absorption check) | `RowStates` per-row hash tables & `SchemaBuilder` heap tree can be **omitted** whenever `processed_count` is not observed |
| **S2 → S3/S4** (Rewritten schema) | (a) Parquet metadata / Python caller (`genson_avro_schema` JSON text); (b) Arrow `Fields`; (c) `TypedPlan` (`StreamPlan`/`ArrowPlan`); (d) `NormalisePlan` on `Value` fallback | (e) `avrotize` converter on exotic JSON Schema shapes (`depth >= 16`, multi-type unions, `anyOf`, empty root, `#/` keys, nullable empty array); (f) `Value` normaliser on unsupported batches | **(a)** Only the serialized Avro JSON **string bytes** (not an in-memory `serde_json::Value`!); **(b)** pruned Arrow `Fields`; **(c)** decode dispatch tree (`slots`, `pruning`, `promoted`, `nullable`, `has_int_field`, `has_union`). Only **(e)** or **(f)** demands a `serde_json::Value`! | Immediately after `OnDag::rewrite_objects` | **M4, M5, M6, M7, M8** (`JSON Value`, `clone`, `Avro Value`, `clone`, `NormalisePlan`) are **100% omittable** on the fast path; construct `Value` lazily **only** if exotic fallback **(e)** or batch `Value` fallback **(f)** fires! |
| **S1 ↔ S4** (Row values vs schema) | Arrow `StructArray` batches + ordered `Vec<PrunedValue>` | Row-level `Tape` fallback (duplicate keys, escapes/coercion, prune); block-level `StreamPlan`/`ArrowPlan`/`Value` fallback on non-monotonic schema rewrite (Struct→Map, multi-type union, `unify_maps` order change) | For each row: (1) its Arrow column values in the final schema's types & field order, (2) its `PrunedValue` records with exact `(row, path, input_value)`. **Per-row JSON key order** is observed ONLY by `Map` nodes, NEVER by `Record` nodes! | For stable/monotonically-evolving Record/Scalar/Array/known-Map nodes: **during Pass 1** (as each token is lexed!). Only structural kind changes wait for S2. | **Pass 2 (full second JSON lex)** and **M1/M2/M11** are **100% omittable** when Pass 1 builds evolving Arrow `DynColumn`s (or prefix-verified `Column`s) and S2 reconciles them zero-copy! |

---

## 3. Separating Examples (Establishing Necessary Invariants Without Ad Hoc Fields)

Every invariant kept in our storage organisations is justified by an explicit separating example where omitting it produces wrong output or unsound reuse (all 9 are executably verified in `check_effects.py` and in our Rust parity tests):

### SE-1: Per-Row Map Key Order Erased by Struct Columnar Storage (Why Struct→Map Requires Fallback)
- **Input:** Row 0: `{"b": 1, "a": 2}`, Row 1: `{"a": 3, "b": 4}` (with `map_threshold = 2`, `no_root_map = false`, `map_encoding = "kv"`).
- **Observation:** Under `Map` (`kv` encoding), Row 0 MUST decode to `[{"key":"b","value":1},{"key":"a","value":2}]` and Row 1 to `[{"key":"a","value":3},{"key":"b","value":4}]`.
- **Separation:** If Row 0 and Row 1 were ingested into a `DynColumn::Struct` (one child column per key `"b"`, `"a"`), the columnar layout stores `b = [1, 4]` and `a = [2, 3]`, erasing Row 1's `"a"`-before-`"b"` order.
- **Storage effect:** Writing a row into `DynColumn::Struct` has effect $K$ (**destroy**) on `per_row_key_order`. A `Record` final schema has effect $I$ (never reads per-row key order), so $K \triangleright I = D$ (safe). A `Map` final schema demands `per_row_key_order` ($R$), yielding $K \triangleright R = F$ (**fault**).
- **Consequence:** A `DynColumn::Struct` node that S2 rewrites into a `Map` MUST trigger block-level fallback from immutable `raw_json` (which still has effect $I$, intact). Conversely, a node **known** to be a `Map` before ingestion (`force_field_types == "map"`, or prefix-classified Map) streams into `DynColumn::Map` (`keys: StringBuilder`), preserving per-row key order ($I$) with zero fallback!

### SE-2: Avro `required` vs Arrow `nullable` Separation (Why `absent_mask` Must Survive Pass 1)
- **Input:** Row 0: `{"a": 1, "b": "x"}`, Row 1: `{"a": 2}` (with `avro = true`, `typed = true`).
- **Observation:**
  - In **Arrow** (`avro_record_fields`), every record field is `Field::new(name, dtype, /*nullable=*/true)`, so Arrow `StructArray` is **bit-identical** whether `"b"` is required or optional (`Column::pad` writes null for Row 1).
  - In **Avro metadata** (`genson_avro_schema`), `"b"` MUST be `["null", "string"]` (NOT `"string"`), because Row 1 omitted `"b"`.
- **Separation:** A prefix-seeded decoder that skips tracking field presence after checking Arrow compatibility emits the wrong `genson_avro_schema` (`"type": "string"` instead of `["null", "string"]`).
- **Consequence:** Recording a per-record `seen_mask` / `absent_mask` bitmask (1 bit per field) during Pass 1 is **necessary and sufficient** to emit exact Avro optionality without re-inferring or re-decoding.

### SE-3: Non-Nullable Record vs Nullable Record `null` Semantics (`null_is_null`)
- **Input:** Row 0: `{"r": {"x": 1}}`, Row 1: `{"r": null}` (or `{"r"` omitted`}`).
- **Observation:** In `normalise/typed.rs:108`, a non-nullable Record (`{"type":"record",...}`) turns `null` into a **valid struct of nulls** (`Struct{valid=true, x=null}`), whereas a nullable Record (`["null", {"type":"record",...}]`) turns `null` into a **null struct** (`Struct{valid=false}`).
- **Separation:** If Row 0 seeded `r` as non-nullable Record, and Row 1 sees `r: null`:
  - Rows `0..0` ALL had present, non-null `r` objects, so their Arrow struct validity bits are ALREADY `true` (valid)!
  - Row 1 changes `r` from non-nullable to nullable **before** appending Row 1, so Row 1 appends a null struct (`valid=false`)!
  - Thus `null` or omission of a previously-required Record field is **monotonically valid without re-lexing prior rows**, PROVIDED the nullability flip happens *before* appending the null/absent row!
  - **Converse failure:** Under a fixed `avro_schema` where `r` is non-nullable, `r: null` is NOT nullable; under cold inference, seeing `r: null` ALWAYS makes `r` nullable in the inferred schema! (Wait: check one edge case! What if Row 0 was `{}` and Row 1 was `{"r": {"x": 1}}`? Row 0 omitted `r`, so `r` was NOT yet created on Row 0; when Row 1 creates `r`, `r` is immediately created as **nullable/optional** (`row_idx > 0`) and padded with 1 **null struct** (`valid=false`) for Row 0 — exact!)

### SE-4: `map_max_required_keys` Threshold Crossing
- **Input:** `map_threshold = 2`, `map_max_required_keys = Some(1)`, `no_root_map = false`.
  - Row 0: `{"a": 1, "b": 2}` → 2 keys, 2 required (`2 > 1` → stays `Record`).
  - Row 1: `{"a": 1}` → `"b"` becomes optional → 1 required (`1 <= 1` → **flips to `Map<String, Int>`** during S2!).
- **Separation:** Losing a required key on a Record is NOT merely an Avro-metadata nullability change when `props.len() >= map_threshold` and `req_count` drops to `<= map_max_required_keys`: it triggers a **Struct→Map** rewrite (which by SE-1 demands `per_row_key_order`!).
- **Consequence:** In `SpecInferDecode`, a Record node with `props.len() >= map_threshold` and `map_max_required_keys.is_some()` MUST guard against `req_count` crossing `<= max`; in `DynColOnePass`, S2's final rewrite automatically discovers the Map and triggers block reconciliation fallback (SE-1)!

### SE-5: Duplicate Object Keys (Inference Sees Both; Normalisation Keeps Last)
- **Input:** Row 0: `{"a": 1, "a": "x"}`.
- **Observation:** Schema inference adds BOTH `1` (`integer`) and `"x"` (`string`), producing union `["integer", "string"]` (reordered by `type_rank`: integer before string). Normalisation (`serde_json::Map`) keeps ONLY the last value `"x"`, then normalises `"x"` against `"integer"` → `null`!
- **Separation:** Appending `1` into `Column::Int` immediately on the first `"a"` corrupts the column length and value when the second `"a"` arrives.
- **Consequence:** Duplicate keys within an object MUST abort direct streaming for that row (undoing partial appends via `Column::truncate` in `SpecInferDecode`, or marking the block for fallback in `DynColOnePass`).

### SE-6: Exact Numeric Widening (`Int64 → Float64`) and `i64::MAX + 1` Boundary
- **Input A:** Row 0: `{"v": 9007199254740993}` (`2^53 + 1`, fits in `i64`), Row 1: `{"v": 1.5}`.
  - `serde_json::from_str::<Number>("9007199254740993").as_f64()` returns `(9007199254740993_i64 as f64)` (`9007199254740992.0`).
  - Widening `Int64Builder` → `Float64Builder` via `v as f64` produces the **exact IEEE-754 bit pattern**!
- **Input B:** Row 0: `{"v": 9223372036854775808}` (`i64::MAX + 1`).
  - `tape::read` checks `short_integer` (`<= 18` digits) and `s.parse::<i64>()`, which fails for `i64::MAX + 1`, so Row 0 is ALREADY classified as `Float` (`number`) on arrival!
- **Separation:** `Int64 → Float64` is a **lossless column-level homomorphism** (zero JSON re-lexing!). In contrast, `Float64 → Int64` never occurs (schema widening is monotone: `int < float`). And `String → Int64` (multi-type union `["integer", "string"]`) requires either re-parsing strings (if `coerce_string=true`) or nulling non-nulls (if `coerce_string=false`); handling multi-type unions via block fallback keeps the core column state minimal and bug-free!

### SE-7: `DirectPipeIR` — Unneeded `serde_json::Value` Trees Between S2, S3, and S4
- **Input:** Any wide schema (e.g., `syn_wide_norewrite_2000`: 2,000 fields; or `real_prune_sensors` with `prune = {"err"}`).
- **Observation:** In `normalise_from_parquet(typed=True)`, downstream consumers read ONLY:
  1. `genson_avro_schema`: a `String` (JSON text of the pruned Avro schema),
  2. `fields: arrow::datatypes::Fields` (pruned),
  3. `TypedPlan` (compiled from unpruned schema + `prune` set + `NormaliseConfig` + `fields`).
- **Separation:** Unless the schema triggers exotic `avrotize` fallback (depth >= 16, multi-type union, `anyOf`, empty root, `#/` key, nullable empty array) or batch `Value` fallback, **NO consumer ever reads an in-memory JSON Schema `Value` (M4/M5) or Avro `Value` (M6/M7) or intermediate `NormalisePlan` (M8)!** Even `record-avro` (`#337`) still constructs **M6**, which the caller clones into **M7**, prunes, converts to **M9**, compiles to **M8**, and compiles to **M10**.
- **Consequence:** `DirectPipeIR` compiles directly from the rewritten `Dag` in a single pass into `(avro_json_string, pruned_arrow_fields, direct_typed_plan)` — zero `Value` allocations! Note one critical subtlety from `record_avro.rs` (lines 185–188): **record name disambiguation** (`disambiguate_named_types`) affects ONLY the Avro JSON string's `"name"` fields, NEVER Arrow `Fields` or `TypedPlan`! So if a collision is detected during emission, ONLY the Avro JSON string needs name disambiguation (or fallback to `record_avro` / `avrotize` for the metadata string), while Arrow `Fields` and `TypedPlan` remain exact!

### SE-8: Cross-Block Field Order Reconciliation (Parallel Blocks Without Global Barrier Before Decode)
- **Input:** 2 parallel blocks: Block 0 sees `[{"a": 1}]`; Block 1 sees `[{"b": 2, "a": 3}]`.
- **Observation:** Global merged schema field order MUST be `["a", "b"]` (Block 0's `"a"` first, then Block 1's `"b"`).
- **Separation:** Block 1 decoded its rows in ONE pass into local `DynColumn::Struct` with child order `[b_col, a_col]`.
- **Consequence:** Reconciling Block 1 against the merged schema `["a", "b"]` is a **zero-copy O(num_fields) child-pointer permutation** `[a_col, b_col]`! Reconciling Block 0 (`[a_col]`) against `["a", "b"]` inserts `new_null_array(Int64, block0_len)` for `"b"` — **zero-copy on `"a"`, O(1) null array on `"b"`, ZERO JSON re-lexing!**

### SE-9: Non-Associativity of `unify_record_schemas` Under `unify_maps = true` (`N >= 50`)
- **Input:** A Map node with `>= 50` keys whose values are heterogeneous records unified via `unify_maps = true` (`Layer2.lean:ce_unify_record_pair_not_assoc_order`).
- **Observation:** Standard `OnDag::unify_field_schemas` uses sequential fold for `< 50` schemas and recursive `split_at(len / 2)` (`unify_halves`) for `>= 50` schemas, which can change the field order of the unified Record schema compared to streaming left-fold!
- **Separation:** Online folding of heterogeneous map values into a single `DynColumn::Map` during Pass 1 would break exact schema field-order parity if `unify_maps = true` and `keys >= 50` have heterogeneous record values.
- **Consequence:** In `DynColOnePass`, direct `Map` ingestion during Pass 1 is **exact** whenever:
  1. The map's values are **homogeneous** (all scalar of one type, e.g. `labels`/`descriptions`, or all `List<string>`, e.g. `aliases`, or identical records — where `unify_record_schemas` is idempotent & order-independent!), OR
  2. Every key's value fits a **pre-unified** value schema (prefix-seeded!), OR
  3. On heterogeneous `unify_maps` (`claims`), the block tracks the exact per-key Layer-1 schema summary (or falls back to exact `OnDag` + `StreamPlan` if value heterogeneity breaks homogeneity)!

---

## 4. Formal Storage-Effect Quantale & Residual Analysis (Following `mibz2/effect-quantales.md`)

We instantiate Gordon's sequential effect quantale (TOPLAS 2021, Def. 3.1 & 3.8) over Genson's cross-stage storage resources.

### 4.1 Per-Resource Five-Element Effect Quantale $Q_5$

For any single versioned logical resource $v$ (such as `per_row_key_order` of an object node, `raw_json` input slice, `avro_value_tree`, or `col_buffers_prefix`), track the 3-state chain $L < D < X$:
- $L$: original version $v$ is **live** (intact / recoverable without error);
- $D$: $v$ has been **destroyed / omitted** (legal so long as no reachable continuation demands $v$);
- $X$: a reachable continuation has **demanded** a destroyed version (sticky fault).

The five monotone extensive maps $Q_5 = \{I, K, R, A, F\}$ with $(f \triangleright g)(s) = g(f(s))$ and $(f \sqcup g)(s) = \max(f(s), g(s))$ satisfy all effect-quantale laws (associativity, identity $I$, semilattice $\sqcup$, both distributive laws, and principal iteration $f^* = f^2$, with right residual $p \backslash t = \bigsqcup \{x \mid p \triangleright x \sqsubseteq t\}$).

### 4.2 Product Effect Over Genson's Four Cross-Stage Resources

Take the pointwise product $Q_{\text{Genson}} = Q_5^{\text{raw}} \times Q_5^{\text{key\_ord}} \times Q_5^{\text{req}} \times Q_5^{\text{jval}}$ tracking:
1. **`raw`**: Borrowed input JSON `&[Option<&str>]`
2. **`key_ord`**: Per-row JSON object key insertion order (at a given object path)
3. **`req`**: Exact per-field presence / `required` intersection across all rows
4. **`jval`**: Materialised JSON Schema / Avro `serde_json::Value` tree

Target safety contract from initial state $(L, L, L, L)$ is $A^4$ (no reachable continuation faults on any resource):

| Organisation / Fragment | `raw` | `key_ord` (Record vs Map) | `req` | `jval` | Safe Residual Suffixes ($p \backslash A^4$) |
|---|---|---|---|---|---|
| **Baseline S1 (`RowStates`) + S4 (`Tape`)** | $R$ | $I$ (re-reads `raw`) | $I$ | $I$ | All continuations legal, pays 2× lex + M1–M11 |
| **DirectPipeIR (S2→S3→S4)** | $I$ | $I$ | $R$ | $K$ (omits `Value`) | Safe iff continuation uses `(avro_str, Fields, TypedPlan)` ($I$). Exotic `avrotize` or `Value` fallback demands `jval` ($R$) → **illegal after $K$ unless reconstructed from `Dag` (`raw_dag`)**, which stays live ($L$) during S3! |
| **SpecInferDecode (without `absent_mask`)** | $R$ | $K$ (on Struct) | $K$ (erases `req`) | $K$ | **REJECTED by residual check!** Avro metadata continuation demands `req` ($R$) → $K \triangleright R = F$ (SE-2)! |
| **SpecInferDecode (with `absent_mask` + threshold guard)** | $R$ | $I$ on pre-known Map; $K$ on Struct | $I$ (tracked in bitmask) | $K$ (reconstructible on abort from `raw`) | Safe on absorbed rows ($I$); on unabsorbed row or Struct→Map flip, aborts and restarts from `raw` ($L$). |
| **DynColOnePass (`DynColumn::Struct`)** | $R$ | $K$ (columnar erases row key order) | $I$ (tracked per block) | $K$ (direct from merged schema) | `key_ord` residual is $K \backslash A = K = \{I, K\}$: **Record** continuation ($I$) is legal! **Map** continuation ($R$) is excluded → MUST trigger block fallback reading intact `raw` ($L$)! |
| **DynColOnePass (`DynColumn::Map`)** | $R$ | $I$ (`keys: StringBuilder` preserves row order) | $I$ | $K$ | Legal for **Map** continuation ($I$) **iff** either `forced == true` (subject to SE-9) OR (`forced == false` and every entry satisfies exact `OnDag::same` invariance — plain non-null scalar or fixed flat non-null scalar Record checked per entry and across blocks); any drift triggers `StreamBail` -> `DirectPipeIR` fallback from `raw` ($L$). |
| **SharedTape (`Vec<Tok>` retained across S1→S4)** | $R$ | $I$ (tape keeps token order) | $I$ | $I$ | Legally sound ($I^4$), **rejected by full-lifetime resource pricing** (Section 5: huge live memory + mimalloc purge cliff + still pays full S1 + S4 walk!). |

### 4.3 Coupling Exit Decisions with Work (Following `mibz2/tour-observations` §4–§5)

Just as `mibz2`'s `tour-observations` proved that a naive product of `(abort_exit, total_work)` fails right distributivity when an early abort skips the suffix (`(a ⊔ b) c != ac ⊔ bc`), pricing speculative / fallback organisations (`SpecInferDecode` and `DynColOnePass`) MUST attach **work-so-far to each exit point** rather than averaging unconditionally:

- For **SpecInferDecode** with prefix size $K$ rows and abort at row $r^* \in [K, N)$ (fraction $f_{\text{scan}} = (r^* - K) / N$):
  - **Hit exit** ($r^* = \infty$):
    $$W_{\text{spec,hit}} = W_{\text{infer}}(K) + W_{\text{compile}}(\text{direct}) + W_{\text{stream\_verify}}(N - K) + W_{\text{avro\_patch}}$$
  - **Abort exit at $r^*$**:
    $$W_{\text{spec,abort}}(r^*) = W_{\text{infer}}(K) + W_{\text{compile}}(\text{direct}) + W_{\text{stream\_verify}}(r^* - K) + W_{\text{drop\_partial}}(r^*) + W_{\text{fallback\_full}}(N)$$
  - Notice: if $r^* = N - 1$ (`adv_late_drift`, SE-2/SE-3/SE-6!), $W_{\text{spec,abort}}(N-1) \approx W_{\text{stream}}(N) + W_{\text{fallback\_full}}(N) \approx 1.5\text{--}1.8\times$ baseline!
- For **DynColOnePass** across $B$ parallel blocks (`b = 0..B-1`):
  - On **monotonic evolution** (new optional field on row $N-1$, `Null -> T`, `Int64 -> Float64`, `EmptyList -> List<T>`, cross-block field order drift — SE-2, SE-3, SE-6, SE-8):
    - **NO ABORT!** Every block keeps its decoded `DynColumn`s!
    $$W_{\text{dyn,evolve}} = \sum_{b=0}^{B-1} W_{\text{dyn\_ingest}}(b) + W_{\text{merge\_block\_schemas}}(B) + W_{\text{rewrite\_compile}} + \sum_{b=0}^{B-1} W_{\text{reconcile}}(b)$$
    where $W_{\text{reconcile}}(b)$ is $O(\text{num\_fields})$ zero-copy for field additions/reordering, or $O(\text{rows}_b)$ for a single widened `Int64 -> Float64` column!
  - On **structural block fallback** (e.g., Struct→Map rewrite on block $b$ where `key_ord` was destroyed, SE-1, or duplicate key / multi-type union / prune in block $b$):
    - ONLY the affected subset of blocks $B_{\text{fb}} \subseteq \{0..B-1\}$ re-decodes against the already-computed final schema (using `StreamPlan` / `ArrowPlan`), while `B \ B_fb` keeps its zero-copy `DynColumn`s!
    - **Crucially:** Even if ALL blocks fall back (`B_fb = B`), the merged Layer-1 schema was ALREADY computed during Pass 1! We NEVER re-run Stage 1 inference! So worst-case work is strictly bounded by $W_{\text{dyn\_ingest}} + W_{\text{decode}}$, **strictly lower than `SpecInferDecode`'s worst case** ($W_{\text{stream}} + W_{\text{infer}} + W_{\text{decode}}$)!

---

## 5. Five Competing Cross-Stage Storage Organisations

This gives five genuinely distinct architectural organisations to price and screen (none is a local tweak to `dag.rs` or `unification.rs`):

1. **Org 0 (`Baseline` + Merged Opt-In Comparators):**
   - `Org 0a`: Shipped `master@ae35c7a` (`RowStates -> SchemaBuilder -> Dag -> Value -> Avro Value -> Clone -> NormalisePlan -> ArrowPlan(Tape)`).
   - `Org 0b`: Shipped `master@ae35c7a` + `#335` (`StreamPlan`) + `#337` (`record-avro`). This is the **strongest shipped opt-in comparator** on `master`.
2. **Org 1 (`DirectPipeIR` — Stage 2→3→4 Zero-`Value` Bridge):**
   - Eliminates **M4, M5, M6, M7, M8** on cold pipelines by compiling directly from post-rewrite `Dag` → `(avro_json_bytes, pruned_arrow_fields, direct_stream_or_arrow_plan)` in a single traversal, with exact O(1) admission and lazy `Value` fallback for exotic shapes.
   - Keeps Stage 1 and Stage 4 as two passes, isolating the exact gain of eliminating schema-stage materialisations.
3. **Org 2 (`SpecInferDecode` — Prefix-Seeded Speculative One-Pass + `DirectPipeIR`):**
   - Infers schema on a small prefix ($K$ rows, e.g. $K = \min(N, 16)$), compiles via `DirectPipeIR` into a schema-absorption-verifying `StreamPlan` with `absent_mask` `required` tracking and `map_max_required_keys` threshold guard.
   - Decodes remaining $N - K$ rows in **ONE single parallel pass** with shared `AtomicBool` early-abort.
   - **Strength:** Zero dynamic schema overhead in the hot inner loop (runs at near-`StreamPlan` speed!) when the prefix captures the schema.
   - **Weakness:** Aborts and wastes work on late-drifting schemas (`adv_late_drift`, `ho_late_int_to_float`, wide-key discovery across rows, `claims` with new fields).
4. **Org 3 (`DynColOnePass` — Single-Pass Schema-Evolving Columnar Builder + Late Reconciliation + `DirectPipeIR`):**
   - **Materially different storage organisation:** Fuses Stage 1 and Stage 4 into ONE single pass over each parallel block (`b = 0..B-1`) using a schema-carrying `DynColumn` arena (`Null | Bool | Int | Float | Utf8 | List | Map | Struct`) that simultaneously builds Arrow buffers AND tracks exact Layer-1 schema summaries (`key_order`, `required` bitmask, strategies).
   - Supports online monotonic evolution (`new optional field`, `required -> optional`, `Null -> T`, `Int64 -> Float64`, `EmptyList -> List<T>`, and pre-known `Map` streaming via `force_field_types` / `map_threshold == 0` / prefix map hints) with **zero re-lexing**.
   - Merges only the $B$ compact block schemas → runs S2 `OnDag` → `DirectPipeIR` → **zero-copy O(num_fields) reconciliation** of each block's Arrow arrays, with per-block fallback ONLY where S2 performs a non-monotonic structural rewrite (SE-1/SE-5/SE-9).
   - **Strength:** Eliminates Pass 2 **even under late field drift, late `Null -> T`, late `Int -> Float`, and cross-block field order changes**, AND never re-runs S1 inference even on worst-case structural fallback!
5. **Org 4 (`SharedTape` — Lex-Once Token Tape Retained Across S1→S4 — Priced & Tested as Rejected Control):**
   - Lexes every row once per block into a retained flat `Vec<Tok>` slab, runs Layer-1 schema inference over the tape, then runs `ArrowPlan` over the same tape without re-lexing.
   - Eliminates the second lex (~20% of decode), **but** keeps `O(total_tokens * 12 bytes)` live across the entire corpus simultaneously (up to ~200+ MB extra peak live heap on large corpora, triggering L3 eviction & CFAR v2.4 mimalloc purge cliffs) while STILL paying full S1 inference walk + full S4 tape walk! Included as a priced & benchmarked **rejected control** to verify our storage-effects & CFAR prediction empirically.

---

## 6. Separation of Deterministic Work, Calibrated Model Predictions, and Uncertain Host/Scheduling State

Following `mibz2/02-weft.md` (§2, §4) and Genson `CFAR v2.4` (`research/cfar-v2-4@08aa0f1`), every full-lifetime cost statement separates three epistemic tiers:

1. **Derived Deterministic Work (Exact / Structural):**
   - Number of full-corpus JSON lex passes ($2\times$ for Org 0/1; $1\times$ for Org 2 hit / Org 3 evolve / Org 4; $1 + f_{\text{scan}} + 1$ for Org 2 abort; $1 + f_{\text{fb\_blocks}}$ for Org 3 structural fallback).
   - Intermediate allocations & bytes strictly eliminated (`M1–M11`: `RowStates`, `SchemaBuilder`, `JSON Value`, `Avro Value`, `NormalisePlan`, `Vec<Tok>`).
   - Exact peak live heap delta (e.g., Org 4 adds $+12 \cdot T_{\text{toks}}$ bytes live simultaneously; Org 3 drops per-row `RowStates` & `SchemaBuilder` completely so only output Arrow builders + $B$ tiny block schemas are live!).
2. **Calibrated Model Predictions (Zero Wall-Time Refit, From `primitive_costs.json` & CFAR v2.2/v2.4):**
   - Finalization `Ir` reductions (`F3..F7b`) derived directly from `primitive_costs.json` medians (`526 + 89 + 546 + 276 + 4332 + 3535 + 2743 Ir/node`).
   - Decode `Ir` reductions derived from `#335` Callgrind receipts (`-46%` claims, `-18%` labels for `StreamPlan` vs `Tape`).
   - Inference-front `Ir` elimination derived from `primitive_costs.json` (`1 - cold_pipe_fin_share - cold_pipe_decode_share = 22%–47%` of `cold_pipe`).
3. **Uncertain Worker/Host & Scheduling Effects (Explicitly Uncalibrated / Regime-Dependent on 2-Core/4-vCPU KVM):**
   - Hyperthread sibling contention on this 2-physical-core / 4-vCPU Xeon KVM guest (`1.45–2.15×` host-rate shifts documented in `CFAR v2.4`).
   - `mimalloc` cross-thread heap purge cliffs above `335 KB` per-worker heap (`+22–36%` jumps in `CFAR v2.4` `F7b`) and Linux THP synchronous compaction spikes (`55–137 ms` sys spikes on `>200 MB` 4T runs in `CFAR v2.2`).
   - Rayon `4*P` chunk work-stealing tail skew when block sizes or per-block fallback rates are uneven, and async teardown (`rayon::spawn(drop)`) overlap vs full-lifetime drain.
   - Sub-10 ms 4T thread-pool wakeup/dispatch floor (`CFAR v2.2` / `v2.3`).

Therefore, **primary deterministic screening uses 1T Callgrind `Ir` and `alloc-stats` (`allocs`, `bytes`, `peak_live`)**, while **1T and 4T full-lifetime interleaved wall times (measured through worker drain) and peak RSS** validate real-world end-to-end payoff with full variance disclosure and zero hidden regressions.
