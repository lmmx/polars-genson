//! Unified measurement harness for Perf Swarm 5 cost model.
//!
//! Compiles identically on:
//! - clean baseline `7b97888` (`--release --features avro,parquet`) for timings & callgrind
//! - research branch (`--release --features avro,parquet,alloc-stats`) for exact allocations
//! - research branch (`--release --features avro,parquet,cost-counters`) for deterministic op counters
//!
//! Subcommands:
//!   cost_bench infer  <parquet|ndjson|array> <col> <mode> [--limit N] [--runs R]
//!   cost_bench pipe   <parquet> <col> <mode> <avsc> [--limit N] [--runs R]
//!   cost_bench norm   <parquet|ndjson> <col> <mode> <avsc> [--limit N] [--runs R]
//!   cost_bench micro  <kind> <parquet|ndjson> <col> [--limit N] [--runs R]

#![allow(unexpected_cfgs)]

use arrow::array::{Array, ArrayRef};
use genson_core::conform::{conform, data_type_from_spec};
use genson_core::extract::{extract_invariants_rows, Extracted, Scan};
use genson_core::normalise::{
    normalise_to_json, normalise_values, prune_schema, MapEncoding, NormaliseConfig, NormalisePlan,
};
use genson_core::parquet::{
    avro_record_fields, read_string_column_arrays, values_to_struct_array,
};
use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig};
use rayon::prelude::*;
use serde_json::Value;
use std::collections::HashSet;
use std::io::BufRead;
use std::sync::OnceLock;
use std::time::Instant;

#[repr(C)]
struct Rusage {
    ru_utime: [i64; 2],
    ru_stime: [i64; 2],
    ru_maxrss: i64,
    ru_ixrss: i64,
    ru_idrss: i64,
    ru_isrss: i64,
    ru_minflt: i64,
    ru_majflt: i64,
    _rest: [i64; 8],
}

extern "C" {
    fn getrusage(who: i32, usage: *mut Rusage) -> i32;
}

#[derive(Clone, Copy)]
struct ProcStat {
    user: f64,
    sys: f64,
    minflt: i64,
    maxrss_kb: i64,
}

fn rusage() -> ProcStat {
    let mut r: Rusage = unsafe { std::mem::zeroed() };
    unsafe { getrusage(0, &mut r) };
    let t = |tv: [i64; 2]| tv[0] as f64 + tv[1] as f64 / 1e6;
    ProcStat {
        user: t(r.ru_utime),
        sys: t(r.ru_stime),
        minflt: r.ru_minflt,
        maxrss_kb: r.ru_maxrss,
    }
}

fn pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| rayon::ThreadPoolBuilder::new().build().expect("rayon pool"))
}

/// Never inlined so callgrind can toggle collection precisely around measured work.
/// Installing onto a reused rayon pool guarantees RAYON_NUM_THREADS=1 work runs
/// strictly inside `on_the_pool` (matching `scorecard.rs`).
#[inline(never)]
fn measured<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    #[inline(never)]
    fn on_the_pool<R>(f: impl FnOnce() -> R) -> R {
        f()
    }
    pool().install(|| on_the_pool(f))
}

#[inline(never)]
fn stage_parquet_read<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(feature = "alloc-stats")]
    return genson_core::phase::record_stage("stage_parquet_read", f);
    #[cfg(not(feature = "alloc-stats"))]
    f()
}

#[inline(never)]
fn stage_extract<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(feature = "alloc-stats")]
    return genson_core::phase::record_stage("stage_extract", f);
    #[cfg(not(feature = "alloc-stats"))]
    f()
}

#[inline(never)]
fn stage_decode<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(feature = "alloc-stats")]
    return genson_core::phase::record_stage("stage_decode", f);
    #[cfg(not(feature = "alloc-stats"))]
    f()
}

#[inline(never)]
fn stage_conform<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(feature = "alloc-stats")]
    return genson_core::phase::record_stage("stage_conform", f);
    #[cfg(not(feature = "alloc-stats"))]
    f()
}

fn reset_counters() {
    #[cfg(feature = "cost-counters")]
    genson_core::cost_counters::reset();
}

fn counters_json_field() -> String {
    #[cfg(feature = "cost-counters")]
    {
        format!(",\"counters\":{}", genson_core::cost_counters::snapshot_json())
    }
    #[cfg(not(feature = "cost-counters"))]
    {
        String::new()
    }
}

