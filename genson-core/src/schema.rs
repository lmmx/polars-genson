use crate::genson_rs::{build_json_schema_into, get_builder, BuildConfig};
use crate::{debug, profile, profile_verbose};
use rayon::prelude::*;
use serde::de::Error as DeError;
use serde::Deserialize;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::HashSet;
use std::panic::{self, AssertUnwindSafe};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::genson_rs::{DataType, SchemaBuilder, SchemaNode};
use crate::value::object;

pub(crate) mod core;
pub use core::*;
mod map_inference;
use map_inference::*;

/// Maximum length of JSON string to include in error messages before truncating
const MAX_JSON_ERROR_LENGTH: usize = 100;
/// Threshold for switching to parallel processing. Below this, use sequential.
const PARALLEL_THRESHOLD: usize = 10;

/// Get current RSS memory usage in bytes
pub(crate) fn get_rss_bytes() -> Option<usize> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if line.starts_with("VmRSS:") {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 2 {
                let kb: usize = parts[1].parse().ok()?;
                return Some(kb * 1024); // Convert KB to bytes
            }
        }
    }
    None
}

/// Format bytes to human-readable string
pub(crate) fn format_bytes(bytes: usize) -> String {
    const MB: usize = 1024 * 1024;
    const GB: usize = 1024 * 1024 * 1024;

    if bytes >= GB {
        format!("{:.2} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.2} MB", bytes as f64 / MB as f64)
    } else {
        format!("{:.2} KB", bytes as f64 / 1024.0)
    }
}

fn current_time_hms() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();

    let total_seconds = now.as_secs() % 86_400; // seconds in a day
    let hours = total_seconds / 3600;
    let minutes = (total_seconds % 3600) / 60;
    let seconds = (total_seconds % 60) as f64 + now.subsec_millis() as f64 / 1000.0; // add fractional part

    format!("{:02}:{:02}:{:04.1}", hours, minutes, seconds)
}

fn validate_json(s: &str) -> Result<(), serde_json::Error> {
    #[cfg(feature = "cost-counters")]
    crate::cost_counters::add(&crate::cost_counters::ids::serde_ignored_byte, s.len() as u64);
    let mut de = serde_json::Deserializer::from_str(s);
    serde::de::IgnoredAny::deserialize(&mut de)?; // lightweight: ignores the parsed value
    de.end()
}

fn validate_ndjson(s: &str) -> Result<(), serde_json::Error> {
    #[cfg(feature = "cost-counters")]
    crate::cost_counters::add(&crate::cost_counters::ids::ndjson_line_split_byte, s.len() as u64);
    for line in s.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        validate_json(trimmed)?; // propagate serde_json::Error
    }
    Ok(())
}

/// Recursively reorder union type arrays in a JSON Schema by canonical precedence.
///
/// Special case: preserves the common `["null", T]` pattern without reordering.
pub fn reorder_unions(schema: &mut Value) {
    #[cfg(feature = "cost-counters")]
    crate::cost_counters::inc(&crate::cost_counters::ids::reorder_unions_node);
    match schema {
        Value::Object(obj) => {
            if let Some(Value::Array(types)) = obj.get_mut("type") {
                // sort by canonical precedence, but keep ["null", T] pattern intact
                if !(types.len() == 2 && types.iter().any(|t| t == "null")) {
                    types.sort_by_key(type_rank);
                }
            }
            // recurse into properties/items/etc.
            for v in obj.values_mut() {
                reorder_unions(v);
            }
        }
        Value::Array(arr) => {
            // Parallelize across array elements (if large enough)
            if arr.len() >= PARALLEL_THRESHOLD {
                arr.par_iter_mut().for_each(reorder_unions);
            } else {
                for v in arr {
                    reorder_unions(v);
                }
            }
        }
        _ => {}
    }
}

/// Assign a numeric precedence rank to a JSON Schema type.
///
/// Used by `reorder_unions` to sort union members deterministically.
/// - Null always first
/// - Containers before scalars (to enforce widening)
/// - Scalars ordered by narrowness
/// - Unknown types last
pub fn type_rank(val: &Value) -> usize {
    match val {
        Value::String(s) => type_string_rank(s),
        Value::Object(obj) => {
            if let Some(Value::String(t)) = obj.get("type") {
                type_string_rank(t)
            } else {
                100 // object with no "type" field
            }
        }
        _ => 100, // non-string/non-object
    }
}

/// Internal helper: rank by type string
pub(crate) fn type_string_rank(s: &str) -> usize {
    match s {
        // Null always first
        "null" => 0,

        // Containers before scalars: widening takes precedence
        "map" => 1,
        "array" => 2,
        "object" | "record" => 3,

        // Scalars (ordered by 'narrowness')
        "boolean" => 10,
        "integer" | "int" | "long" => 11,
        "number" | "float" | "double" => 12,
        "enum" => 13,
        "string" => 14,
        "fixed" => 15,
        "bytes" => 16,

        // Fallback
        _ => 99,
    }
}

/// Prepare JSON bytes for schema building (validation + wrap_root transformation)
fn prepare_json_bytes<'a>(
    json_bytes: &'a [u8],
    index: usize,
    config: &SchemaInferenceConfig,
) -> Result<Cow<'a, [u8]>, String> {
    #[cfg(feature = "cost-counters")]
    crate::cost_counters::add(&crate::cost_counters::ids::utf8_check_byte, json_bytes.len() as u64);
    // Early return for empty input
    let json_str = std::str::from_utf8(json_bytes)
        .map_err(|e| format!("Invalid UTF-8 at index {}: {}", index + 1, e))?;

    if json_str.trim().is_empty() {
        return Ok(Cow::Borrowed(&[]));
    }

    // Choose validation strategy based on delimiter
    let validation_result = if let Some(delim) = config.delimiter {
        if delim == b'\n' {
            validate_ndjson(json_str)
        } else {
            Err(serde_json::Error::custom(format!(
                "Unsupported delimiter: {:?}",
                delim
            )))
        }
    } else {
        validate_json(json_str)
    };

    if let Err(parse_error) = validation_result {
        let truncated_json = if json_str.len() > MAX_JSON_ERROR_LENGTH {
            format!(
                "{}... [truncated {} chars]",
                &json_str[..MAX_JSON_ERROR_LENGTH],
                json_str.len() - MAX_JSON_ERROR_LENGTH
            )
        } else {
            json_str.to_string()
        };

        return Err(format!(
            "Invalid JSON input at index {}: {} - JSON: {}",
            index + 1,
            parse_error,
            truncated_json
        ));
    }

    match &config.wrap_root {
        Some(field) => Ok(Cow::Owned(wrap_documents(
            json_str,
            field,
            config.delimiter.is_some(),
        ))),
        None => Ok(Cow::Borrowed(json_bytes)),
    }
}

