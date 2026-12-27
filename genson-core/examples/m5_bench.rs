//! Experimental M5 streaming decoder benchmark, control ladder & parity harness.
//!
//! Subcommands:
//!   m5_bench slice    <in.parquet> <out.parquet> <n>
//!   m5_bench parity   <parquet|jsonl> <col> <avsc> [--limit N] [--wrap-root W] [--no-claims]
//!   m5_bench pipe     <parquet> <col> <variant> <avsc> [--limit N] [--runs R] [--hash]
//!   m5_bench decode   <parquet> <col> <variant> <avsc> [--limit N] [--runs R] [--hash]
//!   m5_bench ctor     <avsc> [--iters N] [--runs R]
//!   m5_bench fallback <parquet> <col> <avsc> --kind <pruned|dup_key|malformed|misfit> --rate <R> [--limit N] [--runs R]

use arrow::array::{Array, ArrayRef, RecordBatchReader, StructArray};
use arrow::datatypes::DataType;
use arrow::record_batch::RecordBatch;
use genson_core::conform::{conform, data_type_from_spec};
use genson_core::extract::{extract_invariants_rows, Extracted, Scan};
use genson_core::normalise::{
    bench_lex_noop_sink, bench_lex_vec_tape, prune_schema, MapEncoding, NormaliseConfig,
    NormalisePlan, PrunedValue,
};
use genson_core::parquet::{avro_record_fields, read_string_column_arrays};
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::arrow::ArrowWriter;
use rayon::prelude::*;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs::File;
use std::hint::black_box;
use std::io::BufRead;
use std::sync::{Arc, OnceLock};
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

#[inline(never)]
fn stage_ctor<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(feature = "alloc-stats")]
    return genson_core::phase::record_stage("stage_ctor", f);
    #[cfg(not(feature = "alloc-stats"))]
    f()
}

