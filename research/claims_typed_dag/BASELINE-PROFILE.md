# Baseline Profile (`base` vs Recovered `C1` on `master@ae35c7a`)

Measured on this 4-CPU Linux x86_64 cloud VM (`Intel(R) Xeon(R) CPU @ 2.00GHz`, 4 cores, 15 GiB RAM, `rustc 1.100.0`, `valgrind-3.22.0`).

## 1. Isolated Stage Ladder (`F1 + F2b + drop_dag`, 1T Callgrind `Ir` & `alloc-stats`)

| Corpus | Base `F1` | C1 `F1` | Base `F2b` | C1 `F2b` | Base `dd` | C1 `dd` | Base Total | C1 Total (`Δ%`) | Base `F1+F2b` Allocs / MB | C1 `F1+F2b` Allocs / MB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `real_pp_claims_30` | 402.30M | 330.88M | 1,116.25M | 559.87M | 5.67M | 0.01M | 1,524.21M | **890.76M (-41.56%)** | 925.0k / 153.3 MB | 420.4k / 134.8 MB |
| `syn_sc_claims` | 184.80M | **195.91M (+6.0%)** | 682.38M | 224.78M | 5.97M | 0.01M | 873.15M | **420.70M (-51.82%)** | 815.0k / 85.8 MB | 182.6k / 41.0 MB |
| `real_x1818_l26_wiki` | 88.94M | 76.16M | 298.64M | 152.01M | 1.71M | 0.01M | 389.29M | **228.18M (-41.39%)** | 251.3k / 41.6 MB | 118.4k / 35.4 MB |
| `real_x1818_l12_wiki` | 24.15M | 21.06M | 90.79M | 46.37M | 0.70M | 0.00M | 115.64M | **67.44M (-41.69%)** | 80.4k / 13.4 MB | 30.1k / 10.1 MB |
| `real_claims_pq` | 22.42M | 19.29M | 85.46M | 45.46M | 0.56M | 0.00M | 108.45M | **64.76M (-40.28%)** | 71.1k / 12.5 MB | 33.8k / 10.6 MB |
| `real_x1818_l26_def` | 88.97M | 76.17M | 6.51M | 5.98M | 0.55M | 0.00M | 96.03M | **82.15M (-14.45%)** | 18.3k / 3.3 MB | 5.0k / **5.3 MB (+61%)** |
| `real_prune_sensors` | 0.04M | 0.02M | 0.07M | 0.04M | 0.01M | 0.00M | 0.11M | **0.06M (-42.45%)** | 271 / 14.7 KB | 50 / 2.6 KB* |

\* Note: In `run_candidate_ladder_once`, `Dag::new()` executes before `stage_f1_to_dag`; C1's ~27 KB eager preallocation therefore shows up in full-lifetime measurements (`real_prune_sensors` Avro `+16.78%` bytes, Pipe `+5.08%` bytes, wall `+74.4% / +76.0%`), not inside `stage_f1_to_dag`.

## 2. C1 Exclusive Callgrind Hotspots (`callgrind_annotate --inclusive=no`)

### `real_pp_claims_30`
- **`F1` (`330.88M Ir`):** `__memcmp_avx2_movbe` **20.57%** (`68.1M`), `Dag::sym` **11.67%** (`38.6M`), `small_sort_general::<(&str, u32)>` **9.98%** (`33.0M`), `Dag::intern_scratch` **9.54%** (`31.6M`), `HashMap::contains_key::<str>` (`req.contains`) **9.07%** (`30.0M`), `ObjectStrategy::required_to_dag_fast` **6.49%** (`21.5M`), `quicksort::<(&str, u32)>` **8.52%** (`28.2M`), `SchemaNode::to_dag` **3.80%** (`12.6M`), `BasicSchemaStrategy::to_dag` **3.19%** (`10.6M`), `properties_to_dag` **3.09%** (`10.2M`).
- **`F2b` (`559.87M Ir`):** `Dag::intern_scratch` **18.79%** (`105.2M`), `unify_record_schemas_general` **16.43%** (`92.0M`), `unify_record_schemas_general::{closure#0}` **7.35%** (`41.1M`), `RawTable<(u32, usize)>::reserve_rehash` **7.21%** (`40.4M`), `Dag::canonical` **6.30%** (`35.3M`), `check_unifiable_schemas` (inlined `unify_two_records`) **4.90%** (`27.4M`), `quicksort::<(u32, u32)>` (canonical) **6.70%** (`37.5M`), `partition` (`in_all`/`in_some`) **2.80%** (`15.7M`), `unify_two_records::{closure#4}` (`req_count_in`) **2.71%** (`15.2M`), `RawVec` grow + `mi_free` + `mi_heap_malloc` **6.85%** (`38.4M`).