/// `{"<field>": <document>}` for the input (each line of it, when `ndjson`), written around
/// the document's own bytes: the input has already been validated, so there is no need to
/// parse it into a value and serialise that again.
fn wrap_documents(json_str: &str, field: &str, ndjson: bool) -> Vec<u8> {
    #[cfg(feature = "cost-counters")]
    crate::cost_counters::add(&crate::cost_counters::ids::wrap_doc_copy_byte, json_str.len() as u64);
    let key = serde_json::to_string(field).expect("a string always serialises");
    let documents: Vec<&str> = if ndjson {
        json_str
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect()
    } else {
        vec![json_str]
    };
    let wrapping = key.len() + 3; // `{`, `:`, `}`
    let mut wrapped = Vec::with_capacity(json_str.len() + documents.len() * (wrapping + 1));
    for (i, document) in documents.into_iter().enumerate() {
        if i > 0 {
            wrapped.push(b'\n');
        }
        wrapped.push(b'{');
        wrapped.extend_from_slice(key.as_bytes());
        wrapped.push(b':');
        wrapped.extend_from_slice(document.as_bytes());
        wrapped.push(b'}');
    }
    wrapped
}

/// Process all JSON strings sequentially and build schemas
fn process_json_strings_sequential<S: AsRef<str>>(
    json_strings: &[S],
    config: &SchemaInferenceConfig,
    builder: &mut crate::genson_rs::SchemaBuilder,
) -> Result<usize, String> {
    let build_config = BuildConfig {
        delimiter: config.delimiter,
        ignore_outer_array: config.ignore_outer_array,
    };

    let mut processed_count = 0;

    // Process each JSON string
    for (i, json_str) in json_strings.iter().enumerate() {
        profile_verbose!(config, "PROCESSING JSON STRING {}", i);

        let prep_start = std::time::Instant::now();
        let prepared_json = prepare_json_bytes(json_str.as_ref().as_bytes(), i, config)?;
        let prep_elapsed = prep_start.elapsed();
        profile_verbose!(config, "  Preparation took: {:?}", prep_elapsed);

        if prepared_json.is_empty() {
            continue;
        }

        let mut bytes = prepared_json.into_owned(); // Only allocate if Cow::Owned

        // Build schema incrementally - this is where panics happen
        let build_start = std::time::Instant::now();
        build_json_schema_into(builder, &mut bytes, &build_config);
        let build_elapsed = build_start.elapsed();
        profile_verbose!(config, "  Schema building took: {:?}", build_elapsed);

        processed_count += 1;
    }

    Ok(processed_count)
}

