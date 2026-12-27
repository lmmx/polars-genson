//! Identical-input crossover benchmark harness for M1 proof-to-implementation experiment.
//!
//! Usage:
//!   m1_crossover_bench --workload <name> --mode <infer|cold_pipe> [--runs R] [--policy strict|allow_empty] [--json]
//!
//! NEVER build timing or Callgrind binaries with `cost-counters` or `alloc-stats`.

#![allow(unexpected_cfgs)]

use genson_core::conform::conform;
use genson_core::normalise::{
    normalise_values, prune_schema, MapEncoding, NormaliseConfig, NormalisePlan,
};
use genson_core::parquet::{
    avro_record_fields, read_string_column_arrays, values_to_struct_array,
};
use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig};
use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::Instant;
use xxhash_rust::xxh64::xxh64;

const DATA_ROOT: &str = "/tmp/m1-crossover-data";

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
    maxrss_kb: i64,
}

fn rusage() -> ProcStat {
    let mut r: Rusage = unsafe { std::mem::zeroed() };
    unsafe { getrusage(0, &mut r) };
    let t = |tv: [i64; 2]| tv[0] as f64 + tv[1] as f64 / 1e6;
    ProcStat {
        user: t(r.ru_utime),
        sys: t(r.ru_stime),
        maxrss_kb: r.ru_maxrss,
    }
}

fn pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| rayon::ThreadPoolBuilder::new().build().expect("rayon pool"))
}

/// Never inlined so Callgrind `--toggle-collect='*m1_crossover_bench*measured*'`
/// isolates measured inference / cold_pipe work cleanly.
#[inline(never)]
fn measured<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    #[inline(never)]
    fn on_the_pool<R>(f: impl FnOnce() -> R) -> R {
        f()
    }
    pool().install(|| on_the_pool(f))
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

#[cfg(feature = "cost-counters")]
fn reset_counters() {
    genson_core::cost_counters::reset();
}
#[cfg(not(feature = "cost-counters"))]
fn reset_counters() {}

#[cfg(feature = "cost-counters")]
fn counters_json_field() -> String {
    format!(",\"counters\":{}", genson_core::cost_counters::snapshot_json())
}
#[cfg(not(feature = "cost-counters"))]
fn counters_json_field() -> String {
    String::new()
}

#[cfg(feature = "alloc-stats")]
fn clear_alloc_stats() {
    let _ = genson_core::phase::take_stats();
}
#[cfg(not(feature = "alloc-stats"))]
fn clear_alloc_stats() {}

#[cfg(feature = "alloc-stats")]
fn allocs_json_field() -> String {
    let stats = genson_core::phase::take_stats();
    let total_allocs: u64 = stats.iter().map(|s| s.allocations).sum();
    let total_bytes: u64 = stats.iter().map(|s| s.bytes).sum();
    let max_peak: u64 = stats.iter().map(|s| s.peak_live).max().unwrap_or(0);
    let mut stages = String::from("[");
    for (i, s) in stats.iter().enumerate() {
        if i > 0 {
            stages.push(',');
        }
        stages.push_str(&format!(
            "{{\"stage\":\"{}\",\"allocations\":{},\"bytes\":{},\"peak_live\":{}}}",
            s.stage, s.allocations, s.bytes, s.peak_live
        ));
    }
    stages.push(']');
    format!(
        ",\"allocs\":{{\"total_allocs\":{total_allocs},\"total_bytes\":{total_bytes},\"peak_live\":{max_peak},\"stages\":{stages}}}"
    )
}
#[cfg(not(feature = "alloc-stats"))]
fn allocs_json_field() -> String {
    String::new()
}

