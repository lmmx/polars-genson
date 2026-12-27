//! Distillate recorder driver built inside `/tmp/genson-cfar-wt` (genson-core 1.4.1 @ 7b97888).
//!
//! Subcommands:
//!   distill_driver --print-marks
//!   distill_driver infer <path> <col> <mode> [--limit N] [--runs R] [--sched OUT] [--alloc OUT]
//!   distill_driver pipe  <pq> <col> <mode> <avsc> [--limit N] [--runs R] [--sched OUT] [--alloc OUT]
//!   distill_driver kernel <path> <col> [--limit N] --out DSTL

#[path = "kernel_trace.rs"]
mod kernel_trace;

use arrow::array::ArrayRef;
use genson_core::conform::{conform, data_type_from_spec};
use genson_core::distill_hook as dh;
use genson_core::extract::{extract_invariants_rows, Extracted, Scan};
use genson_core::normalise::{prune_schema, MapEncoding, NormaliseConfig, NormalisePlan};
use genson_core::parquet::{avro_record_fields, read_string_column_arrays};
use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig};
use rayon::prelude::*;
use serde_json::Value;
use std::collections::HashSet;
use std::io::BufRead;
use std::path::Path;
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
fn rusage() -> (f64, f64, i64, i64) {
    let mut r: Rusage = unsafe { std::mem::zeroed() };
    unsafe { getrusage(0, &mut r) };
    let t = |tv: [i64; 2]| tv[0] as f64 + tv[1] as f64 / 1e6;
    (t(r.ru_utime), t(r.ru_stime), r.ru_minflt, r.ru_maxrss)
}

fn pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| rayon::ThreadPoolBuilder::new().build().expect("rayon pool"))
}

fn flag_val(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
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
        vec![std::fs::read_to_string(path).expect("read array")]
    } else {
        let f = std::io::BufReader::new(std::fs::File::open(path).expect("open ndjson"));
        f.lines()
            .take(limit)
            .map(|l| l.expect("line"))
            .filter(|l| !l.trim().is_empty())
            .collect()
    }
}

#[inline(never)]
fn on_the_pool<R>(f: impl FnOnce() -> R) -> R {
    f()
}