/// Apply force_field_types to a schema before merging.
/// This ensures structural consistency across schemas that will be unified.
fn apply_force_field_types(schema: &mut Value, config: &SchemaInferenceConfig) {
    match schema {
        Value::Object(obj) => {
            // Check if this object has properties
            if let Some(props) = obj.get_mut("properties") {
                if let Some(props_obj) = props.as_object_mut() {
                    for (field_name, field_schema) in props_obj.iter_mut() {
                        // Apply force_field_types
                        if let Some(forced) = config.force_field_types.get(field_name) {
                            if forced == "map" {
                                if let Some(field_obj) = field_schema.as_object_mut() {
                                    // Convert to map schema, keeping its values' schema (as
                                    // the final rewrite does) so the merge unifies them
                                    // across strings. An object with no keys in this string
                                    // is left as it is: it has no values to type, and
                                    // merges with the other strings' maps as it stands.
                                    let has_keys = field_obj
                                        .get("properties")
                                        .and_then(|p| p.as_object())
                                        .is_some_and(|p| !p.is_empty());
                                    if has_keys {
                                        // The fields forced within its values first (its
                                        // keys are not fields), as `preprocess_map_values`
                                        if let Some(Value::Object(props)) =
                                            field_obj.get_mut("properties")
                                        {
                                            for value in props.values_mut() {
                                                apply_force_field_types(value, config);
                                            }
                                        }
                                        let values = forced_map_value_schema(
                                            field_obj,
                                            Some(field_name.as_str()),
                                            config,
                                        );
                                        field_obj.shift_remove("properties");
                                        field_obj.shift_remove("required");
                                        field_obj.insert("type".to_string(), json!("object"));
                                        field_obj
                                            .insert("additionalProperties".to_string(), values);
                                    }
                                }
                            }
                        }
                        // Recurse
                        apply_force_field_types(field_schema, config);
                    }
                }
            }
            // Also recurse into items, additionalProperties, anyOf, etc.
            if let Some(items) = obj.get_mut("items") {
                apply_force_field_types(items, config);
            }
            if let Some(additional) = obj.get_mut("additionalProperties") {
                apply_force_field_types(additional, config);
            }
            if let Some(Value::Array(any_of)) = obj.get_mut("anyOf") {
                for item in any_of {
                    apply_force_field_types(item, config);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                apply_force_field_types(item, config);
            }
        }
        _ => {}
    }
}

/// `apply_force_field_types` on schema nodes: each property forced to be a map is written
/// out as a schema, rewritten, and read back. The rest of the tree is left as it is.
fn apply_force_field_types_to_node(node: &mut SchemaNode, config: &SchemaInferenceConfig) {
    node.visit_properties_mut(&mut |name, property| {
        if config.force_field_types.get(name).map(String::as_str) != Some("map") {
            return true;
        }
        // Rewritten within an object holding just this property, so that it is
        // recognised by name; that also rewrites the forced fields within it
        let properties = [(name.to_string(), property.to_schema())]
            .into_iter()
            .collect();
        let mut holder = object([("properties", Value::Object(properties))]);
        apply_force_field_types(&mut holder, config);
        let mut forced = SchemaNode::new();
        forced.add_schema(DataType::Schema(&holder["properties"][name]));
        *property = forced;
        false
    });
}

/// Process all JSON strings in parallel while maintaining order
fn process_json_strings_parallel<S: AsRef<str> + Sync>(
    json_strings: &[S],
    config: &SchemaInferenceConfig,
    builder: &mut SchemaBuilder,
) -> Result<usize, String> {
    profile!(
        config,
        "Starting parallel preparation and building ({})",
        current_time_hms()
    );

    // Process in chunks to limit peak memory
    let chunk_size = config.max_builders.unwrap_or(json_strings.len());

    if config.profile {
        if let Some(rss) = get_rss_bytes() {
            anstream::eprintln!("📊 RSS before parallel processing: {}", format_bytes(rss));
        }
    }

    let mut processed_count = 0;
    let mut seen_hashes = HashSet::new();
    // A field forced to be a map is rewritten in each string's schema before the merge
    // (unless the segregated semantic-correction track defers it post-merge).
    #[cfg(not(feature = "m1-semantic-correction-postmerge"))]
    let forces_maps = config.force_field_types.values().any(|t| t == "map");
    #[cfg(feature = "m1-semantic-correction-postmerge")]
    let forces_maps = false;

    for (chunk_idx, chunk) in json_strings.chunks(chunk_size).enumerate() {
        profile!(
            config,
            "Processing chunk {} ({} strings)",
            chunk_idx,
            chunk.len()
        );

        if config.profile {
            if let Some(rss) = get_rss_bytes() {
                anstream::eprintln!("📊 RSS before chunk {}: {}", chunk_idx, format_bytes(rss));
            }
        }

        let t_par = std::time::Instant::now();
        let rows: Vec<Option<(SchemaBuilder, u64)>> = chunk
            .par_iter()
            .enumerate()
            .map(
                |(i, json_str)| -> Result<Option<(SchemaBuilder, u64)>, String> {
                    profile_verbose!(config, "Thread processing JSON STRING {}", i);

                    let prep_start = std::time::Instant::now();
                    let prepared = prepare_json_bytes(json_str.as_ref().as_bytes(), i, config)?;
                    let prep_elapsed = prep_start.elapsed();
                    profile_verbose!(
                        config,
                        "  String {} preparation took: {:?}",
                        i,
                        prep_elapsed
                    );

                    if prepared.is_empty() {
                        return Ok(None);
                    }

                    let mut chunk_builder = get_builder(config.schema_uri.as_deref());
                    let mut bytes = prepared.into_owned();
                    let chunk_build_config = BuildConfig {
                        delimiter: config.delimiter,
                        ignore_outer_array: config.ignore_outer_array,
                    };

                    let build_start = std::time::Instant::now();
                    build_json_schema_into(&mut chunk_builder, &mut bytes, &chunk_build_config);
                    let build_elapsed = build_start.elapsed();
                    profile_verbose!(
                        config,
                        "  String {} schema building took: {:?}",
                        i,
                        build_elapsed
                    );

                    if forces_maps {
                        apply_force_field_types_to_node(chunk_builder.root_node_mut(), config);
                    }
                    let hash = chunk_builder.schema_hash();
                    Ok(Some((chunk_builder, hash)))
                },
            )
            .collect::<Result<Vec<_>, String>>()?;

        if config.profile {
            if let Some(rss) = get_rss_bytes() {
                anstream::eprintln!("📊 RSS after collecting chunk: {}", format_bytes(rss));
            }
        }

        let par_el = t_par.elapsed();
        let t_mrg = std::time::Instant::now();
        // Merge each distinct schema of this chunk, in order
        let mut builders = Vec::with_capacity(rows.len());
        let mut duplicates = Vec::new();
        for (row_builder, hash) in rows.into_iter().flatten() {
            if seen_hashes.insert(hash) {
                processed_count += 1;
                builders.push(row_builder);
            } else {
                duplicates.push(row_builder);
            }
        }
        builder.add_builders(builders);
        // Freeing the duplicates is a large share of the serial merge, so spread it over
        // the rayon pool.
        duplicates.into_par_iter().for_each(drop);

        profile!(
            config,
            "chunk {} parallel {:?} serial-merge {:?}",
            chunk_idx,
            par_el,
            t_mrg.elapsed()
        );
        if config.profile {
            if let Some(rss) = get_rss_bytes() {
                anstream::eprintln!("📊 RSS after merging chunk: {}", format_bytes(rss));
            }
        }
    }

    profile!(config, "All chunks processed ({})", current_time_hms());

    Ok(processed_count)
}

/// `process_json_strings_parallel` by way of interned row states: each row's schema is
/// built from its token tape into states its block of rows shares, then the distinct rows
/// are merged in order, as there, a repeated subtree merged once. `None`, having changed
/// nothing, where a row or the options might be read differently: the rows then take the
/// usual path, which also raises their errors.
fn process_json_strings_interned<S: AsRef<str> + Sync>(
    json_strings: &[S],
    config: &SchemaInferenceConfig,
    builder: &mut SchemaBuilder,
) -> Option<usize> {
    use crate::genson_rs::interned::{RowState, RowStates};
    let ndjson = match config.delimiter {
        Some(b'\n') => true,
        None => false,
        Some(_) => return None,
    };
    #[allow(unused_variables)]
    let has_forced_map = config.force_field_types.values().any(|t| t == "map");

    #[cfg(feature = "m1-early-map")]
    if has_forced_map {
        if let Some(processed) = try_process_early_map(json_strings, config, builder, ndjson) {
            return Some(processed);
        }
    }

    let t_rows = std::time::Instant::now();
    let block_len = json_strings
        .len()
        .div_ceil(rayon::current_num_threads() * 4)
        .max(1);
    let blocks: Vec<(RowStates, Vec<RowState>)> = crate::phase::rows(|| {
        json_strings
            .par_chunks(block_len)
            .map(|rows| {
                #[cfg(feature = "cost-counters")]
                crate::cost_counters::inc(&crate::cost_counters::ids::rayon_block_dispatch);
                let mut states = RowStates::new();
                let rows = rows
                    .iter()
                    .map(|row| states.row(row.as_ref(), ndjson, config.wrap_root.as_deref()))
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?;
                Some((states, rows))
            })
            .collect::<Option<_>>()
    })?;
    profile!(config, "Interned row states took {:?}", t_rows.elapsed());

    // A field forced to be a map is rewritten in each row's schema before the merge
    // (unless the segregated semantic-correction track defers it post-merge).
    #[cfg(not(feature = "m1-semantic-correction-postmerge"))]
    if has_forced_map {
        let t_merge = std::time::Instant::now();
        let processed_count =
            crate::phase::merge(|| merge_forced_rows(&blocks, json_strings.len(), config, builder));
        profile!(config, "Forced rows' merge took {:?}", t_merge.elapsed());
        return Some(processed_count);
    }

    // The distinct rows of each chunk of `max_builders`, in order, as the usual path merges
    let t_merge = std::time::Instant::now();
    let chunk_size = config.max_builders.unwrap_or(json_strings.len()).max(1);
    let rows = blocks
        .iter()
        .flat_map(|(states, rows)| rows.iter().map(move |row| (states, *row)));
    let mut seen_hashes = HashSet::new();
    let mut processed_count = 0;
    let mut chunks = Vec::new();
    let mut rows = rows.peekable();
    while rows.peek().is_some() {
        let mut chunk = Vec::with_capacity(chunk_size);
        for (states, row) in rows.by_ref().take(chunk_size) {
            if let Some((state, hash)) = row {
                #[cfg(feature = "cost-counters")]
                crate::cost_counters::inc(&crate::cost_counters::ids::row_hash_dedup);
                if seen_hashes.insert(hash) {
                    processed_count += 1;
                    chunk.push((states, state));
                }
            }
        }
        chunks.push(chunk);
    }
    crate::phase::merge(|| builder.add_interned_row_chunks(chunks, config.schema_uri.as_deref()));
    profile!(config, "Interned merge took {:?}", t_merge.elapsed());
    Some(processed_count)
}

/// Opt-in `m1-early-map` fast path (proved-domain homogeneous non-null scalar forced maps).
/// Returns `None` on ANY precondition failure, non-admissible row, or cross-row mismatch,
/// causing `process_json_strings_interned` to replay unmodified baseline on original input.
#[cfg(feature = "m1-early-map")]
fn try_process_early_map<S: AsRef<str> + Sync>(
    json_strings: &[S],
    config: &SchemaInferenceConfig,
    builder: &mut SchemaBuilder,
    ndjson: bool,
) -> Option<usize> {
    use crate::genson_rs::interned::{
        make_wrapped_proxy_states, scan_early_map_wrapped_row, EarlyMapPolicy, EarlyMapVal,
        RowState, RowStates,
    };
    use rustc_hash::FxHashMap;

    #[cfg(feature = "cost-counters")]
    crate::cost_counters::inc(&crate::cost_counters::ids::m1_predicate_check);

    // Precondition guard: no forced-map field in force_scalar_promotion or force_parent_field_types
    let forced_maps: HashSet<&str> = config
        .force_field_types
        .iter()
        .filter(|(_, v)| v.as_str() == "map")
        .map(|(k, _)| k.as_str())
        .collect();
    if forced_maps.is_empty() {
        return None;
    }
    if forced_maps.iter().any(|&k| {
        config.force_scalar_promotion.contains(k) || config.force_parent_field_types.contains_key(k)
    }) {
        return None;
    }
    // Check no non-map entry conflicts with forced_maps (already guaranteed by map keys)
    let policy = EarlyMapPolicy::from_env();
    let block_len = json_strings
        .len()
        .div_ceil(rayon::current_num_threads() * 4)
        .max(1);

    // Case A: wrap_root is itself a forced-map field
    if let Some(wrap_root) = config.wrap_root.as_deref() {
        if forced_maps.contains(wrap_root) {
            let chunk_stats: Option<Vec<(EarlyMapVal, bool, bool, bool, usize)>> =
                crate::phase::rows(|| {
                    json_strings
                        .par_chunks(block_len)
                        .map(|rows| {
                            #[cfg(feature = "cost-counters")]
                            crate::cost_counters::inc(
                                &crate::cost_counters::ids::rayon_block_dispatch,
                            );
                            let mut acc = EarlyMapVal::Unseen;
                            let mut saw_empty = false;
                            let mut saw_nonempty = false;
                            let mut first_was_empty = false;
                            let mut non_ws = 0usize;
                            for row in rows {
                                match scan_early_map_wrapped_row(
                                    row.as_ref(),
                                    ndjson,
                                    wrap_root,
                                    policy,
                                ) {
                                    Ok(None) => {}
                                    Ok(Some(v)) => {
                                        let is_empty = v == EarlyMapVal::EmptyObj;
                                        if non_ws == 0 {
                                            first_was_empty = is_empty;
                                        }
                                        non_ws += 1;
                                        if is_empty {
                                            saw_empty = true;
                                        } else {
                                            saw_nonempty = true;
                                        }
                                        acc = acc.combine(v);
                                        if acc == EarlyMapVal::Rejected {
                                            return None;
                                        }
                                    }
                                    Err(_) => return None,
                                }
                            }
                            Some((acc, saw_empty, saw_nonempty, first_was_empty, non_ws))
                        })
                        .collect::<Option<_>>()
                });
            let Some(chunk_stats) = chunk_stats else {
                #[cfg(feature = "cost-counters")]
                {
                    crate::cost_counters::inc(&crate::cost_counters::ids::m1_reject_fallback);
                    crate::cost_counters::add(
                        &crate::cost_counters::ids::m1_fallback_replay_rows,
                        json_strings.len() as u64,
                    );
                }
                return None;
            };
            let mut global = EarlyMapVal::Unseen;
            let mut saw_empty = false;
            let mut saw_nonempty = false;
            let mut first_was_empty = false;
            let mut total_non_ws = 0usize;
            for (v, e, ne, fwe, nws) in chunk_stats {
                #[cfg(feature = "cost-counters")]
                crate::cost_counters::inc(&crate::cost_counters::ids::m1_early_map_merge);
                if nws == 0 {
                    continue;
                }
                if total_non_ws == 0 {
                    first_was_empty = fwe;
                }
                total_non_ws += nws;
                saw_empty |= e;
                saw_nonempty |= ne;
                global = global.combine(v);
                if global == EarlyMapVal::Rejected {
                    #[cfg(feature = "cost-counters")]
                    {
                        crate::cost_counters::inc(&crate::cost_counters::ids::m1_reject_fallback);
                        crate::cost_counters::add(
                            &crate::cost_counters::ids::m1_fallback_replay_rows,
                            json_strings.len() as u64,
                        );
                    }
                    return None;
                }
            }
            if total_non_ws == 0 {
                // All whitespace rows -> let baseline handle exact empty result
                return None;
            }
            let row_uri = config.schema_uri.as_deref();
            let make_forced_builder = |val: EarlyMapVal| {
                let (states, root) = make_wrapped_proxy_states(wrap_root, val);
                let mut row = SchemaBuilder::new(None);
                row.add_interned_row_chunks([vec![(&states, root)]], row_uri);
                row.root_node_mut().unintern();
                apply_force_field_types_to_node(row.root_node_mut(), config);
                row
            };
            let mut builders = Vec::with_capacity(2);
            if saw_empty && saw_nonempty {
                if first_was_empty {
                    builders.push(make_forced_builder(EarlyMapVal::EmptyObj));
                    builders.push(make_forced_builder(global));
                } else {
                    builders.push(make_forced_builder(global));
                    builders.push(make_forced_builder(EarlyMapVal::EmptyObj));
                }
            } else {
                builders.push(make_forced_builder(global));
            }
            let processed = builders.len();
            crate::phase::merge(|| builder.add_builders(builders));
            return Some(processed);
        }
        return None;
    }

    // Case B: wrap_root = None, outer record with depth-1 forced-map scalar fields
    if config.no_unify.contains("__m1_proxy__") {
        return None;
    }
    let blocks_opt: Option<Vec<(RowStates, Vec<RowState>, FxHashMap<String, EarlyMapVal>)>> =
        crate::phase::rows(|| {
            json_strings
                .par_chunks(block_len)
                .map(|rows| {
                    #[cfg(feature = "cost-counters")]
                    crate::cost_counters::inc(&crate::cost_counters::ids::rayon_block_dispatch);
                    let mut states = RowStates::new();
                    let mut field_stats = FxHashMap::default();
                    let out_rows = rows
                        .iter()
                        .map(|row| {
                            states.row_early_map_case_b(
                                row.as_ref(),
                                ndjson,
                                &forced_maps,
                                policy,
                                &mut field_stats,
                            )
                        })
                        .collect::<Result<Vec<_>, _>>()
                        .ok()?;
                    let named_stats: FxHashMap<String, EarlyMapVal> = field_stats
                        .into_iter()
                        .map(|(k, v)| (states.key(k).to_string(), v))
                        .collect();
                    Some((states, out_rows, named_stats))
                })
                .collect::<Option<_>>()
        });
    let Some(blocks_with_stats) = blocks_opt else {
        #[cfg(feature = "cost-counters")]
        {
            crate::cost_counters::inc(&crate::cost_counters::ids::m1_reject_fallback);
            crate::cost_counters::add(
                &crate::cost_counters::ids::m1_fallback_replay_rows,
                json_strings.len() as u64,
            );
        }
        return None;
    };
    let mut global_fields: FxHashMap<String, EarlyMapVal> = FxHashMap::default();
    let mut blocks: Vec<(RowStates, Vec<RowState>)> = Vec::with_capacity(blocks_with_stats.len());
    for (states, rows, stats) in blocks_with_stats {
        #[cfg(feature = "cost-counters")]
        crate::cost_counters::inc(&crate::cost_counters::ids::m1_early_map_merge);
        for (k, v) in stats {
            let entry = global_fields.entry(k).or_insert(EarlyMapVal::Unseen);
            *entry = entry.combine(v);
            if *entry == EarlyMapVal::Rejected {
                #[cfg(feature = "cost-counters")]
                {
                    crate::cost_counters::inc(&crate::cost_counters::ids::m1_reject_fallback);
                    crate::cost_counters::add(
                        &crate::cost_counters::ids::m1_fallback_replay_rows,
                        json_strings.len() as u64,
                    );
                }
                return None;
            }
        }
        blocks.push((states, rows));
    }
    let t_merge = std::time::Instant::now();
    #[cfg(not(feature = "m1-semantic-correction-postmerge"))]
    let processed_count =
        crate::phase::merge(|| merge_forced_rows(&blocks, json_strings.len(), config, builder));
    #[cfg(feature = "m1-semantic-correction-postmerge")]
    let processed_count = 0usize;
    profile!(config, "EarlyMap Case B forced merge took {:?}", t_merge.elapsed());
    Some(processed_count)
}

/// The interned rows of `process_json_strings_interned` merged as
/// `process_json_strings_parallel` merges its rows where a field is forced to be a map:
/// each row's schema forced before the merge. A row's schema is built from its states, and
/// forced, once for each distinct row rather than once for each row; the forced schemas
/// are merged in order by chunks of `max_builders` rows, each distinct one once, as there.
/// Each chunk's new distinct rows are forced in parallel and dropped once merged, so only
/// one chunk's are held. Returns the number merged.
fn merge_forced_rows(
    blocks: &[(
        crate::genson_rs::interned::RowStates,
        Vec<crate::genson_rs::interned::RowState>,
    )],
    rows_len: usize,
    config: &SchemaInferenceConfig,
    builder: &mut SchemaBuilder,
) -> usize {
    #[cfg(feature = "m1-forced-dag-bypass")]
    {
        return merge_forced_rows_dag_bypass(blocks, rows_len, config, builder);
    }
    #[cfg(not(feature = "m1-forced-dag-bypass"))]
    {
        merge_forced_rows_baseline(blocks, rows_len, config, builder)
    }
}

#[cfg(not(feature = "m1-forced-dag-bypass"))]
fn merge_forced_rows_baseline(
    blocks: &[(
        crate::genson_rs::interned::RowStates,
        Vec<crate::genson_rs::interned::RowState>,
    )],
    rows_len: usize,
    config: &SchemaInferenceConfig,
    builder: &mut SchemaBuilder,
) -> usize {
    // Each row's distinct row (by its identity), numbered in the order they first appear:
    // so those a chunk of rows is the first to hold are numbered in a run
    let mut first_of: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
    let mut distinct = Vec::new();
    let mut row_index: Vec<Option<usize>> = Vec::with_capacity(rows_len);
    for (states, rows) in blocks {
        for row in rows {
            row_index.push(row.map(|(state, hash)| {
                *first_of.entry(hash).or_insert_with(|| {
                    distinct.push((states, state));
                    distinct.len() - 1
                })
            }));
        }
    }
    let row_uri = config.schema_uri.as_deref();
    let force = |&(states, state): &(&_, _)| {
        #[cfg(feature = "cost-counters")]
        crate::cost_counters::inc(&crate::cost_counters::ids::forced_row_unintern_rewrite);
        let mut row = SchemaBuilder::new(None);
        row.add_interned_row_chunks([vec![(states, state)]], row_uri);
        // The tree the row's own builder gives, which the forcing reads and the merge
        // absorbs
        row.root_node_mut().unintern();
        apply_force_field_types_to_node(row.root_node_mut(), config);
        let hash = row.schema_hash();
        (Some(row), hash)
    };
    let chunk_size = config.max_builders.unwrap_or(rows_len).max(1);
    let (mut seen_hashes, mut processed_count, mut next) = (HashSet::new(), 0, 0);
    for chunk in row_index.chunks(chunk_size) {
        let end = chunk.iter().flatten().map(|&i| i + 1).max().unwrap_or(0);
        let new = next..end.max(next);
        let mut forced: Vec<(Option<SchemaBuilder>, u64)> =
            distinct[new.clone()].par_iter().map(force).collect();
        let mut builders = Vec::new();
        for &i in chunk.iter().flatten().filter(|i| new.contains(i)) {
            // A distinct row's forced schema is taken where its hash is first seen, once
            let (row, hash) = &mut forced[i - new.start];
            if seen_hashes.insert(*hash) {
                processed_count += 1;
                builders.extend(row.take());
            }
        }
        builder.add_builders(builders);
        next = new.end;
    }
    processed_count
}

/// `CE7`/`CE8`-safe direct `RowStates -> OnDag` forced-map bypass for `merge_forced_rows`.
/// Memoizes `StateId -> dag::Id` per block, preserves exact `Vec<dag::Id>` order and
/// multiplicity for `map_value_schema` (matching `CE6`/`CE7`/`CE8` identically), and
/// deduplicates by forced root `dag::Id` before materializing `SchemaBuilder` (preserving
/// exact `CE1` keyword order, `schema_uri`, and `processed_count`).
#[cfg(feature = "m1-forced-dag-bypass")]
fn merge_forced_rows_dag_bypass(
    blocks: &[(
        crate::genson_rs::interned::RowStates,
        Vec<crate::genson_rs::interned::RowState>,
    )],
    rows_len: usize,
    config: &SchemaInferenceConfig,
    builder: &mut SchemaBuilder,
) -> usize {
    use crate::dag::{kw, Dag, Id as DagId, Sym};
    use crate::genson_rs::interned::{RowStates, StateId, Strat};
    use crate::schema::map_inference::OnDag;
    use rustc_hash::FxHashMap;

    let mut first_of: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
    let mut distinct = Vec::new();
    let mut row_index: Vec<Option<usize>> = Vec::with_capacity(rows_len);
    for (states, rows) in blocks {
        for row in rows {
            row_index.push(row.map(|(state, hash)| {
                *first_of.entry(hash).or_insert_with(|| {
                    distinct.push((states, state));
                    distinct.len() - 1
                })
            }));
        }
    }

    let all_map = config.force_field_types.values().all(|v| v == "map");
    let forced_keys: HashSet<&str> = config
        .force_field_types
        .keys()
        .map(String::as_str)
        .collect();
    let row_uri = config.schema_uri.as_deref();

    let force_baseline = |&(states, state): &(&RowStates, StateId)| {
        #[cfg(feature = "cost-counters")]
        {
            crate::cost_counters::inc(&crate::cost_counters::ids::m1_dag_forced_fallback_row);
            crate::cost_counters::inc(&crate::cost_counters::ids::forced_row_unintern_rewrite);
        }
        let mut row = SchemaBuilder::new(None);
        row.add_interned_row_chunks([vec![(states, state)]], row_uri);
        row.root_node_mut().unintern();
        apply_force_field_types_to_node(row.root_node_mut(), config);
        let hash = row.schema_hash();
        (row, hash)
    };

    let chunk_size = config.max_builders.unwrap_or(rows_len).max(1);
    let (mut seen_hashes, mut processed_count, mut next) = (HashSet::new(), 0, 0);
    for chunk in row_index.chunks(chunk_size) {
        let end = chunk.iter().flatten().map(|&i| i + 1).max().unwrap_or(0);
        let new = next..end.max(next);
        if new.is_empty() {
            next = new.end;
            continue;
        }

        let mut on = OnDag::new(Dag::new(), config);
        let mut dag_memos: FxHashMap<*const RowStates, FxHashMap<StateId, DagId>> =
            FxHashMap::default();
        let mut fk_memos: FxHashMap<*const RowStates, FxHashMap<StateId, bool>> =
            FxHashMap::default();

        // For each distinct row index in `new`, store either:
        // - Ok((forced_root_dag_id, forced_fields)) for DAG-bypass eligible rows
        // - Err(()) to run baseline force()
        enum Slot {
            Bypass {
                root_dag_id: DagId,
                forced_fields: Vec<(String, DagId)>,
            },
            Fallback,
        }
        let mut slots: Vec<Slot> = Vec::with_capacity(new.len());
        let mut has_fallback = false;

        for &(states, state) in &distinct[new.clone()] {
            if !all_map {
                slots.push(Slot::Fallback);
                has_fallback = true;
                continue;
            }
            let [Strat::Object(root_obj_id)] = *states.strats(state) else {
                slots.push(Slot::Fallback);
                has_fallback = true;
                continue;
            };
            let root_obj = states.obj(root_obj_id);
            let ptr = states as *const RowStates;
            let fk_memo = fk_memos.entry(ptr).or_default();

            // Eligibility check: every forced-map field at depth 1 is a single Object strategy,
            // and no forced-map key appears at depth >= 2 anywhere in the row.
            let mut eligible = true;
            for &(k, v) in root_obj.props.iter() {
                let name = states.key(k);
                if forced_keys.contains(name) {
                    let [Strat::Object(inner_id)] = *states.strats(v) else {
                        eligible = false;
                        break;
                    };
                    let inner = states.obj(inner_id);
                    for &(_, child_state) in inner.props.iter() {
                        if states.has_forced_key(child_state, &forced_keys, fk_memo) {
                            eligible = false;
                            break;
                        }
                    }
                    if !eligible {
                        break;
                    }
                } else if states.has_forced_key(v, &forced_keys, fk_memo) {
                    eligible = false;
                    break;
                }
            }
            if !eligible {
                slots.push(Slot::Fallback);
                has_fallback = true;
                continue;
            }

            #[cfg(feature = "cost-counters")]
            crate::cost_counters::inc(&crate::cost_counters::ids::m1_dag_forced_row_rewrite);

            let memo = dag_memos.entry(ptr).or_default();
            let mut root_props: Vec<(Sym, DagId)> = Vec::with_capacity(root_obj.props.len());
            let mut forced_fields: Vec<(String, DagId)> = Vec::new();
            let mut req_names: Vec<&str> = Vec::with_capacity(root_obj.required.len());

            for &(k, v) in root_obj.props.iter() {
                let name = states.key(k);
                let field_sym = on.dag.sym(name);
                if forced_keys.contains(name) {
                    let [Strat::Object(inner_id)] = *states.strats(v) else {
                        unreachable!("checked eligible");
                    };
                    let inner = states.obj(inner_id);
                    if inner.props.is_empty() {
                        let empty_obj_id = on.dag.typed(kw::OBJECT);
                        root_props.push((field_sym, empty_obj_id));
                        // Round-trip empty forced object through add_schema so its
                        // `required_properties` becomes `None`, matching baseline
                        // `apply_force_field_types_to_node` identically.
                        forced_fields.push((name.to_string(), empty_obj_id));
                    } else {
                        let first_state = inner.props[0].1;
                        let all_same_state = inner.props.iter().all(|&(_, s)| s == first_state);
                        let values_id = if all_same_state {
                            if RowStates::is_null_state(first_state) {
                                on.typed_pub(kw::NULL)
                            } else {
                                let d = states.state_to_dag(first_state, &mut on.dag, memo);
                                on.non_null_pub(d)
                            }
                        } else {
                            let no_unify = !config.no_unify.is_empty()
                                && inner
                                    .props
                                    .iter()
                                    .any(|&(ek, _)| config.no_unify.contains(states.key(ek)));
                            // Preserve exact order and multiplicity for CE6/CE7/CE8/len>50
                            let values: Vec<DagId> = inner
                                .props
                                .iter()
                                .map(|&(_, s)| states.state_to_dag(s, &mut on.dag, memo))
                                .collect();
                            on.map_value_schema_pub(&values, no_unify, Some(field_sym))
                        };
                        let obj_sym = on.dag.string(kw::OBJECT);
                        let map_id = on
                            .dag
                            .object(&[(kw::TYPE, obj_sym), (kw::ADDITIONAL_PROPERTIES, values_id)]);
                        root_props.push((field_sym, map_id));
                        forced_fields.push((name.to_string(), map_id));
                    }
                } else {
                    let v_id = states.state_to_dag(v, &mut on.dag, memo);
                    root_props.push((field_sym, v_id));
                }
            }
            for &ri in root_obj.required.iter() {
                req_names.push(states.key(root_obj.props[ri as usize].0));
            }
            req_names.sort_unstable();
            let obj_sym = on.dag.string(kw::OBJECT);
            let props_id = on.dag.object(&root_props);
            let root_dag_id = if req_names.is_empty() {
                on.dag
                    .object(&[(kw::TYPE, obj_sym), (kw::PROPERTIES, props_id)])
            } else {
                let req_ids: Vec<DagId> = req_names.iter().map(|n| on.dag.str(n)).collect();
                let req_id = on.dag.array(&req_ids);
                on.dag.object(&[
                    (kw::TYPE, obj_sym),
                    (kw::PROPERTIES, props_id),
                    (kw::REQUIRED, req_id),
                ])
            };
            slots.push(Slot::Bypass {
                root_dag_id,
                forced_fields,
            });
        }

        // Compute baseline fallback builders in parallel only if any row was ineligible
        let mut fallback_results: Vec<Option<(SchemaBuilder, u64)>> = if has_fallback {
            distinct[new.clone()]
                .par_iter()
                .zip(slots.par_iter())
                .map(|(item, slot)| match slot {
                    Slot::Fallback => Some(force_baseline(item)),
                    Slot::Bypass { .. } => None,
                })
                .collect()
        } else {
            Vec::new()
        };

        let mut builders = Vec::new();
        let mut built_root_dags: FxHashMap<DagId, ()> = FxHashMap::default();
        for &i in chunk.iter().flatten().filter(|i| new.contains(i)) {
            let local = i - new.start;
            match &slots[local] {
                Slot::Fallback => {
                    if let Some((row, hash)) = fallback_results[local].take() {
                        if seen_hashes.insert(hash) {
                            processed_count += 1;
                            builders.push(row);
                        }
                    }
                }
                Slot::Bypass {
                    root_dag_id,
                    forced_fields,
                } => {
                    // Deduplicate identical forced root DAGs before materializing SchemaBuilder!
                    if built_root_dags.contains_key(root_dag_id) {
                        continue;
                    }
                    built_root_dags.insert(*root_dag_id, ());
                    let (states, state) = distinct[i];
                    let mut row = SchemaBuilder::new(None);
                    row.add_interned_row_chunks([vec![(states, state)]], row_uri);
                    row.root_node_mut().unintern();
                    // Replace only forced-map properties using the already-computed DAG value,
                    // preserving exact CE1 keyword order (`additionalProperties` before `type`).
                    let field_map: FxHashMap<&str, Value> = forced_fields
                        .iter()
                        .map(|(name, dag_id)| (name.as_str(), on.dag.to_value(*dag_id)))
                        .collect();
                    row.root_node_mut().visit_properties_mut(&mut |name, property| {
                        if let Some(val) = field_map.get(name) {
                            let mut forced = SchemaNode::new();
                            forced.add_schema(DataType::Schema(val));
                            *property = forced;
                            false
                        } else {
                            true
                        }
                    });
                    let hash = row.schema_hash();
                    if seen_hashes.insert(hash) {
                        processed_count += 1;
                        builders.push(row);
                    }
                }
            }
        }
        builder.add_builders(builders);
        next = new.end;
    }
    processed_count
}

/// Recursively convert fields matching force_field_types BEFORE unification runs.
/// This ensures structural consistency so that unification can succeed.
pub(crate) fn preprocess_force_field_types(schema: &mut Value, config: &SchemaInferenceConfig) {
    match schema {
        Value::Object(obj) => {
            // Process properties
            if let Some(props) = obj.get_mut("properties") {
                if let Some(props_obj) = props.as_object_mut() {
                    for (field_name, field_schema) in props_obj.iter_mut() {
                        // Check if this field should be forced to a type
                        if let Some(forced) = config.force_field_types.get(field_name) {
                            if forced == "map" {
                                convert_to_map(field_schema, field_name, config);
                            }
                        }
                        // Recurse into the field schema
                        preprocess_force_field_types(field_schema, config);
                    }
                }
            }
            // Recurse into items (for arrays)
            if let Some(items) = obj.get_mut("items") {
                preprocess_force_field_types(items, config);
            }
            // Recurse into additionalProperties (for maps)
            if let Some(additional) = obj.get_mut("additionalProperties") {
                preprocess_force_field_types(additional, config);
            }
            // Recurse into anyOf branches
            if let Some(Value::Array(any_of)) = obj.get_mut("anyOf") {
                for item in any_of {
                    preprocess_force_field_types(item, config);
                }
            }
        }
        Value::Array(arr) => {
            // Handle union types like ["null", {...}]
            for item in arr {
                preprocess_force_field_types(item, config);
            }
        }
        _ => {}
    }
}

/// The fields forced within the values of an object about to become a map, forced first,
/// so that its values are unified with them as maps already: within its properties' schemas,
/// a list's items and a union's branches, but not its properties themselves, which are the
/// map's keys rather than fields (`a` in `{"a": {"a": 0}}` forced at `a`).
fn preprocess_map_values(obj: &mut serde_json::Map<String, Value>, config: &SchemaInferenceConfig) {
    if let Some(Value::Object(props)) = obj.get_mut("properties") {
        for value in props.values_mut() {
            preprocess_force_field_types(value, config);
        }
    }
    if let Some(items) = obj.get_mut("items") {
        preprocess_force_field_types(items, config);
    }
    if let Some(Value::Array(branches)) = obj.get_mut("anyOf") {
        for branch in branches {
            match branch.as_object_mut() {
                Some(b) if b.contains_key("properties") => preprocess_map_values(b, config),
                _ => preprocess_force_field_types(branch, config),
            }
        }
    }
}

/// Convert any schema to a Map<string, string> schema
fn convert_to_map(schema: &mut Value, field_name: &str, config: &SchemaInferenceConfig) {
    // Handle union types first: ["null", {...}] or [Record, "string"]
    if let Value::Array(arr) = schema {
        // Check if it's a nullable union
        let has_null = arr.iter().any(|v| {
            v == &Value::String("null".into())
                || v.get("type") == Some(&Value::String("null".into()))
        });
        if has_null {
            // Create nullable map
            *schema = serde_json::json!({
                "type": ["null", "object"],
                "additionalProperties": {"type": "string"}
            });
        } else {
            // Non-nullable map
            *schema = serde_json::json!({
                "type": "object",
                "additionalProperties": {"type": "string"}
            });
        }
        return;
    }

    if let Value::Object(obj) = schema {
        // Check if already a map
        if obj.contains_key("additionalProperties") {
            return;
        }
        preprocess_map_values(obj, config);

        // Check for nullable type: {"type": ["null", "object"]}
        let is_nullable = obj
            .get("type")
            .and_then(|t| t.as_array())
            .map(|arr| arr.contains(&Value::String("null".into())))
            .unwrap_or(false);

        // The values' common schema (string if they have none), before properties go
        let values = forced_map_value_schema(obj, Some(field_name), config);

        // Convert to map (a list's items are in the values now)
        obj.shift_remove("properties");
        obj.shift_remove("required");
        obj.shift_remove("anyOf");
        obj.shift_remove("items");

        if is_nullable {
            obj.insert("type".to_string(), serde_json::json!(["null", "object"]));
        } else {
            obj.insert("type".to_string(), serde_json::json!("object"));
        }
        obj.insert("additionalProperties".to_string(), values);
    }
}

/// How the merged schema is rewritten (map inference and unification).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Rewrite {
    /// Written out as `Value`s and rewritten in place: the way debugging takes, so that it
    /// reports as it did
    Values,
    /// Written out as a DAG, each distinct part once, and rewritten there: only the
    /// rewritten schema is written out as `Value`s
    Dag,
}

