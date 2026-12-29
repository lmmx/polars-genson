# CP4 follow-up

Keep [CP4](INDEPENDENT-AUDIT.md) and every receipt under `data/` at 7658539.
Their old `decode_hash` fields describe geometry only. Do not compare those numbers
to the new format or rerun the original writers over the archived evidence.

1. **Arrow errors.** Adjacent dedup cannot change the first non-null union member.
   Lower only that member. A selected error unwinds all the way out. On success,
   traverse unselected branches with the same name registration and duplicate
   skipping as a pruned field. A nested bytes failure before repeated records
   exercises the old cursor hazard. The unselected and pruned versions must report
   the later qualified reference error instead. Both map encodings are tested
   against materialized Avro. No recovery from a partially consumed cursor.
2. **Contracts.** Updated the proof notes on root anyOf (avrotize 0.2.0 returns
   an empty array for no type), depth (reject at 35) and the separate nullable
   correction. Only actual object records can reset non-record depth.
3. **Values.** The shared decoder retains ordered batches plus typed/fallback
   choice and ordered pruned values with absolute row indexes. The verification
   process frames Arrow IPC streams with the entire struct as one column, so the
   root null bitmap survives. It includes nested fields, list/map offsets, child
   values, nulls, plan availability and pruning. Each arm is compared byte for
   byte to the base files, independently of hashes. SHA-256s are saved for audit.
   Direct comparison of StructArrays, pruned values and errors against the Value
   path is also exercised in `decoded_direct_differential`. Same-size changes to
   data, order and nullity must change evidence. An error is never a decode win.
4. **Coverage.** The legacy summary contains only baseline fields on
   `syn_unify_hetero_200` and `syn_many_unions_100` in both E2E tables.
   `scripts/summarize_candidates.py` now writes a separate `matched_summary.json`
   with only the 15 Avro and 11 pipe rows containing all arms. All other contents
   match the old summary. `scripts/check_lifetime.py` checks the frozen git diff,
   five frozen hashes and these exclusions without writing files.
5. **Bounds.** Check span ends before extending symbol and term storage. Reject
   exhausted ID space before insertion, reserving UNSET. Rehash and existing
   element indexes are bounded by these insertion checks. A typed final-name key
   distinguishes extra names from base names without stealing an ID bit.
   The public inference panic boundary returns the existing error on exhaustion.
   Arithmetic limit tests require no giant allocations. This is not an OOM guard.

## Additional differential findings

- A field beginning with punctuation or Unicode was prefixed before replacing
  invalid characters. For example a record named `中` must become `_`, not `__`.
  Prefix only digits and the empty name. This also changes collision families.
- F4 sorts each scalar type array before anyOf supplies empty-array item types.
  Reuse the same stable order for both lowerings. For an empty array beside
  `["string","integer"]`, the reference gives `["int","string"]` as items.
- Non-object property schemas and non-object anyOf entries must decline. A
  misleading `properties` sibling on nested arrays cannot reset the depth guard.
- avrotize resolves definition pointers even in emitted field names. A property
  `#/$defs/x` can turn into `genson.x`. Conservatively decline the entire DAG on
  interning a symbol with either definition-pointer prefix, including a symbol
  later rewritten away. No late traversal or partial artifact is needed.
- The C3 probe uses the same builder, deferred destruction and inference panic
  boundary as counted inference. Debug uses the public path. Arrow conversion
  and decode remain outside the inference panic boundary in every arm.
- A generic Avro value and a union flattened to the same generic members must
  share an identity during record disambiguation. Intern that union as the
  generic node. The collision between `a-b` and `a_b` in `generic_alias` now
  produces the same qualified name reference and Arrow error as the converter.
- Pair Arrow field construction and normalisation with matching map encodings.
  The differential and corpus runners exercise both key/value entries and
  native mappings. Comparing mixed encodings would test a different decoder.

The independently reviewed integration diff has its own
[replay and scope](LIFETIME-REPLAY.md#independent-review-and-composition).
The [matched summary](../../docs/journal/2026-12-29-finalization-direct-compile/matched_summary.json)
retains the original stage and timing definitions, including geometry-only
receipts. The new campaign uses a separate output directory and checker.