fn config_for(mode: &str) -> SchemaInferenceConfig {
    let set = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
    let mut cfg = SchemaInferenceConfig::default();
    match mode {
        "default_ndjson" => {
            cfg.delimiter = Some(b'\n');
            cfg.max_builders = Some(100);
        }
        "default_avro" | "default_cold_pipe" => {
            cfg.delimiter = Some(b'\n');
            cfg.max_builders = Some(100);
            cfg.avro = true;
        }
        "hetero_avro" => {
            cfg.delimiter = Some(b'\n');
            cfg.max_builders = Some(100);
            cfg.avro = true;
        }
        "unify_maps" => {
            cfg.delimiter = Some(b'\n');
            cfg.map_threshold = 0;
            cfg.unify_maps = true;
            cfg.max_builders = Some(100);
            cfg.avro = true;
        }
        "claims_infer" | "pp_claims_extract_infer" | "claims_cold_pipe" => {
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
        "labels_forced" => {
            cfg.delimiter = Some(b'\n');
            cfg.wrap_root = Some("labels".into());
            cfg.force_field_types = [("labels".into(), "map".into())].into();
            cfg.max_builders = Some(100);
            cfg.avro = true;
        }
        "map_descriptions" => {
            cfg.delimiter = Some(b'\n');
            cfg.map_threshold = 0;
            cfg.wrap_root = Some("descriptions".into());
            cfg.avro = true;
        }
        "descriptions_forced" => {
            cfg.delimiter = Some(b'\n');
            cfg.wrap_root = Some("descriptions".into());
            cfg.force_field_types = [("descriptions".into(), "map".into())].into();
            cfg.max_builders = Some(100);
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
        other => panic!("unknown mode: {other}"),
    }
    cfg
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
        other => panic!("unsupported dt: {other:?}"),
    }
}

fn hash_array_tree(arr: &dyn arrow::array::Array) -> u64 {
    use arrow::array::*;
    use arrow::datatypes::DataType as D;
    let mut h = xxhash_rust::xxh64::xxh64(&(arr.len() as u64).to_le_bytes(), 0);
    if let Some(nb) = arr.nulls() {
        h ^= xxhash_rust::xxh64::xxh64(nb.validity(), 1);
    }
    match arr.data_type() {
        D::Utf8 => {
            let a = arr.as_any().downcast_ref::<StringArray>().unwrap();
            h ^= xxhash_rust::xxh64::xxh64(a.value_data(), 2);
            let off: &[u8] = unsafe {
                std::slice::from_raw_parts(a.value_offsets().as_ptr() as *const u8, a.value_offsets().len() * 4)
            };
            h ^= xxhash_rust::xxh64::xxh64(off, 3);
        }
        D::LargeUtf8 => {
            let a = arr.as_any().downcast_ref::<LargeStringArray>().unwrap();
            h ^= xxhash_rust::xxh64::xxh64(a.value_data(), 2);
        }
        D::Int64 => {
            let a = arr.as_any().downcast_ref::<Int64Array>().unwrap();
            let b: &[u8] = unsafe {
                std::slice::from_raw_parts(a.values().as_ptr() as *const u8, a.values().len() * 8)
            };
            h ^= xxhash_rust::xxh64::xxh64(b, 4);
        }
        D::Float64 => {
            let a = arr.as_any().downcast_ref::<Float64Array>().unwrap();
            let b: &[u8] = unsafe {
                std::slice::from_raw_parts(a.values().as_ptr() as *const u8, a.values().len() * 8)
            };
            h ^= xxhash_rust::xxh64::xxh64(b, 5);
        }
        D::Boolean => {
            let a = arr.as_any().downcast_ref::<BooleanArray>().unwrap();
            h ^= xxhash_rust::xxh64::xxh64(a.values().values(), 6);
        }
        D::Struct(_) => {
            let a = arr.as_any().downcast_ref::<StructArray>().unwrap();
            for col in a.columns() {
                h = h.rotate_left(7) ^ hash_array_tree(col.as_ref());
            }
        }
        D::List(_) => {
            let a = arr.as_any().downcast_ref::<ListArray>().unwrap();
            h = h.rotate_left(7) ^ hash_array_tree(a.values().as_ref());
        }
        D::LargeList(_) => {
            let a = arr.as_any().downcast_ref::<LargeListArray>().unwrap();
            h = h.rotate_left(7) ^ hash_array_tree(a.values().as_ref());
        }
        _ => {}
    }
    h
}

fn clear_alloc() {
    #[cfg(feature = "alloc-stats")]
    genson_core::phase::take_stats();
}

fn save_alloc(path: &Path, user_s: f64, sys_s: f64, minflt: i64, maxrss_kb: i64, purge_mode: &str) {
    #[cfg(feature = "alloc-stats")]
    {
        let stats = genson_core::phase::take_stats();
        let recs: Vec<(u64, u8, u8, u32, u64, u64, u64)> = stats
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let sid = dh::stage_id(s.stage);
                (i as u64, sid, sid, s.allocations as u32, s.bytes, s.freed_bytes, s.peak_live)
            })
            .collect();
        let meta = vec![
            ("purge_mode", purge_mode.to_string()),
            ("user_ns", format!("{}", (user_s * 1e9) as u64)),
            ("sys_ns", format!("{}", (sys_s * 1e9) as u64)),
            ("minflt", format!("{}", minflt.max(0))),
            ("maxrss_kb", format!("{}", maxrss_kb.max(0))),
        ];
        dh::write_alloc_log(path, &recs, &meta);
    }
    #[cfg(not(feature = "alloc-stats"))]
    {
        let _ = (path, user_s, sys_s, minflt, maxrss_kb, purge_mode);
    }
}

fn wrap_alloc<R>(stage: &'static str, f: impl FnOnce() -> R) -> R {
    #[cfg(feature = "alloc-stats")]
    return genson_core::phase::record_stage(stage, f);
    #[cfg(not(feature = "alloc-stats"))]
    {
        let _ = stage;
        f()
    }
}