/// The builder's schema, rewritten.
fn rewrite_merged(builder: SchemaBuilder, config: &SchemaInferenceConfig, way: Rewrite) -> Value {
    // It changes only a field forced to be a map
    let forced_maps = config.force_field_types.values().any(|t| t == "map");
    match way {
        Rewrite::Values => {
            let mut schema = crate::phase::write_schema(|| builder.to_schema());
            // The builder's tree is freed on the rayon pool while the schema is rewritten
            rayon::spawn(move || drop(builder));
            crate::phase::rewrite(|| {
                profile!(
                    config,
                    "Applying force field types ({})",
                    current_time_hms()
                );
                if forced_maps {
                    preprocess_force_field_types(&mut schema, config);
                }
                profile!(config, "Rewriting objects ({})", current_time_hms());
                rewrite_objects(&mut schema, None, config, true);
            });
            schema
        }
        Rewrite::Dag => {
            let mut on = OnDag::new(crate::dag::Dag::new(), config);
            let schema = crate::phase::write_schema(|| builder.to_dag(&mut on.dag));
            rayon::spawn(move || drop(builder));
            let schema = crate::phase::rewrite(|| {
                profile!(
                    config,
                    "Applying force field types ({})",
                    current_time_hms()
                );
                let schema = match forced_maps {
                    true => on.preprocess_force_field_types(schema),
                    false => schema,
                };
                profile!(config, "Rewriting objects ({})", current_time_hms());
                on.rewrite_objects(schema, None, true)
            });
            crate::phase::materialise(|| on.dag.to_value(schema))
        }
    }
}