fn flag_val(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn load_parquet_col(rel: &str, col: &str) -> Vec<String> {
    let path = format!("{DATA_ROOT}/{rel}");
    let sc = read_string_column_arrays(&path, col).unwrap_or_else(|e| panic!("read {path}:{col}: {e}"));
    sc.rows()
        .into_iter()
        .flatten()
        .map(str::to_string)
        .collect()
}

fn synth_wide_map(n_rows: usize, n_keys: usize, val_lit: &str) -> Vec<String> {
    let mut rows = Vec::with_capacity(n_rows);
    for r in 0..n_rows {
        let mut s = String::with_capacity(n_keys * 16);
        s.push('{');
        for k in 0..n_keys {
            if k > 0 {
                s.push(',');
            }
            // Rotate key order slightly to avoid trivial identical-row dedup
            let ki = (k + (r % 7)) % n_keys;
            s.push_str(&format!("\"k{ki:03}\":{val_lit}"));
        }
        s.push('}');
        rows.push(s);
    }
    rows
}

fn synth_outer_rec_map(n_rows: usize, n_keys: usize) -> Vec<String> {
    let mut rows = Vec::with_capacity(n_rows);
    for r in 0..n_rows {
        let mut s = format!("{{\"id\":{r},\"m\":{{");
        for k in 0..n_keys {
            if k > 0 {
                s.push(',');
            }
            let ki = (k + (r % 5)) % n_keys;
            s.push_str(&format!("\"k{ki:03}\":\"v{k}\""));
        }
        s.push_str("}}");
        rows.push(s);
    }
    rows
}

fn load_workload(name: &str) -> (Vec<String>, SchemaInferenceConfig, Option<String>) {
    let mut cfg = SchemaInferenceConfig::default();
    cfg.delimiter = Some(b'\n');

    match name {
        // Class 1: Admissible forced-map scalars
        "synth_wide_forced_str" => {
            cfg.wrap_root = Some("labels".into());
            cfg.force_field_types.insert("labels".into(), "map".into());
            (synth_wide_map(2000, 200, "\"val\""), cfg, Some("labels".into()))
        }
        "synth_outer_rec_forced_str" => {
            cfg.force_field_types.insert("m".into(), "map".into());
            (synth_outer_rec_map(2000, 100), cfg, None)
        }
        "c0_labels_forced" => {
            cfg.wrap_root = Some("labels".into());
            cfg.force_field_types.insert("labels".into(), "map".into());
            (load_parquet_col("bench-data/c0.parquet", "labels"), cfg, Some("labels".into()))
        }
        "c0_descriptions_forced" => {
            cfg.wrap_root = Some("descriptions".into());
            cfg.force_field_types.insert("descriptions".into(), "map".into());
            (load_parquet_col("bench-data/c0.parquet", "descriptions"), cfg, Some("descriptions".into()))
        }
        "r50_labels_forced" => {
            cfg.wrap_root = Some("labels".into());
            cfg.force_field_types.insert("labels".into(), "map".into());
            (load_parquet_col("bench-data/r50.parquet", "labels"), cfg, Some("labels".into()))
        }
        "r50_descriptions_forced" => {
            cfg.wrap_root = Some("descriptions".into());
            cfg.force_field_types.insert("descriptions".into(), "map".into());
            (load_parquet_col("bench-data/r50.parquet", "descriptions"), cfg, Some("descriptions".into()))
        }

        // Class 2: Map-shaped real Wikidata workloads
        "c0_sitelinks_forced" => {
            cfg.wrap_root = Some("sitelinks".into());
            cfg.force_field_types.insert("sitelinks".into(), "map".into());
            cfg.max_builders = Some(100);
            (load_parquet_col("bench-data/c0.parquet", "sitelinks"), cfg, Some("sitelinks".into()))
        }
        "c0_labels_prod" => {
            cfg.wrap_root = Some("labels".into());
            cfg.map_threshold = 0;
            (load_parquet_col("bench-data/c0.parquet", "labels"), cfg, Some("labels".into()))
        }
        "c0_aliases_prod" => {
            cfg.wrap_root = Some("aliases".into());
            cfg.map_threshold = 0;
            (load_parquet_col("bench-data/c0.parquet", "aliases"), cfg, Some("aliases".into()))
        }

        // Class 3: Nested claims (M1 inactive)
        "c0_claims_prod" => {
            cfg.wrap_root = Some("claims".into());
            cfg.map_threshold = 0;
            cfg.unify_maps = true;
            cfg.force_field_types.insert("mainsnak".into(), "record".into());
            for f in ["mainsnak", "datavalue", "precision", "latitude", "longitude"] {
                cfg.force_scalar_promotion.insert(f.into());
            }
            cfg.no_unify.insert("qualifiers".into());
            (load_parquet_col("bench-data/c0.parquet", "claims"), cfg, Some("claims".into()))
        }
        "s30_claims_prod" => {
            cfg.wrap_root = Some("claims".into());
            cfg.map_threshold = 0;
            cfg.unify_maps = true;
            cfg.force_field_types.insert("mainsnak".into(), "record".into());
            for f in ["mainsnak", "datavalue", "precision", "latitude", "longitude"] {
                cfg.force_scalar_promotion.insert(f.into());
            }
            cfg.no_unify.insert("qualifiers".into());
            (load_parquet_col("bench-data/s30.parquet", "claims"), cfg, Some("claims".into()))
        }
        "pp_claims_30" => {
            cfg.wrap_root = Some("claims".into());
            cfg.map_threshold = 0;
            cfg.unify_maps = true;
            cfg.force_field_types.insert("mainsnak".into(), "record".into());
            for f in ["mainsnak", "datavalue", "precision", "latitude", "longitude"] {
                cfg.force_scalar_promotion.insert(f.into());
            }
            cfg.no_unify.insert("qualifiers".into());
            (load_parquet_col("pp_claims_30.parquet", "claims"), cfg, Some("claims".into()))
        }

        // Class 4: Adversarial fallback / edge cases
        "late_incompat_last_row" => {
            cfg.wrap_root = Some("labels".into());
            cfg.force_field_types.insert("labels".into(), "map".into());
            let mut rows = synth_wide_map(1999, 50, "\"val\"");
            rows.push(r#"{"z":1}"#.to_string());
            (rows, cfg, Some("labels".into()))
        }
        "early_incompat_row0" => {
            cfg.wrap_root = Some("labels".into());
            cfg.force_field_types.insert("labels".into(), "map".into());
            let mut rows = vec![r#"{"z":1}"#.to_string()];
            rows.extend(synth_wide_map(1999, 50, "\"val\""));
            (rows, cfg, Some("labels".into()))
        }
        "dup_key_homog" => {
            cfg.wrap_root = Some("labels".into());
            cfg.force_field_types.insert("labels".into(), "map".into());
            let rows = (0..1000)
                .map(|i| format!("{{\"a\":{i},\"a\":{},\"b\":{}}}", i + 1, i + 2))
                .collect();
            (rows, cfg, Some("labels".into()))
        }
        "dup_key_mixed_ce13" => {
            cfg.force_field_types.insert("m".into(), "map".into());
            let rows = (0..500)
                .map(|_| r#"{"m":{"a":1,"a":"x"}}"#.to_string())
                .collect();
            (rows, cfg, None)
        }
        "outer_null_absent" => {
            cfg.force_field_types.insert("m".into(), "map".into());
            let mut rows = Vec::with_capacity(1000);
            for i in 0..1000 {
                match i % 10 {
                    0 => rows.push(r#"{"id":1,"m":null}"#.to_string()),
                    1 => rows.push(r#"{"id":2}"#.to_string()),
                    _ => rows.push(format!("{{\"id\":{i},\"m\":{{\"k{i}\":\"v\"}}}}")),
                }
            }
            (rows, cfg, None)
        }
        "nested_forced_map" => {
            cfg.force_field_types.insert("m".into(), "map".into());
            let rows = (0..1000)
                .map(|i| format!("{{\"outer\":{{\"m\":{{\"k{i}\":\"v\"}}}}}}"))
                .collect();
            (rows, cfg, None)
        }
        "ce8_no_unify_forced" => {
            cfg.force_field_types.insert("m".into(), "map".into());
            cfg.no_unify.insert("b".into());
            (
                vec![
                    r#"{"m":{"a":1}}"#.to_string(),
                    r#"{"m":{"b":1.5}}"#.to_string(),
                ],
                cfg,
                None,
            )
        }
        other => panic!("unknown workload: {other}"),
    }
}

fn hash_arrow_columns(cols: &[arrow::array::ArrayRef]) -> u64 {
    let mut bytes = Vec::new();
    for c in cols {
        bytes.extend_from_slice(c.data_type().to_string().as_bytes());
        bytes.push(b'|');
        bytes.extend_from_slice(&c.len().to_le_bytes());
        bytes.extend_from_slice(&c.null_count().to_le_bytes());
        // Include formatted display of first/last up to 16 rows + byte length of full debug
        let dbg = format!("{c:?}");
        bytes.extend_from_slice(&xxh64(dbg.as_bytes(), 0).to_le_bytes());
    }
    xxh64(&bytes, 0)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let workload = flag_val(&args, "--workload").expect("--workload required");
    let mode = flag_val(&args, "--mode").unwrap_or_else(|| "infer".into());
    let runs: usize = flag_val(&args, "--runs").map_or(1, |s| s.parse().unwrap());
    if let Some(pol) = flag_val(&args, "--policy") {
        std::env::set_var("GENSON_M1_POLICY", pol);
    }

    let (rows, cfg_base, wrap_root) = load_workload(&workload);
    let input_bytes: usize = rows.iter().map(String::len).sum();
    let _ = pool();
    clear_alloc_stats();

    let mut run_jsons = Vec::new();
    let mut last_schema_hash = 0u64;
    let mut last_avro_hash = 0u64;
    let mut last_arrow_hash = 0u64;
    let mut last_processed = 0usize;
    let mut last_schema_len = 0usize;

    let arm = if cfg!(feature = "m1-semantic-correction-postmerge") {
        "m1_sem_corr"
    } else if cfg!(all(feature = "m1-early-map", feature = "m1-forced-dag-bypass")) {
        "m1_both"
    } else if cfg!(feature = "m1-early-map") {
        "m1_early_map"
    } else if cfg!(feature = "m1-forced-dag-bypass") {
        "m1_forced_dag"
    } else {
        "baseline"
    };

    for r in 0..runs {
        if r == runs - 1 {
            reset_counters();
            clear_alloc_stats();
        }
        let s0 = rusage();
        let t0 = Instant::now();

        if mode == "infer" {
            let res = measured(|| {
                infer_json_schema_from_strings(&rows, cfg_base.clone()).expect("infer ok")
            });
            let wall_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let s1 = rusage();
            let s_str = res.schema.to_string();
            last_schema_hash = xxh64(s_str.as_bytes(), 0);
            last_processed = res.processed_count;
            last_schema_len = s_str.len();
            run_jsons.push(format!(
                "{{\"wall_ms\":{wall_ms:.4},\"user_ms\":{:.4},\"sys_ms\":{:.4},\"rss_kb\":{}}}",
                (s1.user - s0.user) * 1000.0,
                (s1.sys - s0.sys) * 1000.0,
                s1.maxrss_kb
            ));
        } else if mode == "cold_pipe" {
            let mut avro_cfg = cfg_base.clone();
            avro_cfg.avro = true;
            let norm_cfg = NormaliseConfig {
                empty_as_null: true,
                coerce_string: false,
                map_encoding: MapEncoding::KeyValueEntries,
                wrap_root: wrap_root.clone(),
            };
            let prune: HashSet<String> = HashSet::new();
            let (avro_res, conformed) = measured(|| {
                let avro_res =
                    infer_json_schema_from_strings(&rows, avro_cfg.clone()).expect("infer avro");
                let mut pruned = avro_res.schema.clone();
                prune_schema(&mut pruned, &prune);
                let fields = avro_record_fields(&pruned, false).expect("avro_record_fields ok");
                let sa = stage_decode(|| {
                    let plan = NormalisePlan::new(&avro_res.schema, &norm_cfg, &prune);
                    if let Some(arrow_plan) = plan.to_arrow(&fields) {
                        let row_opts: Vec<Option<&str>> =
                            rows.iter().map(|s| Some(s.as_str())).collect();
                        if let Some((sa, _pruned_vals)) = arrow_plan.normalise(&row_opts, 0) {
                            return sa;
                        }
                    }
                    let parsed: Vec<serde_json::Value> = rows
                        .iter()
                        .map(|s| serde_json::from_str(s).unwrap_or(serde_json::Value::Null))
                        .collect();
                    let normed = normalise_values(parsed, &avro_res.schema, &norm_cfg);
                    values_to_struct_array(&normed, &fields)
                        .expect("values_to_struct_array fallback ok")
                });
                let conformed: Vec<arrow::array::ArrayRef> = stage_conform(|| {
                    sa.columns()
                        .iter()
                        .zip(fields.iter())
                        .map(|(col, f)| conform(col, f.data_type()).unwrap_or_else(|_| col.clone()))
                        .collect()
                });
                (avro_res, conformed)
            });
            let wall_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let s1 = rusage();
            let avro_s = avro_res.schema.to_string();
            last_avro_hash = xxh64(avro_s.as_bytes(), 0);
            last_schema_hash = last_avro_hash;
            last_arrow_hash = hash_arrow_columns(&conformed);
            last_processed = avro_res.processed_count;
            last_schema_len = avro_s.len();
            run_jsons.push(format!(
                "{{\"wall_ms\":{wall_ms:.4},\"user_ms\":{:.4},\"sys_ms\":{:.4},\"rss_kb\":{}}}",
                (s1.user - s0.user) * 1000.0,
                (s1.sys - s0.sys) * 1000.0,
                s1.maxrss_kb
            ));
        } else {
            panic!("unknown mode: {mode}");
        }
    }

    println!(
        "{{\"arm\":\"{arm}\",\"workload\":\"{workload}\",\"mode\":\"{mode}\",\"rows\":{},\"bytes\":{input_bytes},\"threads\":{},\"processed_count\":{last_processed},\"schema_len\":{last_schema_len},\"schema_hash\":\"{last_schema_hash:016x}\",\"avro_hash\":\"{last_avro_hash:016x}\",\"arrow_hash\":\"{last_arrow_hash:016x}\",\"runs\":[{}]{}{}}}",
        rows.len(),
        rayon::current_num_threads(),
        run_jsons.join(","),
        allocs_json_field(),
        counters_json_field(),
    );
}
