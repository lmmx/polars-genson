//! Deterministic operation counters for cost modeling (`--features cost-counters`).
//!
//! Zero-cost when the feature is disabled. When enabled, counters use thread-local storage
//! flushed into global atomics or single-threaded `reset()`/`snapshot()`, so counts are 100%
//! deterministic and independent of scheduling on `RAYON_NUM_THREADS=1`.
//! NEVER enable this feature on binaries used for wall/CPU timing!

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

macro_rules! define_counters {
    ($($name:ident),* $(,)?) => {
        #[allow(non_upper_case_globals)]
        pub mod ids {
            $(
                pub static $name: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            )*
        }

        pub const COUNTER_NAMES: &[&str] = &[$(stringify!($name)),*];

        /// Reset all operation counters to zero.
        pub fn reset() {
            $(
                ids::$name.store(0, Relaxed);
            )*
        }

        /// Snapshot all operation counters as `(name, value)` pairs.
        pub fn snapshot() -> Vec<(&'static str, u64)> {
            vec![
                $((stringify!($name), ids::$name.load(Relaxed))),*
            ]
        }

        /// Snapshot all operation counters as a JSON object string.
        pub fn snapshot_json() -> String {
            let mut out = String::from("{");
            let items = snapshot();
            for (i, (k, v)) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push('"');
                out.push_str(k);
                out.push_str("\":");
                out.push_str(&v.to_string());
            }
            out.push('}');
            out
        }
    };
}

define_counters! {
    // streaming_validation
    utf8_check_byte,
    serde_ignored_byte,
    serde_ignored_token,
    ndjson_line_split_byte,
    brace_split_byte,
    read_whole_byte,

    // simd_parsing
    simd_to_tape_byte,
    simd_to_tape_node,
    wrap_doc_copy_byte,
    tape_lex_byte,
    tape_lex_token,
    tape_lex_plain_str_byte,
    tape_lex_escaped_str_byte,
    tape_lex_short_int,
    tape_lex_long_num,
    tape_write_tok,

    // key_interning_lookup
    row_key_pos_hit,
    row_key_hash_hit,
    row_key_insert_new,
    key_unescape_byte,
    decode_slot_next_hit,
    decode_slot_hash_hit,
    decode_slot_miss,
    dag_sym_lookup,
    dag_sym_insert,

    // field_order_maintenance
    prop_linear_probe,
    prop_wide_map_activate,
    prop_wide_map_insert,
    ordermap_lookup,
    ordermap_insert,
    extra_keywords_record,
    required_intersect_key,
    required_sort_key,

    // nested_summary_construction
    row_obj_pos_hit,
    row_obj_hash_hit,
    row_obj_new,
    list_join_eq,
    list_join_memo_hit,
    list_join_compute,
    state_hash_node,
    state_hash_obj_req_rehash,
    builder_add_object_node,
    builder_schema_hash_leaf,
    builder_schema_hash_obj,

    // merge
    row_hash_dedup,
    absorb_interned_skip,
    absorb_interned_visit,
    same_states_dedup_prop,
    absorb_builder_node,
    forced_row_unintern_rewrite,
    rayon_block_dispatch,

    // classification
    map_homog_check_prop,
    identical_record_check,
    unify_pair_memo_hit,
    unify_pair_compute,
    promote_scalar_node,
    force_map_values_node,
    rewrite_memo_hit,
    rewrite_visit_node,

    // final_schema_emission
    to_dag_node,
    to_schema_value_node,
    dag_intern_lookup,
    dag_intern_insert,
    dag_materialise_node,
    reorder_unions_node,
    avrotize_node,

    // normalization
    extract_keyed_memmem_byte,
    extract_scan_byte,
    extract_known_skip_byte,
    extract_value_fallback_row,
    extract_row_copy_byte,
    strict_fits_node,
    strict_num_reparse,
    typed_put_scalar,
    typed_put_string_byte,
    typed_put_record_field,
    typed_put_list_item,
    typed_put_map_entry,
    typed_lazy_pad_null,
    value_parse_byte,
    value_normalise_node,
    value_to_arrow_node,
    arrow_to_json_byte,

    // conversion
    conform_widen_offset_elem,
    conform_struct_field,
    parquet_read_byte,
    parquet_write_byte,
    arrow_ipc_batches,

    // m1_crossover
    m1_predicate_check,
    m1_admit_entry,
    m1_admit_obj,
    m1_reject_fallback,
    m1_fallback_replay_rows,
    m1_early_map_merge,
    m1_dag_forced_row_rewrite,
    m1_dag_forced_unique_states,
    m1_dag_forced_fallback_row,
}

#[inline(always)]
pub fn add(counter: &AtomicU64, n: u64) {
    counter.fetch_add(n, Relaxed);
}

#[inline(always)]
pub fn inc(counter: &AtomicU64) {
    counter.fetch_add(1, Relaxed);
}
