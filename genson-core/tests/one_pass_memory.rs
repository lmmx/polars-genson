//! Rows read once (`one_pass::infer_and_decode`) take memory in proportion to the rows, also
//! where every row brings new keys. A test binary of its own, for the process's peak.
#![cfg(all(feature = "avro", feature = "parquet", target_os = "linux"))]

use genson_core::normalise::NormaliseConfig;
use genson_core::one_pass::infer_and_decode;
use genson_core::SchemaInferenceConfig;

/// The most memory the process has held, in MB.
fn peak_mb() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmHWM")).unwrap();
    let kb = line.split_whitespace().nth(1).unwrap();
    kb.parse::<usize>().unwrap() / 1024
}

#[test]
fn ever_new_keys_take_memory_in_proportion() {
    let rows: Vec<String> = (0..40_000)
        .map(|i| {
            let items: Vec<String> = (0..3)
                .map(|j| format!(r#""{i:08x}{j}":[{j},{i}]"#))
                .collect();
            format!(r#"{{"id":{i},"items":{{{}}}}}"#, items.join(","))
        })
        .collect();
    let rows: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
    let infer_cfg = SchemaInferenceConfig {
        avro: true,
        ..Default::default()
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    let once = pool.install(|| infer_and_decode(&rows, &infer_cfg, &NormaliseConfig::default()));
    assert!(once.is_some());
    // About 140 MB, as inferring and then decoding takes; 1,830 MB without a limit on padding
    let peak = peak_mb();
    assert!(peak < 500, "{peak} MB for 40,000 rows");
}