### `syn_sc_claims`
- **`F1` (`195.91M Ir`, `+6.01%` vs base):** `Dag::intern_scratch` **21.18%** (`41.5M`), `__memcmp_avx2_movbe` **9.49%** (`18.6M`), `Dag::sym` **9.19%** (`18.0M`), `required_to_dag_fast` **7.82%** (`15.3M`), `req.contains` **6.52%** (`12.8M`), `BasicSchemaStrategy::to_dag` **5.71%** (`11.2M`), `keywords` ObjBuf + `SpecFromIterNested` + `intern_value` + `object` **~11.3%** (`22.2M`, `94k` allocs from placeholder `extra_keywords`!).
- **`F2b` (`224.78M Ir`):** `Dag::intern_scratch` **23.24%** (`52.2M`), `check_unifiable_schemas` (inlined `unify_two_records`) **16.36%** (`36.8M`), `Dag::canonical` **8.22%** (`18.5M`), `unify_record_schemas_general` + closure + `reserve_rehash` + `partition` **16.5%** (`37.2M`), `unify_two_records::{closure#4}` **4.68%** (`10.5M`), `quicksort` (canonical) **3.30%** (`7.4M`), `RandomState::hash_one::<&str>` **1.21%** (`2.7M`).

### `real_claims_pq`
- **`F1` (`19.29M Ir`):** `__memcmp_avx2_movbe` **18.40%**, `Dag::intern_scratch` **14.00%**, `Dag::sym` **10.23%**, `small_sort` + `quicksort` **17.08%**, `req.contains` **7.98%**, `required_to_dag_fast` **5.74%**.
- **`F2b` (`45.46M Ir`):** `unify_record_schemas_general` **18.54%**, `Dag::intern_scratch` **16.72%**, `unify_record_schemas_general::{closure#0}` **7.88%**, `reserve_rehash` **7.87%**, `Dag::canonical` **6.40%**, `quicksort` (canonical) **7.27%**, `partition` **3.03%**.

## 3. Full-Lifetime `base` vs `C1` Baseline (`master@ae35c7a`, this VM)

Full lifetime includes rows, merge, `F1`, `F2`, materialisation/conversion, decode (where applicable), and full destruction through the last deferred `SchemaBuilder` drop (1T Callgrind `Ir`, 1T `alloc-stats`, and 8-run interleaved 1T/4T wall/RSS medians in `data/cp1_*.json`):

| Consumer | Corpus | Base `Ir` | C1 `Ir` (`Δ%`) | Base / C1 Bytes (`Δ%`) | 1T Wall `Δ%` (wins) | 4T Wall `Δ%` (wins) | 1T / 4T RSS `Δ%` |
|---|---|---:|---:|---:|---:|---:|---:|
| `avro` | `real_pp_claims_30` | 4,453.56M | 3,771.80M (-15.31%) | 532.2 / 513.8 MB (-3.46%) | -29.52% (7/8) | -16.55% (8/8) | -0.90% / +0.25% |
| `avro` | `syn_sc_claims` | 2,217.24M | 1,761.44M (-20.56%) | 319.3 / 274.5 MB (-14.01%) | -8.92% (5/8) | -20.03% (7/8) | -0.02% / -0.06% |
| `avro` | `real_x1818_l26_wiki` | 1,359.72M | 1,197.61M (-11.92%) | 256.8 / 250.6 MB (-2.40%) | — | — | — |
| `avro` | `real_x1818_l12_wiki` | 214.32M | 166.44M (-22.34%) | 40.0 / 36.7 MB (-8.22%) | -13.64% (7/8) | -9.86% (6/8) | -6.06% / -0.16% |
| `avro` | `real_claims_pq` | 217.07M | 174.18M (-19.76%) | 44.7 / 42.9 MB (-4.18%) | -18.13% (6/8) | -17.78% (6/8) | -10.14% / -3.93% |
| `pipe` | `real_claims_pq` | 269.24M | 226.37M (-15.92%) | 50.1 / 48.3 MB (-3.74%) | -21.22% (8/8) | -12.78% (8/8) | -4.95% / -3.31% |
| `pipe` | `real_x1818_l12_wiki` | 273.05M | 225.20M (-17.52%) | 44.9 / 41.6 MB (-7.33%) | — | — | — |
| `pipe` | `syn_sc_claims` | 3,018.78M | 2,564.62M (-15.04%) | 361.1 / 316.4 MB (-12.39%) | -16.24% (6/8) | -25.61% (8/8) | -0.12% / +0.28% |
| `avro` | `real_x1818_l26_def` | 1,232.50M | 1,216.56M (-1.29%) | 230.8 / 232.9 MB (+0.88%) | +64.78% (3/8) | +0.21% (4/8) | +0.04% / -1.57% |
| `avro` | `real_prune_sensors` | 0.46M | 0.41M (-11.42%) | 80 / 93 KB (**+16.78%**) | — | — | — |
| `pipe` | `real_prune_sensors` | 0.64M | 0.59M (-7.46%) | 253 / 266 KB (**+5.08%**) | **+74.37% (1/8)** | **+75.99% (0/8)** | +0.00% / +0.00% |
| `pipe` | `syn_sc_narrow` | 1,116.25M | 1,117.58M (+0.12%) | 23.17 / 23.19 MB (+0.08%) | -2.19% (4/8) | +1.07% (3/8) | -0.87% / +3.74% |