/// Infer JSON schema from a collection of JSON strings
pub fn infer_json_schema_from_strings<S: AsRef<str> + Sync>(
    json_strings: &[S],
    config: SchemaInferenceConfig,
) -> Result<SchemaInferenceResult, String> {
    let way = if config.debug {
        Rewrite::Values
    } else {
        Rewrite::Dag
    };
    infer_json_schema_from_strings_by(json_strings, config, way)
}

/// `infer_json_schema_from_strings`, its merged schema rewritten the given way.
pub(crate) fn infer_json_schema_from_strings_by<S: AsRef<str> + Sync>(
    json_strings: &[S],
    config: SchemaInferenceConfig,
    way: Rewrite,
) -> Result<SchemaInferenceResult, String> {
    profile!(
        config,
        "Processing {} strings ({})",
        json_strings.len(),
        current_time_hms()
    );
    debug!(config, "Schema inference config: {:#?}", config);
    if json_strings.is_empty() {
        return Err("No JSON strings provided".to_string());
    }

    // Wrap the entire genson-rs interaction in panic handling
    let result = panic::catch_unwind(AssertUnwindSafe(
        || -> Result<SchemaInferenceResult, String> {
            // Create schema builder
            let mut builder = get_builder(config.schema_uri.as_deref());

            profile!(config, "Starting preparation loop ({})", current_time_hms());

            let use_parallel = std::env::var("GENSON_PARALLEL")
                .map(|v| v == "1" || v.to_lowercase() == "true")
                .unwrap_or_else(|_| json_strings.len() >= PARALLEL_THRESHOLD);

            let processed_count = if use_parallel {
                match process_json_strings_interned(json_strings, &config, &mut builder) {
                    Some(processed_count) => processed_count,
                    None => crate::phase::rows(|| {
                        process_json_strings_parallel(json_strings, &config, &mut builder)
                    })?,
                }
            } else {
                crate::phase::rows(|| {
                    process_json_strings_sequential(json_strings, &config, &mut builder)
                })?
            };

            // Get final schema
            let mut final_schema = rewrite_merged(builder, &config, way);
            profile!(config, "Reordering unions ({})", current_time_hms());
            crate::phase::reorder(|| reorder_unions(&mut final_schema));

            #[cfg(feature = "avro")]
            if config.avro {
                #[cfg(feature = "cost-counters")]
                {
                    fn count_nodes(v: &Value) -> u64 {
                        match v {
                            Value::Array(xs) => 1 + xs.iter().map(count_nodes).sum::<u64>(),
                            Value::Object(m) => 1 + m.values().map(count_nodes).sum::<u64>(),
                            _ => 1,
                        }
                    }
                    crate::cost_counters::add(
                        &crate::cost_counters::ids::avrotize_node,
                        count_nodes(&final_schema),
                    );
                }
                let avro_schema = crate::phase::avro(|| {
                    SchemaInferenceResult {
                        schema: final_schema,
                        processed_count,
                    }
                    .to_avro_schema(
                        "genson", // namespace
                        Some(""),
                        Some(""), // base_uri
                        false,    // don't split top-level
                    )
                });
                return Ok(SchemaInferenceResult {
                    schema: avro_schema,
                    processed_count,
                });
            }

            Ok(SchemaInferenceResult {
                schema: final_schema,
                processed_count,
            })
        },
    ));

    // Handle the result of panic::catch_unwind
    match result {
        Ok(Ok(schema_result)) => Ok(schema_result),
        Ok(Err(e)) => Err(e),
        Err(_panic) => Err("JSON schema inference failed due to invalid JSON input".to_string()),
    }
}

#[cfg(test)]
mod tests {
    include!("tests/schema.rs");
}
