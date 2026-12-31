//! The memory that inferring rows in place takes where they bring ever new keys. Each case is
//! read in a process of its own, for its peak.
#![cfg(target_os = "linux")]

use genson_core::schema::infer_in_place;
use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig};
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

/// Assert that inferring the rows in place on four threads peaks no more than a tenth above
/// inferring them one by one and merging the results. Each is done in a process that runs
/// only `test`, the calling one.
fn assert_no_more_memory(test: &str, rows: impl Fn() -> Vec<String>) {
    let Ok(way) = std::env::var(READING) else {
        let [in_place, by_row] = ["in place", "by row"].map(|way| {
            let child = Command::new(std::env::current_exe().unwrap())
                .args([test, "--exact", "--nocapture"])
                .env(READING, way)
                .output()
                .unwrap();
            let out = String::from_utf8_lossy(&child.stdout);
            let err = String::from_utf8_lossy(&child.stderr);
            assert!(child.status.success(), "{out}\n{err}");
            let peak = out.lines().find_map(|l| l.strip_prefix("PEAK "));
            peak.unwrap().parse::<usize>().unwrap()
        });
        println!("{test}: {in_place} MB in place, {by_row} MB by row");
        assert!(in_place <= by_row + by_row / 10, "{in_place} > {by_row} MB");
        return;
    };
    let rows = rows();
    // No object is taken for a map, whose keys would leave the schema small
    let config = SchemaInferenceConfig {
        map_threshold: usize::MAX,
        ..Default::default()
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    pool.install(|| match way.as_str() {
        "in place" => assert!(infer_in_place(&rows, &config).is_some()),
        _ => assert!(infer_json_schema_from_strings(&rows, config).is_ok()),
    });
    println!("\nPEAK {}", peak_mb());
}

/// Objects with keys no other row has: each new column was padded with a null for every
/// row before it.
#[test]
fn a_few_new_keys_in_each_of_many_rows() {
    assert_no_more_memory("a_few_new_keys_in_each_of_many_rows", || {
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
    assert_no_more_memory("keys_that_recur_in_few_of_many_rows", || {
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
    assert_no_more_memory("one_row_of_very_many_keys", || {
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
    assert_no_more_memory("new_keys_spread_over_many_objects", || {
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

/// A map from ids, each to a record of its own copy: a tree of the rows held a record for
/// each id, where the rows inferred one by one share it.
#[test]
fn records_under_keys_that_never_come_back() {
    assert_no_more_memory("records_under_keys_that_never_come_back", || {
        (0..20_000)
            .map(|i| {
                let claims: Vec<String> = (0..10)
                    .map(|j| {
                        format!(
                            r#""Q{i}_{j}":{{"id":{j},"rank":"n","v":{{"t":"x","at":{{"lat":1.5,"lon":2,"p":null}}}},"refs":[{{"h":"{i}"}}]}}"#
                        )
                    })
                    .collect();
                format!(r#"{{"id":{i},"claims":{{{}}}}}"#, claims.join(","))
            })
            .collect()
    });
}