fn run_infer(args: &[String]) {
    let path = &args[2];
    let col = &args[3];
    let mode = &args[4];
    let limit = flag_val(args, "--limit").map_or(usize::MAX, |s| s.parse().unwrap());
    let runs = flag_val(args, "--runs").map_or(1, |s| s.parse().unwrap());
    let sched_out = flag_val(args, "--sched");
    let alloc_out = flag_val(args, "--alloc");
    let emit_marks = args.iter().any(|a| a == "--emit-marks");
    let purge_mode = if std::env::var("MIMALLOC_PURGE_DELAY").as_deref() == Ok("-1") { "off" } else { "default" };
    let rows = load_rows(path, col, limit);
    let bytes: usize = rows.iter().map(String::len).sum();
    let cfg = config_for(mode);
    let _ = pool();
    if emit_marks {
        use std::io::Write;
        let line = format!("\nDSTL_MARKS {}\n", dh::marks_spec());
        let mut err = std::io::stderr().lock();
        let _ = err.write_all(line.as_bytes());
        let _ = err.flush();
    }

    let mut timings = Vec::new();
    let mut last_hash = 0u64;
    let mut last_u = 0.0;
    let mut last_s = 0.0;
    let mut last_f = 0i64;
    let mut last_rss = 0i64;

    for r in 0..runs {
        let is_last = r == runs - 1;
        if is_last {
            clear_alloc();
            if sched_out.is_some() {
                dh::start_sched();
            }
        }
        let (u0, s0, f0, _) = rusage();
        let t0 = Instant::now();
        let res = pool().install(|| {
            on_the_pool(|| {
                dh::mark_win_enter();
                let out = infer_json_schema_from_strings(&rows, cfg.clone()).expect("infer ok");
                dh::mark_win_exit();
                out
            })
        });
        let wall = t0.elapsed().as_secs_f64();
        let (u1, s1, f1, rss) = rusage();
        last_u = u1 - u0;
        last_s = s1 - s0;
        last_f = f1 - f0;
        last_rss = rss;
        last_hash = xxhash_rust::xxh64::xxh64(res.schema.to_string().as_bytes(), 0);
        if is_last {
            if let Some(sp) = &sched_out {
                dh::stop_and_write_sched(Path::new(sp), rayon::current_num_threads(), &[("cmd", "infer"), ("mode", mode)]);
            }
            if let Some(ap) = &alloc_out {
                save_alloc(Path::new(ap), last_u, last_s, last_f, last_rss, purge_mode);
            }
        }
        timings.push(format!(
            "{{\"wall\":{wall:.6},\"user\":{last_u:.6},\"sys\":{last_s:.6},\"minflt\":{last_f},\"maxrss_kb\":{last_rss}}}"
        ));
    }
    println!(
        "{{\"cmd\":\"infer\",\"mode\":\"{mode}\",\"rows\":{},\"bytes\":{bytes},\"threads\":{},\"schema_hash\":\"{last_hash:016x}\",\"runs\":[{}]}}",
        rows.len(),
        rayon::current_num_threads(),
        timings.join(","),
    );
}