fn clear_alloc_stats() {
    #[cfg(feature = "alloc-stats")]
    genson_core::phase::take_stats();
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

fn flag_val<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

/// Mirror `cost_bench.rs`'s `fields_to_polars_spec` so `conform` target matches production.
fn fields_to_polars_spec(fields: &arrow::datatypes::Fields) -> Value {
    let entries: Vec<Value> = fields
        .iter()
        .map(|f| json!([f.name(), dt_to_spec(f.data_type())]))
        .collect();
    json!({"Struct": entries})
}

fn dt_to_spec(dt: &DataType) -> Value {
    match dt {
        DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View => json!("String"),
        DataType::Binary | DataType::LargeBinary => json!("Binary"),
        DataType::Int8 => json!("Int8"),
        DataType::Int16 => json!("Int16"),
        DataType::Int32 => json!("Int32"),
        DataType::Int64 => json!("Int64"),
        DataType::UInt8 => json!("UInt8"),
        DataType::UInt16 => json!("UInt16"),
        DataType::UInt32 => json!("UInt32"),
        DataType::UInt64 => json!("UInt64"),
        DataType::Float32 => json!("Float32"),
        DataType::Float64 => json!("Float64"),
        DataType::Boolean => json!("Boolean"),
        DataType::Null => json!("Null"),
        DataType::Struct(fs) => fields_to_polars_spec(fs),
        DataType::List(f) | DataType::LargeList(f) => json!({"List": dt_to_spec(f.data_type())}),
        DataType::Map(f, _) => json!({"List": dt_to_spec(f.data_type())}),
        other => panic!("unsupported Arrow DataType in spec: {other:?}"),
    }
}

/// Deterministic content hash across Arrow buffers and schema (using xxh64).
fn hash_arrays(arrays: &[StructArray]) -> String {
    use xxhash_rust::xxh64::Xxh64;
    fn hash_array(h: &mut Xxh64, a: &dyn Array) {
        h.update(format!("{:?}", a.data_type()).as_bytes());
        h.update(&(a.len() as u64).to_le_bytes());
        h.update(&(a.null_count() as u64).to_le_bytes());
        let data = a.to_data();
        if let Some(nulls) = data.nulls() {
            for i in 0..data.len() {
                h.update(&[u8::from(nulls.is_valid(i))]);
            }
        }
        for buf in data.buffers() {
            h.update(&(buf.len() as u64).to_le_bytes());
            h.update(buf.as_slice());
        }
        for child in data.child_data() {
            let ca = arrow::array::make_array(child.clone());
            hash_array(h, ca.as_ref());
        }
    }
    let mut h = Xxh64::new(0);
    for a in arrays {
        hash_array(&mut h, a);
    }
    format!("{:016x}", h.digest())
}

fn claims_invariants() -> Vec<(String, String)> {
    [
        ("labels", "id"),
        ("property-labels", "property"),
        ("unit-labels", "unit"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect()
}

fn claims_prune() -> HashSet<String> {
    ["mainsnak__string", "value__string", "value", "error"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn load_opt_rows(path: &str, col: &str, limit: usize) -> (Option<genson_core::parquet::StringColumn>, Vec<String>, usize) {
    if path.ends_with(".parquet") {
        let sc = read_string_column_arrays(path, col).expect("read parquet");
        let n = sc.len().min(limit);
        (Some(sc), Vec::new(), n)
    } else {
        let file = std::io::BufReader::new(File::open(path).expect("open jsonl"));
        let rows: Vec<String> = file
            .lines()
            .take(limit)
            .map(|l| l.expect("line"))
            .filter(|l| !l.trim().is_empty())
            .collect();
        let n = rows.len();
        (None, rows, n)
    }
}

fn run_slice(args: &[String]) {
    let in_path = &args[2];
    let out_path = &args[3];
    let n: usize = args[4].parse().expect("n");
    let file = File::open(in_path).expect("open input parquet");
    let reader = ParquetRecordBatchReaderBuilder::try_new(file)
        .expect("builder")
        .build()
        .expect("reader");
    let schema = reader.schema();
    let out_file = File::create(out_path).expect("create output parquet");
    let mut writer = ArrowWriter::try_new(out_file, schema, None).expect("writer");
    let mut written = 0usize;
    for batch in reader {
        if written >= n {
            break;
        }
        let b = batch.expect("batch");
        let take = b.num_rows().min(n - written);
        let sliced: RecordBatch = if take == b.num_rows() {
            b
        } else {
            b.slice(0, take)
        };
        writer.write(&sliced).expect("write batch");
        written += take;
    }
    writer.close().expect("close writer");
    let sc = read_string_column_arrays(out_path, "claims").expect("verify claims");
    let bytes: usize = sc.rows().into_iter().flatten().map(str::len).sum();
    println!("{{\"cmd\":\"slice\",\"out\":\"{out_path}\",\"rows\":{written},\"claims_bytes\":{bytes}}}");
}

fn decode_batches(
    variant: &str,
    slim_refs: &[Option<&str>],
    batch_rows: usize,
    arrow_plan: Option<&genson_core::normalise::ArrowPlan<'_>>,
    stream_plan: Option<&genson_core::normalise::StreamPlan<'_>>,
) -> (Vec<StructArray>, Vec<Vec<PrunedValue>>, usize, u64) {
    match variant {
        "lex_noop_sink" => {
            let toks: u64 = slim_refs
                .par_chunks(batch_rows)
                .map(bench_lex_noop_sink)
                .sum();
            (Vec::new(), Vec::new(), 0, black_box(toks))
        }
        "lex_vec_tape" => {
            let toks: u64 = slim_refs
                .par_chunks(batch_rows)
                .map(bench_lex_vec_tape)
                .sum();
            (Vec::new(), Vec::new(), 0, black_box(toks))
        }
        "stream_schema_noop_builder" => {
            let sp = stream_plan.expect("stream plan");
            let acc: u64 = slim_refs
                .par_chunks(batch_rows)
                .map(|chunk| sp.normalise_noop(chunk).expect("noop ok"))
                .sum();
            (Vec::new(), Vec::new(), 0, black_box(acc))
        }
        "stock_strict" | "stock_nonstrict" => {
            let ap = arrow_plan.expect("arrow plan");
            let out: Vec<(StructArray, Vec<PrunedValue>)> = slim_refs
                .par_chunks(batch_rows)
                .enumerate()
                .map(|(b, chunk)| ap.normalise(chunk, b * batch_rows).expect("stock ok"))
                .collect();
            let (arrs, pr): (Vec<_>, Vec<_>) = out.into_iter().unzip();
            (arrs, pr, 0, 0)
        }
        "m5_stream_strict_reparse" => {
            let sp = stream_plan.expect("stream plan");
            let out: Vec<_> = slim_refs
                .par_chunks(batch_rows)
                .enumerate()
                .map(|(b, chunk)| {
                    let (res, st) = sp.normalise_reparse(chunk, b * batch_rows);
                    (res.expect("reparse ok"), usize::from(st.fell_back))
                })
                .collect();
            let mut fb = 0usize;
            let mut arrs = Vec::with_capacity(out.len());
            let mut pr = Vec::with_capacity(out.len());
            for ((a, p), f) in out {
                arrs.push(a);
                pr.push(p);
                fb += f;
            }
            (arrs, pr, fb, 0)
        }
        "m5_stream_strict" | "m5_stream_nonstrict" => {
            let sp = stream_plan.expect("stream plan");
            let out: Vec<_> = slim_refs
                .par_chunks(batch_rows)
                .enumerate()
                .map(|(b, chunk)| {
                    let (res, st) = sp.normalise_with_stats(chunk, b * batch_rows);
                    (res.expect("stream ok"), usize::from(st.fell_back))
                })
                .collect();
            let mut fb = 0usize;
            let mut arrs = Vec::with_capacity(out.len());
            let mut pr = Vec::with_capacity(out.len());
            for ((a, p), f) in out {
                arrs.push(a);
                pr.push(p);
                fb += f;
            }
            (arrs, pr, fb, 0)
        }
        other => panic!("unknown variant: {other}"),
    }
}

fn compile_for_variant<'a>(
    variant: &str,
    plan: &'a NormalisePlan<'a>,
    fields: &'a arrow::datatypes::Fields,
) -> (
    Option<genson_core::normalise::ArrowPlan<'a>>,
    Option<genson_core::normalise::StreamPlan<'a>>,
) {
    match variant {
        "stock_strict" => (Some(plan.to_arrow_strict(fields).expect("stock strict")), None),
        "stock_nonstrict" => (Some(plan.to_arrow(fields).expect("stock nonstrict")), None),
        "m5_stream_strict" | "m5_stream_strict_reparse" | "stream_schema_noop_builder" => {
            (None, Some(plan.to_arrow_stream_strict(fields).expect("stream strict")))
        }
        "m5_stream_nonstrict" => (None, Some(plan.to_arrow_stream(fields).expect("stream nonstrict"))),
        "lex_noop_sink" | "lex_vec_tape" => (None, None),
        other => panic!("unknown variant: {other}"),
    }
}

fn run_pipe(args: &[String]) {
    let path = &args[2];
    let col = &args[3];
    let variant = &args[4];
    let avsc_path = &args[5];
    let limit = flag_val(args, "--limit").map_or(usize::MAX, |s| s.parse().unwrap());
    let runs = flag_val(args, "--runs").map_or(1, |s| s.parse().unwrap());
    let want_hash = has_flag(args, "--hash");

    let known: Value =
        serde_json::from_str(&std::fs::read_to_string(avsc_path).expect("read avsc"))
            .expect("parse avsc");
    let invariants = claims_invariants();
    let prune = claims_prune();
    let norm_cfg = NormaliseConfig {
        empty_as_null: true,
        coerce_string: false,
        map_encoding: MapEncoding::KeyValueEntries,
        wrap_root: Some("claims".to_string()),
    };
    let mut pruned_schema = known.clone();
    prune_schema(&mut pruned_schema, &prune);
    let fields = avro_record_fields(&pruned_schema, false).expect("fields");
    let spec_val = fields_to_polars_spec(&fields);
    let target = data_type_from_spec(&spec_val).expect("target");
    let plan = NormalisePlan::new(&known, &norm_cfg, &prune);

    let _ = pool();
    clear_alloc_stats();
    let mut timings = Vec::new();
    let mut n_rows = 0usize;
    let mut total_bytes = 0usize;
    let mut last_hash = String::new();
    let mut last_fb = 0usize;

    for _ in 0..runs {
        let s0 = rusage();
        let t_all = Instant::now();
        let (pq_w, ex_w, dec_w, dec_u, dec_s, dec_flt, conf_w, rows_seen, bytes_seen, fb, h) =
            measured(|| {
                let t0 = Instant::now();
                let sc = stage_parquet_read(|| read_string_column_arrays(path, col).expect("pq"));
                let pq_w = t0.elapsed().as_secs_f64();

                let raw_rows: Vec<Option<&str>> = sc.rows().into_iter().take(limit).collect();
                let rows_seen = raw_rows.len();
                let bytes_seen: usize = raw_rows.iter().flatten().map(|s| s.len()).sum();

                let t1 = Instant::now();
                let slim_owned: Extracted = stage_extract(|| {
                    let e = extract_invariants_rows(&raw_rows, &invariants, Scan::Keyed)
                        .expect("extract");
                    Extracted::from(e)
                });
                let ex_w = t1.elapsed().as_secs_f64();

                let slim_refs: Vec<Option<&str>> =
                    slim_owned.rows.iter().map(Option::as_deref).collect();
                let batch_rows = slim_refs
                    .len()
                    .div_ceil(rayon::current_num_threads() * 4)
                    .max(1);

                // Compile plan inside decode stage so constructor cost is included honestly.
                let sd0 = rusage();
                let t2 = Instant::now();
                let (arrays, fb) = stage_decode(|| {
                    let (ap, sp) = compile_for_variant(variant, &plan, &fields);
                    match (ap, sp) {
                        (Some(ap), None) => {
                            let arrs: Vec<StructArray> = slim_refs
                                .par_chunks(batch_rows)
                                .enumerate()
                                .map(|(b, chunk)| ap.normalise(chunk, b * batch_rows).expect("ok").0)
                                .collect();
                            (arrs, 0usize)
                        }
                        (None, Some(sp)) => {
                            let reparse = variant == "m5_stream_strict_reparse";
                            let out: Vec<_> = slim_refs
                                .par_chunks(batch_rows)
                                .enumerate()
                                .map(|(b, chunk)| {
                                    let (res, st) = if reparse {
                                        sp.normalise_reparse(chunk, b * batch_rows)
                                    } else {
                                        sp.normalise_with_stats(chunk, b * batch_rows)
                                    };
                                    (res.expect("ok").0, usize::from(st.fell_back))
                                })
                                .collect();
                            let mut fb = 0usize;
                            let mut arrs = Vec::with_capacity(out.len());
                            for (a, f) in out {
                                arrs.push(a);
                                fb += f;
                            }
                            (arrs, fb)
                        }
                        _ => unreachable!(),
                    }
                });
                let dec_w = t2.elapsed().as_secs_f64();
                let sd1 = rusage();

                let t3 = Instant::now();
                let conformed: Vec<StructArray> = stage_conform(|| {
                    arrays
                        .into_par_iter()
                        .map(|a| {
                            let aref: ArrayRef = Arc::new(a);
                            let c = conform(&aref, &target).expect("conform ok");
                            c.as_any().downcast_ref::<StructArray>().unwrap().clone()
                        })
                        .collect()
                });
                let conf_w = t3.elapsed().as_secs_f64();

                let h = if want_hash {
                    hash_arrays(&conformed)
                } else {
                    String::new()
                };
                drop(conformed);
                drop(slim_owned);
                drop(sc);
                (
                    pq_w,
                    ex_w,
                    dec_w,
                    sd1.user - sd0.user,
                    sd1.sys - sd0.sys,
                    sd1.minflt - sd0.minflt,
                    conf_w,
                    rows_seen,
                    bytes_seen,
                    fb,
                    h,
                )
            });

        let wall = t_all.elapsed().as_secs_f64();
        let s1 = rusage();
        n_rows = rows_seen;
        total_bytes = bytes_seen;
        last_fb = fb;
        if want_hash {
            last_hash = h;
        }
        timings.push(format!(
            "{{\"wall\":{wall:.6},\"pq_read\":{pq_w:.6},\"extract\":{ex_w:.6},\"decode_wall\":{dec_w:.6},\"decode_user\":{dec_u:.6},\"decode_sys\":{dec_s:.6},\"decode_minflt\":{dec_flt},\"conform\":{conf_w:.6},\"user\":{:.6},\"sys\":{:.6},\"minflt\":{},\"maxrss_kb\":{}}}",
            s1.user - s0.user,
            s1.sys - s0.sys,
            s1.minflt - s0.minflt,
            s1.maxrss_kb
        ));
    }
    let hash_field = if want_hash {
        format!(",\"arrow_hash\":\"{last_hash}\"")
    } else {
        String::new()
    };
    println!(
        "{{\"cmd\":\"pipe\",\"variant\":\"{variant}\",\"rows\":{n_rows},\"bytes\":{total_bytes},\"threads\":{},\"fallback_batches\":{last_fb}{hash_field},\"runs\":[{}]{}}}",
        rayon::current_num_threads(),
        timings.join(","),
        take_alloc_json_field(runs),
    );
}

fn run_decode(args: &[String]) {
    let path = &args[2];
    let col = &args[3];
    let variant = &args[4];
    let avsc_path = &args[5];
    let limit = flag_val(args, "--limit").map_or(usize::MAX, |s| s.parse().unwrap());
    let runs = flag_val(args, "--runs").map_or(1, |s| s.parse().unwrap());
    let want_hash = has_flag(args, "--hash");

    let known: Value =
        serde_json::from_str(&std::fs::read_to_string(avsc_path).expect("read avsc"))
            .expect("parse avsc");
    let invariants = claims_invariants();
    let prune = claims_prune();
    let norm_cfg = NormaliseConfig {
        empty_as_null: true,
        coerce_string: false,
        map_encoding: MapEncoding::KeyValueEntries,
        wrap_root: Some("claims".to_string()),
    };
    let mut pruned_schema = known.clone();
    prune_schema(&mut pruned_schema, &prune);
    let fields = avro_record_fields(&pruned_schema, false).expect("fields");
    let plan = NormalisePlan::new(&known, &norm_cfg, &prune);

    // Pre-read and pre-extract ONCE outside measurement
    let sc = read_string_column_arrays(path, col).expect("read pq");
    let raw_rows: Vec<Option<&str>> = sc.rows().into_iter().take(limit).collect();
    let n_rows = raw_rows.len();
    let total_bytes: usize = raw_rows.iter().flatten().map(|s| s.len()).sum();
    let slim_owned = Extracted::from(
        extract_invariants_rows(&raw_rows, &invariants, Scan::Keyed).expect("extract"),
    );
    drop(raw_rows);
    drop(sc);
    let slim_refs: Vec<Option<&str>> = slim_owned.rows.iter().map(Option::as_deref).collect();

    let (ap, sp) = compile_for_variant(variant, &plan, &fields);

    let _ = pool();
    let batch_rows = slim_refs
        .len()
        .div_ceil(rayon::current_num_threads() * 4)
        .max(1);
    clear_alloc_stats();
    let mut timings = Vec::new();
    let mut last_fb = 0usize;
    let mut last_hash = String::new();
    let mut last_acc = 0u64;

    for _ in 0..runs {
        let s0 = rusage();
        let t0 = Instant::now();
        let (arrs, fb, acc) = measured(|| {
            stage_decode(|| {
                let (arrs, _pr, fb, acc) =
                    decode_batches(variant, &slim_refs, batch_rows, ap.as_ref(), sp.as_ref());
                (arrs, fb, acc)
            })
        });
        let wall = t0.elapsed().as_secs_f64();
        let s1 = rusage();
        last_fb = fb;
        last_acc = acc;
        if want_hash && !arrs.is_empty() {
            last_hash = hash_arrays(&arrs);
        }
        let out_len: usize = arrs.iter().map(Array::len).sum();
        drop(arrs);
        timings.push(format!(
            "{{\"wall\":{wall:.6},\"user\":{:.6},\"sys\":{:.6},\"minflt\":{},\"maxrss_kb\":{},\"out\":{out_len}}}",
            s1.user - s0.user,
            s1.sys - s0.sys,
            s1.minflt - s0.minflt,
            s1.maxrss_kb
        ));
    }
    let hash_field = if want_hash && !last_hash.is_empty() {
        format!(",\"arrow_hash\":\"{last_hash}\"")
    } else {
        String::new()
    };
    println!(
        "{{\"cmd\":\"decode\",\"variant\":\"{variant}\",\"rows\":{n_rows},\"bytes\":{total_bytes},\"threads\":{},\"fallback_batches\":{last_fb},\"acc\":{last_acc}{hash_field},\"runs\":[{}]{}}}",
        rayon::current_num_threads(),
        timings.join(","),
        take_alloc_json_field(runs),
    );
}

fn run_parity(args: &[String]) {
    let path = &args[2];
    let col = &args[3];
    let avsc_path = &args[4];
    let limit = flag_val(args, "--limit").map_or(usize::MAX, |s| s.parse().unwrap());
    let wrap_root = flag_val(args, "--wrap-root")
        .map(str::to_string)
        .unwrap_or_else(|| col.clone());
    let is_claims = !has_flag(args, "--no-claims");

    let known: Value =
        serde_json::from_str(&std::fs::read_to_string(avsc_path).expect("read avsc"))
            .expect("parse avsc");
    let invariants = if is_claims {
        claims_invariants()
    } else {
        Vec::new()
    };
    let prune = if is_claims {
        claims_prune()
    } else {
        HashSet::new()
    };
    let norm_cfg = NormaliseConfig {
        empty_as_null: true,
        coerce_string: false,
        map_encoding: MapEncoding::KeyValueEntries,
        wrap_root: Some(wrap_root),
    };
    let mut pruned_schema = known.clone();
    prune_schema(&mut pruned_schema, &prune);
    let fields = avro_record_fields(&pruned_schema, false).expect("fields");
    let spec_val = fields_to_polars_spec(&fields);
    let target = data_type_from_spec(&spec_val).expect("target");
    let plan = NormalisePlan::new(&known, &norm_cfg, &prune);

    let (sc, owned, _) = load_opt_rows(path, col, limit);
    let raw_rows: Vec<Option<&str>> = match &sc {
        Some(sc) => sc.rows().into_iter().take(limit).collect(),
        None => owned.iter().map(|s| Some(s.as_str())).collect(),
    };
    let n_rows = raw_rows.len();
    let total_bytes: usize = raw_rows.iter().flatten().map(|s| s.len()).sum();
    let slim_owned: Option<Extracted> = if !invariants.is_empty() {
        Some(Extracted::from(
            extract_invariants_rows(&raw_rows, &invariants, Scan::Keyed).expect("extract"),
        ))
    } else {
        None
    };
    let slim_refs: Vec<Option<&str>> = match &slim_owned {
        Some(e) => e.rows.iter().map(Option::as_deref).collect(),
        None => raw_rows,
    };
    let batch_rows = slim_refs
        .len()
        .div_ceil(rayon::current_num_threads() * 4)
        .max(1);

    let ap_s = plan.to_arrow_strict(&fields).expect("stock strict");
    let ap_l = plan.to_arrow(&fields).expect("stock loose");
    let sp_s = plan.to_arrow_stream_strict(&fields).expect("stream strict");
    let sp_l = plan.to_arrow_stream(&fields).expect("stream loose");

    let mut fb_strict = 0usize;
    let mut fb_loose = 0usize;
    let mut pruned_total = 0usize;
    let mut pre_arrs_s = Vec::new();
    let mut post_arrs_s = Vec::new();
    let mut nonstrict_arrs = Vec::new();
    for (b, chunk) in slim_refs.chunks(batch_rows).enumerate() {
        let off = b * batch_rows;
        // Strict parity
        let st_s = ap_s.normalise(chunk, off);
        let (m5_s, stats_s) = sp_s.normalise_with_stats(chunk, off);
        let (m5_rp, _) = sp_s.normalise_reparse(chunk, off);
        assert_eq!(m5_s, st_s, "strict mismatch in batch {b}");
        assert_eq!(m5_rp, st_s, "reparse mismatch in batch {b}");
        fb_strict += usize::from(stats_s.fell_back);
        if let Some((a, p)) = m5_s {
            pruned_total += p.len();
            let aref: ArrayRef = Arc::new(a.clone());
            let c = conform(&aref, &target).expect("conform");
            let cs = c.as_any().downcast_ref::<StructArray>().unwrap().clone();
            pre_arrs_s.push(a);
            post_arrs_s.push(cs);
        }
        // Non-strict parity
        let st_l = ap_l.normalise(chunk, off);
        let (m5_l, stats_l) = sp_l.normalise_with_stats(chunk, off);
        assert_eq!(m5_l, st_l, "nonstrict mismatch in batch {b}");
        fb_loose += usize::from(stats_l.fell_back);
        if let Some((a, _)) = m5_l {
            nonstrict_arrs.push(a);
        }
    }

    let pre_hash = hash_arrays(&pre_arrs_s);
    let post_hash = hash_arrays(&post_arrs_s);
    let nonstrict_hash = hash_arrays(&nonstrict_arrs);
    let strict_ok = pre_arrs_s.len() == slim_refs.chunks(batch_rows).len();
    println!(
        "{{\"cmd\":\"parity\",\"path\":\"{path}\",\"col\":\"{col}\",\"rows\":{n_rows},\"bytes\":{total_bytes},\"strict_all_fit\":{strict_ok},\"fallback_strict\":{fb_strict},\"fallback_nonstrict\":{fb_loose},\"pruned_total\":{pruned_total},\"pre_conform_hash\":\"{pre_hash}\",\"post_conform_hash\":\"{post_hash}\",\"nonstrict_hash\":\"{nonstrict_hash}\",\"exact_match\":true}}"
    );
}

fn run_ctor(args: &[String]) {
    let avsc_path = &args[2];
    let iters = flag_val(args, "--iters").map_or(1000, |s| s.parse().unwrap());
    let runs = flag_val(args, "--runs").map_or(1, |s| s.parse().unwrap());
    let known: Value =
        serde_json::from_str(&std::fs::read_to_string(avsc_path).expect("read avsc"))
            .expect("parse avsc");
    let prune = claims_prune();
    let norm_cfg = NormaliseConfig {
        empty_as_null: true,
        coerce_string: false,
        map_encoding: MapEncoding::KeyValueEntries,
        wrap_root: Some("claims".to_string()),
    };
    let mut pruned_schema = known.clone();
    prune_schema(&mut pruned_schema, &prune);
    let fields = avro_record_fields(&pruned_schema, false).expect("fields");
    let plan = NormalisePlan::new(&known, &norm_cfg, &prune);
    let variant = flag_val(args, "--variant").unwrap_or("both");

    let _ = pool();
    clear_alloc_stats();
    let mut out_runs = Vec::new();
    for _ in 0..runs {
        let s0 = rusage();
        let t0 = Instant::now();
        let count: usize = measured(|| {
            stage_ctor(|| {
                let mut acc = 0usize;
                for _ in 0..iters {
                    if variant == "stock" || variant == "both" {
                        let p = plan.to_arrow_strict(&fields).expect("stock ctor");
                        acc += black_box(&p as *const _ as usize) & 1;
                    }
                    if variant == "m5" || variant == "both" {
                        let p = plan.to_arrow_stream_strict(&fields).expect("m5 ctor");
                        acc += black_box(&p as *const _ as usize) & 1;
                    }
                }
                acc
            })
        });
        let wall = t0.elapsed().as_secs_f64();
        let s1 = rusage();
        out_runs.push(format!(
            "{{\"wall\":{wall:.6},\"user\":{:.6},\"sys\":{:.6},\"out\":{count}}}",
            s1.user - s0.user,
            s1.sys - s0.sys
        ));
    }
    println!(
        "{{\"cmd\":\"ctor\",\"variant\":\"{variant}\",\"iters\":{iters},\"runs\":[{}]{}}}",
        out_runs.join(","),
        take_alloc_json_field(runs),
    );
}

fn inject_perturbation(row: &str, kind: &str) -> String {
    match kind {
        "pruned" => {
            if let Some(pos) = row.find("\"snaktype\":\"") {
                let mut out = String::with_capacity(row.len() + 20);
                out.push_str(&row[..pos]);
                out.push_str("\"error\":\"injected\",");
                out.push_str(&row[pos..]);
                return out;
            }
            row.to_string()
        }
        "dup_key" => {
            if let Some(pos) = row.find("\"snaktype\":\"value\"") {
                let mut out = String::with_capacity(row.len() + 20);
                out.push_str(&row[..pos]);
                out.push_str("\"snaktype\":\"value\",");
                out.push_str(&row[pos..]);
                return out;
            }
            row.to_string()
        }
        "malformed" => {
            let cut = row.len().saturating_sub(5);
            row[..cut].to_string()
        }
        "misfit" => {
            if let Some(pos) = row.find("\"snaktype\":\"") {
                let mut out = String::with_capacity(row.len() + 24);
                out.push_str(&row[..pos]);
                out.push_str("\"unknown_m5_field\":1,");
                out.push_str(&row[pos..]);
                return out;
            }
            row.to_string()
        }
        other => panic!("unknown perturbation kind: {other}"),
    }
}

fn add_pruned_error_field(schema: &mut Value) {
    if let Some(fields) = schema
        .get_mut("fields")
        .and_then(Value::as_array_mut)
    {
        for f in fields {
            if f.get("name").and_then(Value::as_str) == Some("claims") {
                if let Some(item_fields) = f
                    .get_mut("type")
                    .and_then(|t| t.get_mut("values"))
                    .and_then(|v| v.get_mut("items"))
                    .and_then(|i| i.get_mut("fields"))
                    .and_then(Value::as_array_mut)
                {
                    for imf in item_fields {
                        if imf.get("name").and_then(Value::as_str) == Some("mainsnak") {
                            if let Some(ms_fields) = imf
                                .get_mut("type")
                                .and_then(|t| t.get_mut("fields"))
                                .and_then(Value::as_array_mut)
                            {
                                let exists = ms_fields
                                    .iter()
                                    .any(|x| x.get("name").and_then(Value::as_str) == Some("error"));
                                if !exists {
                                    ms_fields.push(json!({
                                        "name": "error",
                                        "type": ["null", "string"],
                                        "default": null
                                    }));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn run_fallback(args: &[String]) {
    let path = &args[2];
    let col = &args[3];
    let avsc_path = &args[4];
    let kind = flag_val(args, "--kind").expect("--kind");
    let rate: f64 = flag_val(args, "--rate").expect("--rate").parse().unwrap();
    let limit = flag_val(args, "--limit").map_or(usize::MAX, |s| s.parse().unwrap());
    let runs = flag_val(args, "--runs").map_or(4, |s| s.parse().unwrap());
    let batch_mode = has_flag(args, "--batch-mode");
    let batch_rows_opt: Option<usize> = flag_val(args, "--batch-rows").map(|s| s.parse().unwrap());
    let pos = flag_val(args, "--pos").unwrap_or("last");
    assert!(pos == "first" || pos == "last", "--pos must be first or last");

    let mut known: Value =
        serde_json::from_str(&std::fs::read_to_string(avsc_path).expect("read avsc"))
            .expect("parse avsc");
    if kind == "pruned" {
        add_pruned_error_field(&mut known);
    }
    let invariants = claims_invariants();
    let prune = claims_prune();
    let norm_cfg = NormaliseConfig {
        empty_as_null: true,
        coerce_string: false,
        map_encoding: MapEncoding::KeyValueEntries,
        wrap_root: Some("claims".to_string()),
    };
    let mut pruned_schema = known.clone();
    prune_schema(&mut pruned_schema, &prune);
    let fields = avro_record_fields(&pruned_schema, false).expect("fields");
    let plan = NormalisePlan::new(&known, &norm_cfg, &prune);
    let ap_s = plan.to_arrow_strict(&fields).expect("stock strict");
    let sp_s = plan.to_arrow_stream_strict(&fields).expect("stream strict");

    let sc = read_string_column_arrays(path, col).expect("read pq");
    let raw_rows: Vec<Option<&str>> = sc.rows().into_iter().take(limit).collect();
    let slim_owned = Extracted::from(
        extract_invariants_rows(&raw_rows, &invariants, Scan::Keyed).expect("extract"),
    );
    drop(raw_rows);
    drop(sc);

    let n_rows = slim_owned.rows.len();
    let batch_rows = batch_rows_opt
        .unwrap_or_else(|| n_rows.div_ceil(rayon::current_num_threads() * 4).max(1))
        .max(1);
    let step = (1.0 / rate).round().max(1.0) as usize;
    let mut perturbed: Vec<Option<String>> = Vec::with_capacity(n_rows);
    let mut injected = 0usize;
    if batch_mode {
        for (b, chunk) in slim_owned.rows.chunks(batch_rows).enumerate() {
            let want_perturb = b % step == 0;
            let mut batch_out: Vec<Option<String>> = chunk
                .iter()
                .map(|r| r.as_deref().map(str::to_string))
                .collect();
            if want_perturb {
                if pos == "first" {
                    for slot in &mut batch_out {
                        if let Some(s) = slot.as_deref() {
                            let p = inject_perturbation(s, kind);
                            if p != s {
                                *slot = Some(p);
                                injected += 1;
                                break;
                            }
                        }
                    }
                } else {
                    for slot in batch_out.iter_mut().rev() {
                        if let Some(s) = slot.as_deref() {
                            let p = inject_perturbation(s, kind);
                            if p != s {
                                *slot = Some(p);
                                injected += 1;
                                break;
                            }
                        }
                    }
                }
            }
            perturbed.extend(batch_out);
        }
    } else {
        for (i, r) in slim_owned.rows.iter().enumerate() {
            if let Some(s) = r.as_deref() {
                if i % step == step - 1 {
                    let p = inject_perturbation(s, kind);
                    if p != s {
                        injected += 1;
                    }
                    perturbed.push(Some(p));
                } else {
                    perturbed.push(Some(s.to_string()));
                }
            } else {
                perturbed.push(None);
            }
        }
    }
    drop(slim_owned);
    let refs: Vec<Option<&str>> = perturbed.iter().map(Option::as_deref).collect();

    // Verify 100% parity first
    let mut fallback_batches = 0usize;
    let mut total_batches = 0usize;
    let mut pruned_total = 0usize;
    for (b, chunk) in refs.chunks(batch_rows).enumerate() {
        total_batches += 1;
        let off = b * batch_rows;
        let st = ap_s.normalise(chunk, off);
        let (m5, stats) = sp_s.normalise_with_stats(chunk, off);
        assert_eq!(m5, st, "fallback parity mismatch kind={kind} batch={b}");
        if let Some((_, p)) = &m5 {
            pruned_total += p.len();
        }
        if stats.fell_back {
            fallback_batches += 1;
        }
    }

    let _ = pool();
    let measure_variant = |is_m5: bool| -> Vec<String> {
        let mut v = Vec::new();
        for _ in 0..runs {
            let s0 = rusage();
            let t0 = Instant::now();
            let ok_cnt: usize = measured(|| {
                refs.par_chunks(batch_rows)
                    .enumerate()
                    .map(|(b, chunk)| {
                        let off = b * batch_rows;
                        let r = if is_m5 {
                            sp_s.normalise(chunk, off)
                        } else {
                            ap_s.normalise(chunk, off)
                        };
                        usize::from(r.is_some())
                    })
                    .sum()
            });
            let wall = t0.elapsed().as_secs_f64();
            let s1 = rusage();
            v.push(format!(
                "{{\"wall\":{wall:.6},\"user\":{:.6},\"sys\":{:.6},\"ok_batches\":{ok_cnt}}}",
                s1.user - s0.user,
                s1.sys - s0.sys
            ));
        }
        v
    };
    let stock_runs = measure_variant(false);
    let m5_runs = measure_variant(true);
    println!(
        "{{\"cmd\":\"fallback\",\"kind\":\"{kind}\",\"rate\":{rate},\"batch_mode\":{batch_mode},\"pos\":\"{pos}\",\"batch_rows\":{batch_rows},\"rows\":{},\"injected\":{injected},\"total_batches\":{total_batches},\"fallback_batches\":{fallback_batches},\"pruned_total\":{pruned_total},\"exact_match\":true,\"stock\":[{}],\"m5\":[{}]}}",
        refs.len(),
        stock_runs.join(","),
        m5_runs.join(",")
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("slice") => run_slice(&args),
        Some("parity") => run_parity(&args),
        Some("pipe") => run_pipe(&args),
        Some("decode") => run_decode(&args),
        Some("ctor") => run_ctor(&args),
        Some("fallback") => run_fallback(&args),
        _ => {
            eprintln!("usage: m5_bench <slice|parity|pipe|decode|ctor|fallback> ...");
            std::process::exit(2);
        }
    }
}