fn take_alloc_json_field(runs: usize) -> String {
    #[cfg(feature = "alloc-stats")]
    {
        let recorded = genson_core::phase::take_stats();
        let per_run = if runs > 0 { recorded.len() / runs } else { 0 };
        let from = recorded.len().saturating_sub(per_run);
        let entries: Vec<String> = recorded[from..]
            .iter()
            .map(|s| {
                format!(
                    "{{\"stage\":\"{}\",\"allocations\":{},\"bytes\":{},\"peak_live\":{}}}",
                    s.stage, s.allocations, s.bytes, s.peak_live
                )
            })
            .collect();
        format!(",\"alloc_stages\":[{}]", entries.join(","))
    }
    #[cfg(not(feature = "alloc-stats"))]
    {
        let _ = runs;
        String::new()
    }
}

fn clear_alloc_stats() {
    #[cfg(feature = "alloc-stats")]
    genson_core::phase::take_stats();
}

fn load_rows(path: &str, col: &str, limit: usize) -> Vec<String> {
    if path.ends_with(".parquet") {
        let sc = read_string_column_arrays(path, col).expect("read parquet");
        sc.rows()
            .into_iter()
            .flatten()
            .take(limit)
            .map(str::to_string)
            .collect()
    } else if path.ends_with(".array.json") {
        let txt = std::fs::read_to_string(path).expect("read array json");
        vec![txt]
    } else {
        let file = std::io::BufReader::new(std::fs::File::open(path).expect("open ndjson"));
        file.lines()
            .take(limit)
            .map(|l| l.expect("read line"))
            .filter(|l| !l.trim().is_empty())
            .collect()
    }
}

fn config_for(mode: &str) -> SchemaInferenceConfig {
    let set = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
    let mut cfg = SchemaInferenceConfig::default();
    match mode {
        "default_ndjson" => {
            cfg.delimiter = Some(b'\n');
            cfg.max_builders = Some(100);
        }
        "default_nodelim" | "array_blob_nodelim" => {
            cfg.delimiter = None;
            cfg.max_builders = Some(100);
        }
        "claims_infer" | "pp_claims_extract_infer" => {
            cfg.delimiter = Some(b'\n');
            cfg.map_threshold = 0;
            cfg.unify_maps = true;
            cfg.force_field_types = [("mainsnak".into(), "record".into())].into();
            cfg.force_scalar_promotion =
                set(&["mainsnak", "datavalue", "precision", "latitude", "longitude"]);
            cfg.no_unify = set(&["qualifiers"]);
            cfg.wrap_root = Some("claims".into());
            cfg.max_builders = Some(100);
            cfg.avro = true;
        }
        "map_labels" => {
            cfg.delimiter = Some(b'\n');
            cfg.map_threshold = 0;
            cfg.wrap_root = Some("labels".into());
            cfg.avro = true;
        }
        "map_descriptions" => {
            cfg.delimiter = Some(b'\n');
            cfg.map_threshold = 0;
            cfg.wrap_root = Some("descriptions".into());
            cfg.avro = true;
        }
        "map_aliases" => {
            cfg.delimiter = Some(b'\n');
            cfg.map_threshold = 0;
            cfg.wrap_root = Some("aliases".into());
            cfg.avro = true;
        }
        "sitelinks_forced" => {
            cfg.delimiter = Some(b'\n');
            cfg.wrap_root = Some("sitelinks".into());
            cfg.force_field_types = [("sitelinks".into(), "map".into())].into();
            cfg.max_builders = Some(100);
            cfg.avro = true;
        }
        "forced_payload" => {
            cfg.delimiter = Some(b'\n');
            cfg.force_field_types = [("payload".into(), "map".into())].into();
            cfg.max_builders = Some(100);
            cfg.avro = true;
        }
        "hetero_avro" => {
            cfg.delimiter = Some(b'\n');
            cfg.avro = true;
        }
        "unify_maps" => {
            cfg.delimiter = Some(b'\n');
            cfg.map_threshold = 0;
            cfg.unify_maps = true;
            cfg.avro = true;
        }
        "seq_nodelim" => {
            cfg.delimiter = None;
            cfg.avro = false;
        }
        other => panic!("unknown mode: {other}"),
    }
    cfg
}

