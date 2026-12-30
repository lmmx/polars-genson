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