fn run_pipe(args: &[String]) {
    let path = &args[2];
    let col = &args[3];
    let mode = &args[4];
    let avsc = &args[5];
    let limit = flag_val(args, "--limit").map_or(usize::MAX, |s| s.parse().unwrap());
    let runs = flag_val(args, "--runs").map_or(1, |s| s.parse().unwrap());
    let sched_out = flag_val(args, "--sched");
    let alloc_out = flag_val(args, "--alloc");
    let emit_marks = args.iter().any(|a| a == "--emit-marks");
    let do_hash = args.iter().any(|a| a == "--hash");
    let purge_mode = if std::env::var("MIMALLOC_PURGE_DELAY").as_deref() == Ok("-1") { "off" } else { "default" };

    let known: Value = serde_json::from_str(&std::fs::read_to_string(avsc).expect("read avsc")).expect("parse avsc");
    let is_claims = mode.contains("claims");
    let invariants: Vec<(String, String)> = if is_claims {
        [("labels", "id"), ("property-labels", "property"), ("unit-labels", "unit")]
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    } else {
        vec![]
    };
    let prune: HashSet<String> = if is_claims {
        ["mainsnak__string", "value__string", "value", "error"].iter().map(|s| s.to_string()).collect()
    } else {
        HashSet::new()
    };
    let wrap_root = match mode.as_str() {
        "claims_strict" | "claims_nonstrict" | "pp_claims_pipe" => Some("claims".to_string()),
        "map_labels_pipe" => Some("labels".to_string()),
        "map_descriptions_pipe" => Some("descriptions".to_string()),
        "map_aliases_pipe" => Some("aliases".to_string()),
        "sitelinks_pipe" => Some("sitelinks".to_string()),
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
    let fields = avro_record_fields(&pruned_schema, false).expect("fields");
    let target = data_type_from_spec(&fields_to_polars_spec(&fields)).expect("target");
    let plan = NormalisePlan::new(&known, &norm_cfg, &prune);
    let arrow_plan = if mode.contains("nonstrict") {
        plan.to_arrow(&fields).expect("arrow")
    } else {
        plan.to_arrow_strict(&fields).expect("strict")
    };
    let _ = pool();
    if emit_marks {
        use std::io::Write;
        let line = format!("\nDSTL_MARKS {}\n", dh::marks_spec());
        let mut err = std::io::stderr().lock();
        let _ = err.write_all(line.as_bytes());
        let _ = err.flush();
    }

    let mut timings = Vec::new();
    let mut rows_n = 0usize;
    let mut bytes_n = 0usize;
    let mut arr_hash = 0u64;

    for r in 0..runs {
        let is_last = r == runs - 1;
        if is_last {
            clear_alloc();
            if sched_out.is_some() {
                dh::start_sched();
            }
        }
        let (u0, s0, f0, _) = rusage();
        let t_all = Instant::now();
        let (rn, bn, ah) = pool().install(|| {
            on_the_pool(|| {
                dh::mark_win_enter();
                let sa = dh::sched_active();
                let tp0 = if sa { dh::now_ns() } else { 0 };
                dh::mark_enter("parquet_read");
                let sc = wrap_alloc("parquet_read", || read_string_column_arrays(path, col).expect("read pq"));
                dh::mark_exit("parquet_read");
                let raw_rows: Vec<Option<&str>> = sc.rows().into_iter().take(limit).collect();
                let bytes_seen: usize = raw_rows.iter().flatten().map(|s| s.len()).sum();
                if sa { dh::record_stage_span("parquet_read", tp0, dh::now_ns(), bytes_seen as u64); }

                let te0 = if sa { dh::now_ns() } else { 0 };
                dh::mark_enter("extract");
                let slim_owned: Option<Extracted> = if !invariants.is_empty() {
                    Some(wrap_alloc("extract", || {
                        Extracted::from(extract_invariants_rows(&raw_rows, &invariants, Scan::Keyed).expect("extract"))
                    }))
                } else {
                    None
                };
                dh::mark_exit("extract");
                if sa { dh::record_stage_span("extract", te0, dh::now_ns(), bytes_seen as u64); }

                let slim_refs: Vec<Option<&str>> = match &slim_owned {
                    Some(e) => e.rows.iter().map(Option::as_deref).collect(),
                    None => raw_rows,
                };
                let rows_seen = slim_refs.len();
                let batch_rows = rows_seen.div_ceil(rayon::current_num_threads() * 4).max(1);

                let td0 = if sa { dh::now_ns() } else { 0 };
                dh::mark_enter("decode");
                let decoded: Vec<_> = wrap_alloc("decode", || {
                    slim_refs
                        .par_chunks(batch_rows)
                        .enumerate()
                        .map(|(b, ch)| {
                            let tt0 = if sa { dh::now_ns() } else { 0 };
                            let out = arrow_plan.normalise(ch, b * batch_rows).expect("decode");
                            if sa {
                                let wb: u64 = ch.iter().flatten().map(|s| s.len() as u64).sum();
                                dh::record_task("decode", b as u32, tt0, dh::now_ns(), wb);
                            }
                            out
                        })
                        .collect()
                });
                dh::mark_exit("decode");
                if sa { dh::record_stage_span("decode", td0, dh::now_ns(), bytes_seen as u64); }
                drop(slim_refs);

                let (arrays, pruned): (Vec<_>, Vec<_>) = decoded.into_iter().unzip();
                let tc0 = if sa { dh::now_ns() } else { 0 };
                dh::mark_enter("conform");
                let conformed: Vec<_> = wrap_alloc("conform", || {
                    arrays
                        .into_par_iter()
                        .enumerate()
                        .map(|(b, a)| {
                            let tt0 = if sa { dh::now_ns() } else { 0 };
                            let aref: ArrayRef = std::sync::Arc::new(a);
                            let c = conform(&aref, &target).expect("conform");
                            if sa {
                                dh::record_task("conform", b as u32, tt0, dh::now_ns(), c.len() as u64);
                            }
                            c
                        })
                        .collect()
                });
                dh::mark_exit("conform");
                if sa { dh::record_stage_span("conform", tc0, dh::now_ns(), bytes_seen as u64); }

                let mut ah = 0u64;
                if do_hash && is_last {
                    for c in &conformed {
                        ah = ah.rotate_left(13) ^ hash_array_tree(c.as_ref());
                    }
                }

                let tdr0 = if sa { dh::now_ns() } else { 0 };
                dh::mark_enter("drop");
                wrap_alloc("drop", || {
                    drop(conformed);
                    drop(pruned);
                    drop(slim_owned);
                    drop(sc);
                });
                dh::mark_exit("drop");
                if sa { dh::record_stage_span("drop", tdr0, dh::now_ns(), bytes_seen as u64); }

                dh::mark_win_exit();
                (rows_seen, bytes_seen, ah)
            })
        });
        let wall = t_all.elapsed().as_secs_f64();
        let (u1, s1, f1, rss) = rusage();
        rows_n = rn;
        bytes_n = bn;
        arr_hash = ah;
        if is_last {
            if let Some(sp) = &sched_out {
                dh::stop_and_write_sched(Path::new(sp), rayon::current_num_threads(), &[("cmd", "pipe"), ("mode", mode)]);
            }
            if let Some(ap) = &alloc_out {
                save_alloc(Path::new(ap), u1 - u0, s1 - s0, f1 - f0, rss, purge_mode);
            }
        }
        timings.push(format!(
            "{{\"wall\":{wall:.6},\"user\":{:.6},\"sys\":{:.6},\"minflt\":{},\"maxrss_kb\":{rss}}}",
            u1 - u0, s1 - s0, f1 - f0
        ));
    }
    println!(
        "{{\"cmd\":\"pipe\",\"mode\":\"{mode}\",\"rows\":{rows_n},\"bytes\":{bytes_n},\"threads\":{},\"arrow_hash\":\"{arr_hash:016x}\",\"runs\":[{}]}}",
        rayon::current_num_threads(),
        timings.join(","),
    );
}

fn run_cold_pipe(args: &[String]) {
    // End-to-end cold pipeline: parquet_read -> optional extract -> infer(avro=true) -> plan -> decode -> conform -> drop
    let path = &args[2];
    let col = &args[3];
    let mode = &args[4];
    let limit = flag_val(args, "--limit").map_or(usize::MAX, |s| s.parse().unwrap());
    let runs = flag_val(args, "--runs").map_or(1, |s| s.parse().unwrap());
    let sched_out = flag_val(args, "--sched");
    let alloc_out = flag_val(args, "--alloc");
    let emit_marks = args.iter().any(|a| a == "--emit-marks");
    let do_hash = args.iter().any(|a| a == "--hash");
    let purge_mode = if std::env::var("MIMALLOC_PURGE_DELAY").as_deref() == Ok("-1") { "off" } else { "default" };

    let infer_cfg = config_for(mode);
    let is_claims = mode.contains("claims");
    let invariants: Vec<(String, String)> = if is_claims {
        [("labels", "id"), ("property-labels", "property"), ("unit-labels", "unit")]
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    } else {
        vec![]
    };
    let prune: HashSet<String> = if is_claims {
        ["mainsnak__string", "value__string", "value", "error"].iter().map(|s| s.to_string()).collect()
    } else {
        HashSet::new()
    };
    let norm_cfg = NormaliseConfig {
        empty_as_null: true,
        coerce_string: false,
        map_encoding: MapEncoding::KeyValueEntries,
        wrap_root: infer_cfg.wrap_root.clone(),
    };

    let _ = pool();
    if emit_marks {
        use std::io::Write;
        let line = format!("\nDSTL_MARKS {}\n", dh::marks_spec());
        let mut err = std::io::stderr().lock();
        let _ = err.write_all(line.as_bytes());
        let _ = err.flush();
    }

    let mut timings = Vec::new();
    let mut rows_n = 0usize;
    let mut bytes_n = 0usize;
    let mut schema_hash = 0u64;
    let mut arr_hash = 0u64;

    for r in 0..runs {
        let is_last = r == runs - 1;
        if is_last {
            clear_alloc();
            if sched_out.is_some() {
                dh::start_sched();
            }
        }
        let (u0, s0, f0, _) = rusage();
        let t_all = Instant::now();
        let (rn, bn, sh, ah) = pool().install(|| {
            on_the_pool(|| {
                dh::mark_win_enter();
                let sa = dh::sched_active();

                let tp0 = if sa { dh::now_ns() } else { 0 };
                dh::mark_enter("parquet_read");
                let sc = wrap_alloc("parquet_read", || read_string_column_arrays(path, col).expect("read pq"));
                dh::mark_exit("parquet_read");
                let raw_rows: Vec<Option<&str>> = sc.rows().into_iter().take(limit).collect();
                let bytes_seen: usize = raw_rows.iter().flatten().map(|s| s.len()).sum();
                if sa { dh::record_stage_span("parquet_read", tp0, dh::now_ns(), bytes_seen as u64); }

                let te0 = if sa { dh::now_ns() } else { 0 };
                dh::mark_enter("extract");
                let slim_owned: Option<Extracted> = if !invariants.is_empty() {
                    Some(wrap_alloc("extract", || {
                        Extracted::from(extract_invariants_rows(&raw_rows, &invariants, Scan::Keyed).expect("extract"))
                    }))
                } else {
                    None
                };
                dh::mark_exit("extract");
                if sa { dh::record_stage_span("extract", te0, dh::now_ns(), bytes_seen as u64); }

                let slim_refs: Vec<Option<&str>> = match &slim_owned {
                    Some(e) => e.rows.iter().map(Option::as_deref).collect(),
                    None => raw_rows,
                };
                let rows_seen = slim_refs.len();
                let infer_slice: Vec<&str> = slim_refs.iter().flatten().copied().collect();

                // Infer Avro schema cold (emits rows/merge/write_schema/rewrite/materialise/reorder/avro stages!)
                let infer_res = infer_json_schema_from_strings(&infer_slice, infer_cfg.clone()).expect("cold infer ok");
                let sh = xxhash_rust::xxh64::xxh64(infer_res.schema.to_string().as_bytes(), 0);

                // Compile NormalisePlan & Arrow target from inferred Avro schema
                let mut pruned_schema = infer_res.schema.clone();
                prune_schema(&mut pruned_schema, &prune);
                let fields = avro_record_fields(&pruned_schema, false).expect("fields");
                let target = data_type_from_spec(&fields_to_polars_spec(&fields)).expect("target");
                let plan = NormalisePlan::new(&infer_res.schema, &norm_cfg, &prune);
                let arrow_plan = plan.to_arrow_strict(&fields).expect("strict plan");

                let batch_rows = rows_seen.div_ceil(rayon::current_num_threads() * 4).max(1);
                let td0 = if sa { dh::now_ns() } else { 0 };
                dh::mark_enter("decode");
                let decoded: Vec<_> = wrap_alloc("decode", || {
                    slim_refs
                        .par_chunks(batch_rows)
                        .enumerate()
                        .map(|(b, ch)| {
                            let tt0 = if sa { dh::now_ns() } else { 0 };
                            let out = arrow_plan.normalise(ch, b * batch_rows).expect("decode");
                            if sa {
                                let wb: u64 = ch.iter().flatten().map(|s| s.len() as u64).sum();
                                dh::record_task("decode", b as u32, tt0, dh::now_ns(), wb);
                            }
                            out
                        })
                        .collect()
                });
                dh::mark_exit("decode");
                if sa { dh::record_stage_span("decode", td0, dh::now_ns(), bytes_seen as u64); }
                drop(infer_slice);
                drop(slim_refs);

                let (arrays, pruned): (Vec<_>, Vec<_>) = decoded.into_iter().unzip();
                let tc0 = if sa { dh::now_ns() } else { 0 };
                dh::mark_enter("conform");
                let conformed: Vec<_> = wrap_alloc("conform", || {
                    arrays
                        .into_par_iter()
                        .enumerate()
                        .map(|(b, a)| {
                            let tt0 = if sa { dh::now_ns() } else { 0 };
                            let aref: ArrayRef = std::sync::Arc::new(a);
                            let c = conform(&aref, &target).expect("conform");
                            if sa {
                                dh::record_task("conform", b as u32, tt0, dh::now_ns(), c.len() as u64);
                            }
                            c
                        })
                        .collect()
                });
                dh::mark_exit("conform");
                if sa { dh::record_stage_span("conform", tc0, dh::now_ns(), bytes_seen as u64); }

                let mut ah = 0u64;
                if do_hash && is_last {
                    for c in &conformed {
                        ah = ah.rotate_left(13) ^ hash_array_tree(c.as_ref());
                    }
                }

                let tdr0 = if sa { dh::now_ns() } else { 0 };
                dh::mark_enter("drop");
                wrap_alloc("drop", || {
                    drop(conformed);
                    drop(pruned);
                    drop(slim_owned);
                    drop(sc);
                });
                dh::mark_exit("drop");
                if sa { dh::record_stage_span("drop", tdr0, dh::now_ns(), bytes_seen as u64); }

                dh::mark_win_exit();
                (rows_seen, bytes_seen, sh, ah)
            })
        });
        let wall = t_all.elapsed().as_secs_f64();
        let (u1, s1, f1, rss) = rusage();
        rows_n = rn;
        bytes_n = bn;
        schema_hash = sh;
        arr_hash = ah;
        if is_last {
            if let Some(sp) = &sched_out {
                dh::stop_and_write_sched(Path::new(sp), rayon::current_num_threads(), &[("cmd", "cold_pipe"), ("mode", mode)]);
            }
            if let Some(ap) = &alloc_out {
                save_alloc(Path::new(ap), u1 - u0, s1 - s0, f1 - f0, rss, purge_mode);
            }
        }
        timings.push(format!(
            "{{\"wall\":{wall:.6},\"user\":{:.6},\"sys\":{:.6},\"minflt\":{},\"maxrss_kb\":{rss}}}",
            u1 - u0, s1 - s0, f1 - f0
        ));
    }
    println!(
        "{{\"cmd\":\"cold_pipe\",\"mode\":\"{mode}\",\"rows\":{rows_n},\"bytes\":{bytes_n},\"threads\":{},\"schema_hash\":\"{schema_hash:016x}\",\"arrow_hash\":\"{arr_hash:016x}\",\"runs\":[{}]}}",
        rayon::current_num_threads(),
        timings.join(","),
    );
}

fn run_kernel(args: &[String]) {
    let path = &args[2];
    let col = &args[3];
    let limit = flag_val(args, "--limit").map_or(usize::MAX, |s| s.parse().unwrap());
    let out = flag_val(args, "--out").expect("--out DSTL required");
    let rows = load_rows(path, col, limit);
    let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
    let (tokens, checksum) = kernel_trace::trace_tape_and_decode(&refs, Path::new(&out));
    println!(
        "{{\"cmd\":\"kernel\",\"rows\":{},\"tokens\":{tokens},\"checksum\":\"{checksum:016x}\",\"out\":\"{out}\"}}",
        rows.len()
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--print-marks") => println!("{}", dh::marks_spec()),
        Some("infer") => run_infer(&args),
        Some("pipe") => run_pipe(&args),
        Some("cold_pipe") => run_cold_pipe(&args),
        Some("kernel") => run_kernel(&args),
        _ => {
            eprintln!("usage: distill_driver --print-marks | infer ... | pipe ... | cold_pipe ... | kernel ...");
            std::process::exit(2);
        }
    }
}
