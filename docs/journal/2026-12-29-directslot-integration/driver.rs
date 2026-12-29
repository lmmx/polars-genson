use genson_core::parquet::avro_record_fields;
use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;

fn call(rows: &[String], cfg: SchemaInferenceConfig) -> Result<Value, String> {
    #[cfg(merged)]
    return infer_json_schema_from_strings(rows, cfg).map(|v| v.schema);
    #[cfg(not(merged))]
    genson_core::infer_json_schema_only(rows, cfg)
}

fn digest(s: &str) -> String {
    format!("{:016x}", xxhash_rust::xxh64::xxh64(s.as_bytes(), 0))
}

#[test]
fn recovered() {
    assert_eq!(std::env::var("GENSON_IN_PLACE").as_deref(), Ok("1"));
    let cases = std::fs::read_to_string(Path::new(env!("L1_CASES")).join("inputs.tsv")).unwrap();
    for line in cases.lines() {
        let fields: Vec<_> = line.split('\t').collect();
        let [file, t, json, avro, arrow, _]: [&str; 6] = fields.try_into().unwrap();
        let rows: Vec<String> = std::fs::read_to_string(file)
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(t.parse().unwrap())
            .build()
            .unwrap();
        pool.install(|| {
            let mut cfg = SchemaInferenceConfig {
                delimiter: Some(b'\n'),
                ..Default::default()
            };
            for (is_avro, expected) in [(false, json), (true, avro)] {
                cfg.avro = is_avro;
                let v = call(&rows, cfg.clone()).unwrap();
                assert_eq!(
                    digest(&v.to_string()),
                    expected,
                    "{file} {t}T avro={is_avro}"
                );
                if is_avro {
                    let repr = |m| {
                        avro_record_fields(&v, m)
                            .map(|x| format!("{x:?}"))
                            .unwrap_or_else(|e| format!("ERR:{e}"))
                    };
                    assert_eq!(
                        digest(&format!("{}|{}", repr(false), repr(true))),
                        arrow,
                        "{file} {t}T"
                    );
                }
            }
        });
        eprintln!("pass {file} {t}T");
    }
}

fn check(label: &str, rows: &[String], cfg: &SchemaInferenceConfig, threads: usize) {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(|| {
        for avro in [false, true] {
            let mut cfg = cfg.clone();
            cfg.avro = avro;
            let got = call(rows, cfg.clone());
            let want = infer_json_schema_from_strings(rows, cfg).map(|v| v.schema);
            assert_eq!(
                got.as_ref().map(Value::to_string),
                want.as_ref().map(Value::to_string),
                "{label} {threads}T {avro}"
            );
            if let (true, Ok(a), Ok(b)) = (avro, &got, &want) {
                for m in [false, true] {
                    assert_eq!(
                        avro_record_fields(a, m),
                        avro_record_fields(b, m),
                        "{label} {m}"
                    );
                }
            }
        }
    });
}

fn assert_exact_parity(label: &str, rows: &[String], cfg: &SchemaInferenceConfig) {
    for t in [1, 4] {
        check(label, rows, cfg, t);
    }
}