fn flag_val(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn run_infer(args: &[String]) {
    let path = &args[2];
    let col = &args[3];
    let mode = &args[4];
    let limit = flag_val(args, "--limit").map_or(usize::MAX, |s| s.parse().unwrap());
    let runs = flag_val(args, "--runs").map_or(1, |s| s.parse().unwrap());
    let rows = load_rows(path, col, limit);
    let bytes: usize = rows.iter().map(String::len).sum();
    let mut cfg = config_for(mode);
    if args.iter().any(|a| a == "--values-rewrite") {
        cfg.debug = true;
    }

    // Warm thread pool once outside measurement
    let _ = pool();
    clear_alloc_stats();
    let mut timings = Vec::new();
    let mut last_hash = 0u64;
    let mut last_processed = 0usize;
    let mut last_schema_len = 0usize;

    for r in 0..runs {
        if r == runs - 1 {
            reset_counters();
        }
        let s0 = rusage();
        let t0 = Instant::now();
        let res = measured(|| infer_json_schema_from_strings(&rows, cfg.clone())).expect("infer ok");
        let wall = t0.elapsed().as_secs_f64();
        let s1 = rusage();
        let schema_str = res.schema.to_string();
        last_hash = xxhash_rust::xxh64::xxh64(schema_str.as_bytes(), 0);
        last_processed = res.processed_count;
        last_schema_len = schema_str.len();
        timings.push(format!(
            "{{\"wall\":{wall:.6},\"user\":{:.6},\"sys\":{:.6},\"minflt\":{},\"maxrss_kb\":{}}}",
            s1.user - s0.user,
            s1.sys - s0.sys,
            s1.minflt - s0.minflt,
            s1.maxrss_kb
        ));
    }
    println!(
        "{{\"cmd\":\"infer\",\"mode\":\"{mode}\",\"rows\":{},\"bytes\":{bytes},\"threads\":{},\"processed\":{last_processed},\"schema_len\":{last_schema_len},\"schema_hash\":\"{last_hash:016x}\",\"runs\":[{}]{}{}}}",
        rows.len(),
        rayon::current_num_threads(),
        timings.join(","),
        take_alloc_json_field(runs),
        counters_json_field(),
    );
}

fn run_pipe(args: &[String]) {
    let path = &args[2];
    let col = &args[3];
    let mode = &args[4];
    let avsc_path = &args[5];
    let limit = flag_val(args, "--limit").map_or(usize::MAX, |s| s.parse().unwrap());
    let runs = flag_val(args, "--runs").map_or(1, |s| s.parse().unwrap());

    let known: Value =
        serde_json::from_str(&std::fs::read_to_string(avsc_path).expect("read avsc"))
            .expect("parse avsc");
    let is_claims = mode.contains("claims");
    let invariants: Vec<(String, String)> = if is_claims {
        [
            ("labels", "id"),
            ("property-labels", "property"),
            ("unit-labels", "unit"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
    } else {
        vec![]
    };
    let prune: HashSet<String> = if is_claims {
        ["mainsnak__string", "value__string", "value", "error"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    } else {
        HashSet::new()
    };
    let wrap_root = match mode.as_str() {
        "claims_strict" | "claims_nonstrict" | "claims_infer" | "pp_claims_pipe"
        | "pp_claims_extract_infer" => Some("claims".to_string()),
        "map_labels" | "map_labels_pipe" => Some("labels".to_string()),
        "map_descriptions" | "map_descriptions_pipe" => Some("descriptions".to_string()),
        "map_aliases" | "map_aliases_pipe" => Some("aliases".to_string()),
        "sitelinks_strict" | "sitelinks_pipe" | "sitelinks_forced" => Some("sitelinks".to_string()),
        _ => None,
    };
    let norm_cfg = NormaliseConfig {
        empty_as_null: true,
        coerce_string: false,
        map_encoding: MapEncoding::KeyValueEntries,
        wrap_root,
    };
    let mut pruned_schema = known.clone();
    prune_schema(&mut pruned_schema, &prune);
    let fields = avro_record_fields(&pruned_schema, false).expect("avro_record_fields");
    let spec_val = fields_to_polars_spec(&fields);
    let target = data_type_from_spec(&spec_val).expect("target spec");
    let plan = NormalisePlan::new(&known, &norm_cfg, &prune);
    let use_strict = !mode.contains("nonstrict");
    let arrow_plan = if use_strict {
        plan.to_arrow_strict(&fields)
            .expect("strict plan compiles")
    } else {
        plan.to_arrow(&fields).expect("arrow plan compiles")
    };
    let scan_mode = if mode.contains("extract_all") {
        Scan::All
    } else {
        Scan::Keyed
    };

    let _ = pool();
    clear_alloc_stats();
    let mut timings = Vec::new();
    let mut total_bytes = 0usize;
    let mut n_rows = 0usize;

    for r in 0..runs {
        if r == runs - 1 {
            reset_counters();
        }
        let s0 = rusage();
        let t_all = Instant::now();

        let (pq_wall, extract_wall, decode_wall, conform_wall, rows_seen, bytes_seen) =
            measured(|| {
                let t0 = Instant::now();
                let sc = stage_parquet_read(|| read_string_column_arrays(path, col).expect("read pq"));
                let pq_wall = t0.elapsed().as_secs_f64();

                let raw_rows: Vec<Option<&str>> = sc.rows().into_iter().take(limit).collect();
                let rows_seen = raw_rows.len();
                let bytes_seen: usize = raw_rows.iter().flatten().map(|s| s.len()).sum();

                let t1 = Instant::now();
                let slim_owned: Option<Extracted> = if !invariants.is_empty() {
                    let ex = stage_extract(|| {
                        let e = extract_invariants_rows(&raw_rows, &invariants, scan_mode)
                            .expect("extract ok");
                        Extracted::from(e)
                    });
                    Some(ex)
                } else {
                    None
                };
                let extract_wall = t1.elapsed().as_secs_f64();

                let slim_refs: Vec<Option<&str>> = match &slim_owned {
                    Some(e) => e.rows.iter().map(Option::as_deref).collect(),
                    None => raw_rows,
                };
                let batch_rows = slim_refs
                    .len()
                    .div_ceil(rayon::current_num_threads() * 4)
                    .max(1);

                let t2 = Instant::now();
                let decoded: Vec<_> = stage_decode(|| {
                    slim_refs
                        .par_chunks(batch_rows)
                        .enumerate()
                        .map(|(b, chunk)| {
                            arrow_plan
                                .normalise(chunk, b * batch_rows)
                                .expect("batch decoded")
                        })
                        .collect()
                });
                let decode_wall = t2.elapsed().as_secs_f64();

                let (arrays, _pruned): (Vec<_>, Vec<_>) = decoded.into_iter().unzip();
                let t3 = Instant::now();
                let conformed: Vec<_> = stage_conform(|| {
                    arrays
                        .into_par_iter()
                        .map(|a| {
                            let aref: ArrayRef = std::sync::Arc::new(a);
                            conform(&aref, &target).expect("conform ok")
                        })
                        .collect()
                });
                let conform_wall = t3.elapsed().as_secs_f64();
                drop(conformed);
                drop(slim_owned);
                drop(sc);
                (pq_wall, extract_wall, decode_wall, conform_wall, rows_seen, bytes_seen)
            });

        n_rows = rows_seen;
        total_bytes = bytes_seen;
        let wall = t_all.elapsed().as_secs_f64();
        let s1 = rusage();
        timings.push(format!(
            "{{\"wall\":{wall:.6},\"pq_read\":{pq_wall:.6},\"extract\":{extract_wall:.6},\"decode\":{decode_wall:.6},\"conform\":{conform_wall:.6},\"user\":{:.6},\"sys\":{:.6},\"minflt\":{},\"maxrss_kb\":{}}}",
            s1.user - s0.user,
            s1.sys - s0.sys,
            s1.minflt - s0.minflt,
            s1.maxrss_kb
        ));
    }
    println!(
        "{{\"cmd\":\"pipe\",\"mode\":\"{mode}\",\"rows\":{n_rows},\"bytes\":{total_bytes},\"threads\":{},\"runs\":[{}]{}{}}}",
        rayon::current_num_threads(),
        timings.join(","),
        take_alloc_json_field(runs),
        counters_json_field(),
    );
}

fn fields_to_polars_spec(fields: &arrow::datatypes::Fields) -> Value {
    let entries: Vec<Value> = fields
        .iter()
        .map(|f| serde_json::json!([f.name(), dt_to_spec(f.data_type())]))
        .collect();
    serde_json::json!({"Struct": entries})
}

fn dt_to_spec(dt: &arrow::datatypes::DataType) -> Value {
    use arrow::datatypes::DataType as D;
    match dt {
        D::Utf8 | D::LargeUtf8 | D::Utf8View => serde_json::json!("String"),
        D::Int64 => serde_json::json!("Int64"),
        D::Float64 => serde_json::json!("Float64"),
        D::Boolean => serde_json::json!("Boolean"),
        D::Null => serde_json::json!("Null"),
        D::Struct(fs) => fields_to_polars_spec(fs),
        D::List(f) | D::LargeList(f) => serde_json::json!({"List": dt_to_spec(f.data_type())}),
        D::Map(f, _) => serde_json::json!({"List": dt_to_spec(f.data_type())}),
        other => panic!("unsupported dt in spec: {other:?}"),
    }
}

fn run_norm(args: &[String]) {
    let path = &args[2];
    let col = &args[3];
    let mode = &args[4];
    let avsc_path = &args[5];
    let limit = flag_val(args, "--limit").map_or(usize::MAX, |s| s.parse().unwrap());
    let runs = flag_val(args, "--runs").map_or(1, |s| s.parse().unwrap());
    let wrap_root = flag_val(args, "--wrap-root");

    let schema: Value =
        serde_json::from_str(&std::fs::read_to_string(avsc_path).expect("read avsc"))
            .expect("parse avsc");
    let rows = load_rows(path, col, limit);
    let bytes: usize = rows.iter().map(String::len).sum();
    let opt_refs: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
    let cfg = NormaliseConfig {
        empty_as_null: true,
        coerce_string: false,
        map_encoding: MapEncoding::KeyValueEntries,
        wrap_root,
    };
    let fields = avro_record_fields(&schema, false).expect("fields");
    let plan = NormalisePlan::new(&schema, &cfg, &HashSet::new());

    let _ = pool();
    clear_alloc_stats();
    let mut timings = Vec::new();
    for r in 0..runs {
        if r == runs - 1 {
            reset_counters();
        }
        let s0 = rusage();
        let t0 = Instant::now();
        let out_bytes: usize = measured(|| match mode.as_str() {
            "arrow_plan" => {
                let ap = plan.to_arrow(&fields).expect("arrow plan");
                let (arr, _) = ap.normalise(&opt_refs, 0).expect("ok");
                arr.len()
            }
            "arrow_plan_strict" => {
                let ap = plan.to_arrow_strict(&fields).expect("strict arrow plan");
                let (arr, _) = ap.normalise(&opt_refs, 0).expect("ok");
                arr.len()
            }
            "arrow_to_json" => {
                let v = normalise_to_json(&plan, Some(&fields), &opt_refs);
                v.iter().map(String::len).sum()
            }
            "value_path" => {
                let vals: Vec<Value> = rows
                    .iter()
                    .map(|r| serde_json::from_str(r).unwrap_or(Value::Null))
                    .collect();
                let norm = normalise_values(vals, &schema, &cfg);
                let arr = values_to_struct_array(&norm, &fields).expect("v2s");
                arr.len()
            }
            "value_to_json" => {
                let vals: Vec<Value> = rows
                    .iter()
                    .map(|r| serde_json::from_str(r).unwrap_or(Value::Null))
                    .collect();
                let norm = normalise_values(vals, &schema, &cfg);
                norm.iter()
                    .map(|v| serde_json::to_string(v).unwrap().len())
                    .sum()
            }
            other => panic!("unknown norm mode: {other}"),
        });
        let wall = t0.elapsed().as_secs_f64();
        let s1 = rusage();
        timings.push(format!(
            "{{\"wall\":{wall:.6},\"user\":{:.6},\"sys\":{:.6},\"minflt\":{},\"maxrss_kb\":{},\"out\":{out_bytes}}}",
            s1.user - s0.user,
            s1.sys - s0.sys,
            s1.minflt - s0.minflt,
            s1.maxrss_kb
        ));
    }
    println!(
        "{{\"cmd\":\"norm\",\"mode\":\"{mode}\",\"rows\":{},\"bytes\":{bytes},\"runs\":[{}]{}{}}}",
        rows.len(),
        timings.join(","),
        take_alloc_json_field(runs),
        counters_json_field(),
    );
}

fn run_micro(args: &[String]) {
    let kind = &args[2];
    let path = &args[3];
    let col = &args[4];
    let limit = flag_val(args, "--limit").map_or(usize::MAX, |s| s.parse().unwrap());
    let runs = flag_val(args, "--runs").map_or(3, |s| s.parse().unwrap());
    let rows = load_rows(path, col, limit);
    let bytes: usize = rows.iter().map(String::len).sum();
    let _ = pool();
    let mut timings = Vec::new();
    let mut sink_out = 0u64;

    for _ in 0..runs {
        let s0 = rusage();
        let t0 = Instant::now();
        sink_out = measured(|| match kind.as_str() {
            "validate_serde_once" => {
                let mut ok = 0u64;
                for r in &rows {
                    let mut de = serde_json::Deserializer::from_str(r);
                    let _: serde::de::IgnoredAny =
                        serde::de::Deserialize::deserialize(&mut de).expect("valid");
                    de.end().expect("end");
                    ok += 1;
                }
                ok
            }
            "simd_tape" => {
                let mut n = 0u64;
                let mut buf = Vec::new();
                for r in &rows {
                    buf.clear();
                    buf.extend_from_slice(r.as_bytes());
                    let t = simd_json::to_tape(&mut buf).expect("valid");
                    n += t.0.len() as u64;
                }
                n
            }
            "arrow_string_floor" => {
                let mut b = arrow::array::StringBuilder::new();
                let mut buf = Vec::new();
                for r in &rows {
                    buf.clear();
                    buf.extend_from_slice(r.as_bytes());
                    let t = simd_json::to_tape(&mut buf).expect("valid");
                    for node in &t.0 {
                        if let simd_json::Node::String(s) = node {
                            b.append_value(*s);
                        }
                    }
                }
                b.finish().len() as u64
            }
            "parquet_read" => {
                let sc = read_string_column_arrays(path, col).expect("pq");
                sc.rows().into_iter().flatten().map(|s| s.len() as u64).sum()
            }
            "extract_keyed" => {
                let spec: Vec<(String, String)> = [
                    ("labels", "id"),
                    ("property-labels", "property"),
                    ("unit-labels", "unit"),
                ]
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect();
                let refs: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
                let ex = extract_invariants_rows(&refs, &spec, Scan::Keyed).expect("ok");
                ex.rows.len() as u64
            }
            "extract_all" => {
                let spec: Vec<(String, String)> = [
                    ("labels", "id"),
                    ("property-labels", "property"),
                    ("unit-labels", "unit"),
                ]
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect();
                let refs: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
                let ex = extract_invariants_rows(&refs, &spec, Scan::All).expect("ok");
                ex.rows.len() as u64
            }
            "extract_value" => {
                let spec: Vec<(String, String)> = [
                    ("labels", "id"),
                    ("property-labels", "property"),
                    ("unit-labels", "unit"),
                ]
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect();
                let refs: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
                let ex =
                    genson_core::extract::extract_invariants_by_value(&refs, &spec).expect("ok");
                ex.rows.len() as u64
            }
            "schema_infer_collapsed" => {
                let cfg = config_for("claims_infer");
                let res = infer_json_schema_from_strings(&rows, cfg).expect("ok");
                res.processed_count as u64
            }
            "value_parse_only" => {
                let mut n = 0u64;
                for r in &rows {
                    let v: Value = serde_json::from_str(r).expect("valid");
                    if v.is_object() {
                        n += 1;
                    }
                }
                n
            }
            other => panic!("unknown micro kind: {other}"),
        });
        let wall = t0.elapsed().as_secs_f64();
        let s1 = rusage();
        timings.push(format!(
            "{{\"wall\":{wall:.6},\"user\":{:.6},\"sys\":{:.6},\"minflt\":{},\"maxrss_kb\":{},\"out\":{sink_out}}}",
            s1.user - s0.user,
            s1.sys - s0.sys,
            s1.minflt - s0.minflt,
            s1.maxrss_kb
        ));
    }
    println!(
        "{{\"cmd\":\"micro\",\"kind\":\"{kind}\",\"rows\":{},\"bytes\":{bytes},\"out\":{sink_out},\"runs\":[{}]}}",
        rows.len(),
        timings.join(",")
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("infer") => run_infer(&args),
        Some("pipe") => run_pipe(&args),
        Some("norm") => run_norm(&args),
        Some("micro") => run_micro(&args),
        _ => {
            eprintln!("usage: cost_bench <infer|pipe|norm|micro> ...");
            std::process::exit(2);
        }
    }
}
