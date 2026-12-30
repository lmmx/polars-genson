# Object boundaries during schema inference

## Reproduction on py-1.7.0

Built at `a3787a4` with the locked dependencies. One row exercises sequential
inference. Twelve rows cross the default threshold for interned inference.

```python
import polars as pl
import polars_genson

for n in (1, 12):
    df = pl.DataFrame({"row": ['{"t":"}"}'] * n})
    for ndjson in (True, False):
        try:
            print(n, ndjson, df.genson.infer_json_schema("row", ndjson=ndjson))
        except Exception as exc:
            print(n, ndjson, exc)
```

With either row count, the core returns an object with a required string
property `t` for NDJSON. Ordinary inference reports
`JSON schema inference failed due to invalid JSON input`.

## Where the valid input breaks

- The Python expression sets the delimiter to a newline or `None` and calls
  `infer_json_schema_only`. In `genson-core/src/schema.rs`, the sequential
  reader's `prepare_json_bytes` validates the whole document successfully.
- In `genson-core/src/genson_rs/mod.rs`, `build_json_schema_into` calls
  `build_trimmed`, then `build_multi_json_objects_schema`. With no delimiter,
  `split_inclusive_mut` counts every brace. The first closing brace takes the
  depth back to zero and produces the incomplete fragment `{"t":"}`.
  The backtrace leads to `build_single_json_object_schema` at line 48, where
  `simd_json::to_tape` rejects it and `unwrap` panics. Inference catches the
  panic. The newline splitter passes the entire object to the same decoder.
  Outer arrays of objects always use the brace splitter, even with a delimiter.
- At twelve rows, profiling shows the ordinary input falls back to parallel
  builders while NDJSON uses interned states. The splitter dates to `299a853`.
  In `fa19090`, `interned::read_whole` reproduced its boundary rule to keep
  the readers in agreement. A single early close makes `row_text` decline
  the optimized route. The same guard also affects opt-in in-place inference.

The splitter must distinguish structural braces from string contents while
preserving boundaries between adjacent objects. The optimized readers already
call `tape::read`, which consumes one complete value and rejects trailing text.
Once boundaries are correct, the extra brace scan and wrapper-key veto have
no purpose.

## Verification

Rechecked the fix against the whole-object decoder separately from the
regression tests. For 2,000 generated objects with escapes, Unicode, quoted
braces in keys and values, and nested arrays, compared each object and its
single-element array with `build_single_json_object_schema`. For each pair
of objects, also compared concatenation, array and CRLF inputs. All 7,000
comparisons matched. Adding multiple objects to one builder can put `type`
before `properties` where merging their builders puts it last. With the
same per-document merge, the serialized schemas matched byte for byte.

The Python comparison used the NDJSON path from `py-1.7.0` as the reference.
It covered 1,450 strings including every sequence of up to five braces,
quotes and backslashes, plus longer runs of backslashes. The ordinary reader
still rejected trailing documents and malformed strings. A separate batch
of 501 varying-size objects matched for arrays and CRLF at one and four
Rayon threads.

For real claims, used the four rows of `bench/data/claims.parquet`, then
the seven `genson-cli/tests/data/claims/x1818_L*.jsonl` records followed
by those four rows (31,359,978 bytes). Repeated with a literal `}` appended
to the first normal rank in each record. With `bench/workloads.py`'s
`CLAIMS_OPTIONS` and `wrap_root="claims"`, both modes produced identical
JSON Schema and Avro bytes to the reference, including key order.

## Inference time

The first quote-aware scan cost time on large objects. Decoding validated
objects whole removed that scan. A 1,000-object array still took 7% longer,
so each Rayon fold now reuses the same simd-json buffers and tape across
objects. The decoder clears the tape before each fill. Only the builder
goes into the reduction.

Median CPU milliseconds per call to `infer_json_schema_from_strings`, one
pinned Rayon thread, optimized builds with the default DAG and `record-avro`.
Ten rounds in release, fix, fix, release order gave 20 samples per build.
Each sample warmed up once, then timed repeated calls without input loading
or output serialization. All processed counts and serialized schemas matched.

| Input | Calls per sample | py-1.7.0 | Fixed |
| --- | ---: | ---: | ---: |
| One flat object | 12,000 | 0.00725 | 0.00716 |
| 20,000 flat objects | 20 | 4.666 | 4.071 |
| 10,000 nested objects | 25 | 3.669 | 3.160 |
| Array of 1,000 nested objects | 60 | 1.398 | 1.264 |
| Object with a 512 KiB string | 120 | 0.920 | 0.381 |
| Four claims, Avro | 4 | 21.706 | 20.798 |
| Those claims repeated four times, Avro | 3 | 34.849 | 32.929 |
| 20,000 flat objects with NDJSON enabled | 20 | 4.443 | 4.347 |

The timed claims used `map_threshold=0`, `unify_maps=true` and
`wrap_root="claims"`. Small differences are within run-to-run variation.
