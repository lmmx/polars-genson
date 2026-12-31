//! Rows with ever new keys are given up by reading once (`one_pass::infer_and_decode`) before
//! their columns outgrow them. Each case is read in a process of its own, for its peak.
#![cfg(all(feature = "avro", feature = "parquet", target_os = "linux"))]

use genson_core::normalise::NormaliseConfig;
use genson_core::one_pass::infer_and_decode;
use genson_core::SchemaInferenceConfig;
use std::process::Command;

/// Set in the process that reads a case's rows.
const READING: &str = "GENSON_TEST_READING";

/// The most memory the process has held, in MB.
fn peak_mb() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmHWM")).unwrap();
    let kb = line.split_whitespace().nth(1).unwrap();
    kb.parse::<usize>().unwrap() / 1024
}

/// Assert that reading the rows once on four threads peaks below `limit` MB, in a process
/// that runs only `test`, the calling one.
fn assert_peak_below(test: &str, limit: usize, rows: impl Fn() -> Vec<String>) {
    if std::env::var_os(READING).is_none() {
        let child = Command::new(std::env::current_exe().unwrap())
            .args([test, "--exact", "--nocapture"])
            .env(READING, "1")
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&child.stdout);
        let err = String::from_utf8_lossy(&child.stderr);
        assert!(
            child.status.success() && out.contains("PEAK"),
            "{out}\n{err}"
        );
        return;
    }
    let rows = rows();
    let rows: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
    // No object is taken for a map, which alone would stop most of these early
    let infer_cfg = SchemaInferenceConfig {
        avro: true,
        map_threshold: usize::MAX,
        ..Default::default()
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    let once = pool.install(|| infer_and_decode(&rows, &infer_cfg, &NormaliseConfig::default()));
    assert!(once.is_none(), "{test} is to be given up");
    let peak = peak_mb();
    println!("\nPEAK {test} {peak} MB");
    assert!(peak < limit, "{test}: {peak} MB, not below {limit}");
}

/// Objects with keys no other row has: each new column was padded with a null for every
/// row before it.
#[test]
fn a_few_new_keys_in_each_of_many_rows() {
    assert_peak_below("a_few_new_keys_in_each_of_many_rows", 400, || {
        (0..40_000)
            .map(|i| {
                let items: Vec<String> = (0..3)
                    .map(|j| format!(r#""{i:08x}{j}":[{j},{i}]"#))
                    .collect();
                format!(r#"{{"id":{i},"items":{{{}}}}}"#, items.join(","))
            })
            .collect()
    });
}

/// The same with fewer keys than a batch may have, each in many rows: only the limit on
/// padding stops these. 10 GB for 200,000 rows without it, where the usual route takes 0.1.
#[test]
fn keys_that_recur_in_few_of_many_rows() {
    assert_peak_below("keys_that_recur_in_few_of_many_rows", 400, || {
        (0..50_000)
            .map(|i| match i {
                0..8 => format!(r#"{{"id":{i},"name":"n{i}"}}"#),
                _ => format!(
                    r#"{{"id":{i},"name":"n{i}","labels":{{"l{}":[1]}}}}"#,
                    (i * 7) % 6000
                ),
            })
            .collect()
    });
}

/// One row with very many keys before rows with few: the first row pads nothing, but each of
/// its keys had a column, 911 MB of them where inferring and then decoding takes 415.
#[test]
fn one_row_of_very_many_keys() {
    assert_peak_below("one_row_of_very_many_keys", 650, || {
        let items: Vec<String> = (0..800_000)
            .map(|j| format!(r#""k{j:06x}":[{j}]"#))
            .collect();
        let wide = format!(r#"{{"id":1,"items":{{{}}}}}"#, items.join(","));
        let narrow = (0..2000).map(|i| format!(r#"{{"id":{i},"items":{{"k000001":[1]}}}}"#));
        std::iter::once(wide).chain(narrow).collect()
    });
}

/// New keys spread over many objects in a row, none of which has very many: the limit on
/// columns was each object's, not a batch's.
#[test]
fn new_keys_spread_over_many_objects() {
    assert_peak_below("new_keys_spread_over_many_objects", 400, || {
        (0..256)
            .map(|i| {
                let objects: Vec<String> = (0..20)
                    .map(|o| {
                        let items: Vec<String> = (0..300)
                            .map(|j| format!(r#""{i:04x}{j:03x}":[{j},{i}]"#))
                            .collect();
                        format!(r#""o{o}":{{{}}}"#, items.join(","))
                    })
                    .collect();
                format!(r#"{{"id":{i},{}}}"#, objects.join(","))
            })
            .collect()
    });
}
