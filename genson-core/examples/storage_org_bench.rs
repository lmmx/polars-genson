#![cfg(feature = "storage-org")]
//! Full-lifetime benchmark, Callgrind, allocation, and differential verification harness
//! for cross-stage Genson storage organisations (`Org 0a`, `Org 0b`, `Org 1`, `Org 2`,
//! `Org 3`, `Org 4`).
//!
//! Usage:
//!   storage_org_bench --list
//!   storage_org_bench --mode verify --workload <name|all>
//!   storage_org_bench --mode callgrind --workload <name> --org <org>
//!   storage_org_bench --mode alloc --workload <name> --org <org>
//!   storage_org_bench --mode wall --workload <name> --org <org> --rounds <N> --threads <T>

use arrow::array::{Array, StructArray};
use genson_core::normalise::{MapEncoding, NormaliseConfig};
use genson_core::parquet::read_string_column_arrays;
use genson_core::storage_org::{run_cold_pipe, ColdPipeOutput, StorageOrg};
use genson_core::SchemaInferenceConfig;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::time::Instant;

// Global allocator (`mimalloc::MiMalloc` or `genson_core::phase::Counting` under `alloc-stats`)
// is provided by `genson_core::genson_rs`.

struct Workload {
    name: &'static str,
    split: &'static str,
    rows: Vec<Option<String>>,
    infer_cfg: SchemaInferenceConfig,
    norm_cfg: NormaliseConfig,
    prune: HashSet<String>,
}

const WORKLOAD_NAMES: &[(&str, &str)] = &[
    // Real repo corpora (train)
    ("real_labels_pq", "train"),
    ("real_claims_pq", "train"),
    ("real_x1818_l12_def", "train"),
    ("real_prune_sensors", "train"),
    // Synthetic train
    ("syn_flat_50k", "train"),
    ("syn_nested_records_10k", "train"),
    ("syn_wide_500", "train"),
    ("syn_optional_drift_20k", "train"),
    ("syn_giant_homog_16", "train"),
    // Phase 1 Held-out (already opened in Phase 1; kept intact for historical reference)
    ("ho_flat_typed_80k", "heldout"),
    ("ho_late_field_last_30k", "heldout"),
    ("ho_late_int_to_float_30k", "heldout"),
    ("ho_forced_map_nested_10k", "heldout"),
    ("ho_wide_collision_400", "heldout"),
    ("ho_cross_block_order_20k", "heldout"),
    // Phase 2 Held-out (strictly disjoint fresh panel; frozen BEFORE Target A/B changes!)
    ("p2_ho_flat_events_60k", "p2_heldout"),
    ("p2_ho_nested_opt_15k", "p2_heldout"),
    ("p2_ho_wide_650_stable", "p2_heldout"),
    ("p2_ho_wide_550_late_drift", "p2_heldout"),
    ("p2_ho_forced_map_3field_12k", "p2_heldout"),
    ("p2_ho_unforced_map_native_15k", "p2_heldout"),
    ("p2_ho_giant_mixed_union_16", "p2_heldout"),
    ("p2_ho_combo_drift_25k", "p2_heldout"),
    // Adverse / fallback stress
    ("adv_struct_to_map_late_5k", "adverse"),
    ("adv_dup_keys_10k", "adverse"),
    ("adv_union_late_10k", "adverse"),
];

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn claims_config() -> SchemaInferenceConfig {
    let mut c = SchemaInferenceConfig {
        delimiter: Some(b'\n'),
        map_threshold: 0,
        unify_maps: true,
        force_field_types: [("mainsnak".into(), "record".into())].into_iter().collect(),
        force_scalar_promotion: ["mainsnak", "datavalue", "precision", "latitude", "longitude"]
            .into_iter()
            .map(String::from)
            .collect(),
        no_unify: ["qualifiers".into()].into_iter().collect(),
        ..Default::default()
    };
    c.schema_uri = None;
    c
}

fn load_workload(name: &str) -> Result<Workload, String> {
    let base_icfg = SchemaInferenceConfig {
        schema_uri: None,
        ..Default::default()
    };
    let base_ncfg = NormaliseConfig {
        map_encoding: MapEncoding::KeyValueEntries,
        ..Default::default()
    };
    let split = WORKLOAD_NAMES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, s)| *s)
        .ok_or_else(|| format!("unknown workload: {name}"))?;

    match name {
        "real_labels_pq" => {
            let col = read_string_column_arrays("bench/data/labels.parquet", "labels")?;
            let owned: Vec<Option<String>> = col
                .rows()
                .into_iter()
                .map(|o| o.map(str::to_string))
                .collect();
            let mut rows = Vec::with_capacity(owned.len() * 3);
            for _ in 0..3 {
                rows.extend(owned.iter().cloned());
            }
            let mut icfg = base_icfg;
            icfg.wrap_root = Some("labels".into());
            let mut ncfg = base_ncfg;
            ncfg.wrap_root = Some("labels".into());
            Ok(Workload {
                name: "real_labels_pq",
                split,
                rows,
                infer_cfg: icfg,
                norm_cfg: ncfg,
                prune: HashSet::new(),
            })
        }
        "real_claims_pq" => {
            let col = read_string_column_arrays("bench/data/claims.parquet", "claims")?;
            let rows: Vec<Option<String>> = col
                .rows()
                .into_iter()
                .take(40)
                .map(|o| o.map(str::to_string))
                .collect();
            Ok(Workload {
                name: "real_claims_pq",
                split,
                rows,
                infer_cfg: claims_config(),
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "real_x1818_l12_def" => {
            let txt = std::fs::read_to_string("genson-cli/tests/data/claims/x1818_L12.jsonl")
                .map_err(|e| e.to_string())?;
            let lines: Vec<Option<String>> = txt.lines().map(|l| Some(l.to_string())).collect();
            let mut rows = Vec::with_capacity(lines.len() * 12);
            for _ in 0..12 {
                rows.extend(lines.iter().cloned());
            }
            let mut icfg = base_icfg;
            icfg.delimiter = Some(b'\n');
            Ok(Workload {
                name: "real_x1818_l12_def",
                split,
                rows,
                infer_cfg: icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "real_prune_sensors" => {
            let txt = std::fs::read_to_string("genson-cli/tests/data/prune_sensors.jsonl")
                .map_err(|e| e.to_string())?;
            let lines: Vec<Option<String>> = txt.lines().map(|l| Some(l.to_string())).collect();
            let mut rows = Vec::with_capacity(lines.len() * 200);
            for _ in 0..200 {
                rows.extend(lines.iter().cloned());
            }
            let mut icfg = base_icfg;
            icfg.delimiter = Some(b'\n');
            Ok(Workload {
                name: "real_prune_sensors",
                split,
                rows,
                infer_cfg: icfg,
                norm_cfg: base_ncfg,
                prune: ["error".to_string()].into_iter().collect(),
            })
        }
        "syn_flat_50k" => {
            let mut rows = Vec::with_capacity(50_000);
            for i in 0..50_000u64 {
                rows.push(Some(format!(
                    r#"{{"id":"Q{i}","label":"item {}","count":{},"score":{:.4}}}"#,
                    (i * 7919) % 1_000_003,
                    i % 1000,
                    (i as f64) / 7.0
                )));
            }
            let mut icfg = base_icfg;
            icfg.delimiter = Some(b'\n');
            Ok(Workload {
                name: "syn_flat_50k",
                split,
                rows,
                infer_cfg: icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "syn_nested_records_10k" => {
            let mut rng = Rng(0x1001_aaaa);
            let mut rows = Vec::with_capacity(10_000);
            for i in 0..10_000u64 {
                let tags_n = rng.below(4);
                let mut s = format!(
                    r#"{{"id":{i},"user":{{"name":"u{}","active":{},"meta":{{"tier":{}}}}},"tags":["#,
                    i % 500,
                    if i % 3 == 0 { "true" } else { "false" },
                    i % 5
                );
                for t in 0..tags_n {
                    if t > 0 {
                        s.push(',');
                    }
                    let _ = write!(s, "\"t{}\"", rng.below(50));
                }
                s.push(']');
                if i % 4 != 0 {
                    let _ = write!(s, r#","score":{}.5"#, rng.below(100));
                }
                s.push('}');
                rows.push(Some(s));
            }
            Ok(Workload {
                name: "syn_nested_records_10k",
                split,
                rows,
                infer_cfg: base_icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "syn_wide_500" => {
            let mut rows = Vec::with_capacity(500);
            for i in 0..500u64 {
                let mut s = String::with_capacity(8192);
                s.push('{');
                for f in 0..500u64 {
                    if f > 0 {
                        s.push(',');
                    }
                    match f % 4 {
                        0 => {
                            let _ = write!(s, "\"f{f}\":\"v{}_{}\"", f, i % 100);
                        }
                        1 => {
                            let _ = write!(s, "\"f{f}\":{}", i + f);
                        }
                        2 => {
                            let _ = write!(s, "\"f{f}\":{}.25", (i + f) % 1000);
                        }
                        _ => {
                            let _ = write!(s, "\"f{f}\":{}", if (i + f) % 2 == 0 { "true" } else { "false" });
                        }
                    }
                }
                s.push('}');
                rows.push(Some(s));
            }
            let mut icfg = base_icfg;
            icfg.map_threshold = 2000;
            Ok(Workload {
                name: "syn_wide_500",
                split,
                rows,
                infer_cfg: icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "syn_optional_drift_20k" => {
            let mut rows = Vec::with_capacity(20_000);
            for i in 0..20_000u64 {
                let mut s = format!(r#"{{"id":{i},"kind":"k{}""#, i % 10);
                if i % 2 == 0 {
                    let _ = write!(s, r#","a":{i}"#);
                }
                if i >= 5_000 && i % 3 == 0 {
                    let _ = write!(s, r#","b":"mid_{i}""#);
                }
                if i >= 15_000 {
                    let _ = write!(s, r#","c":{}.5"#, i % 100);
                }
                s.push('}');
                rows.push(Some(s));
            }
            Ok(Workload {
                name: "syn_optional_drift_20k",
                split,
                rows,
                infer_cfg: base_icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "ho_flat_typed_80k" => {
            let mut rows = Vec::with_capacity(80_000);
            for i in 0..80_000u64 {
                rows.push(Some(format!(
                    r#"{{"uid":"U{i}","ts":{},"lat":{:.3},"ok":{},"nums":[{},{}],"loc":{{"cc":"GB","z":{}}}}}"#,
                    1_700_000_000 + i,
                    51.0 + (i % 1000) as f64 * 0.001,
                    if i % 2 == 0 { "true" } else { "false" },
                    i % 100,
                    (i + 1) % 100,
                    i % 999
                )));
            }
            Ok(Workload {
                name: "ho_flat_typed_80k",
                split,
                rows,
                infer_cfg: base_icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "ho_late_field_last_30k" => {
            let mut rows = Vec::with_capacity(30_000);
            for i in 0..29_999u64 {
                rows.push(Some(format!(
                    r#"{{"id":"R{i}","val":{},"tag":"t{}"}}"#,
                    i * 3,
                    i % 64
                )));
            }
            rows.push(Some(
                r#"{"id":"R29999","val":89997,"tag":"t63","late_field":"appeared_at_end"}"#
                    .to_string(),
            ));
            Ok(Workload {
                name: "ho_late_field_last_30k",
                split,
                rows,
                infer_cfg: base_icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "ho_late_int_to_float_30k" => {
            let mut rows = Vec::with_capacity(30_000);
            for i in 0..29_999u64 {
                rows.push(Some(format!(
                    r#"{{"id":"M{i}","metric":{},"label":"l{}"}}"#,
                    i % 10_000,
                    i % 32
                )));
            }
            rows.push(Some(
                r#"{"id":"M29999","metric":42.75,"label":"l31"}"#.to_string(),
            ));
            Ok(Workload {
                name: "ho_late_int_to_float_30k",
                split,
                rows,
                infer_cfg: base_icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "ho_forced_map_nested_10k" => {
            let mut rng = Rng(0x9988_7766);
            let mut rows = Vec::with_capacity(10_000);
            for i in 0..10_000u64 {
                let mut s = format!(r#"{{"entity":"E{i}","attrs":{{"#);
                let n = 3 + rng.below(6);
                for k in 0..n {
                    if k > 0 {
                        s.push(',');
                    }
                    let _ = write!(s, "\"k{}\":\"v{}\"", (i + k * 7) % 80, rng.below(1000));
                }
                s.push_str(r#"},"items":[{"x":1,"y":"a"},{"x":2,"y":"b"}]}"#);
                rows.push(Some(s));
            }
            let mut icfg = base_icfg;
            icfg.force_field_types
                .insert("attrs".into(), "map".into());
            Ok(Workload {
                name: "ho_forced_map_nested_10k",
                split,
                rows,
                infer_cfg: icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "ho_wide_collision_400" => {
            let mut rows = Vec::with_capacity(400);
            for i in 0..400u64 {
                let mut s = String::with_capacity(8192);
                s.push('{');
                for f in 0..200u64 {
                    if f > 0 {
                        s.push(',');
                    }
                    let _ = write!(
                        s,
                        "\"k-{f}\":{{\"v\":{}}},\"k_{f}\":{{\"w\":\"s{}\"}}",
                        i + f,
                        i % 50
                    );
                }
                s.push('}');
                rows.push(Some(s));
            }
            let mut icfg = base_icfg;
            icfg.map_threshold = 2000;
            Ok(Workload {
                name: "ho_wide_collision_400",
                split,
                rows,
                infer_cfg: icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "ho_cross_block_order_20k" => {
            let mut rows = Vec::with_capacity(20_000);
            for i in 0..10_000u64 {
                rows.push(Some(format!(
                    r#"{{"a":{i},"b":"x{}","c":{}.5,"d":true}}"#,
                    i % 100,
                    i % 50
                )));
            }
            for i in 10_000..19_999u64 {
                rows.push(Some(format!(
                    r#"{{"d":false,"c":{}.25,"b":"y{}","a":{i}}}"#,
                    i % 50,
                    i % 100
                )));
            }
            rows.push(Some(
                r#"{"d":true,"c":1.5,"b":"end","a":19999,"extra_tail":7}"#.to_string(),
            ));
            Ok(Workload {
                name: "ho_cross_block_order_20k",
                split,
                rows,
                infer_cfg: base_icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "adv_struct_to_map_late_5k" => {
            let mut rows = Vec::with_capacity(5_000);
            // 22 keys present in first 4,999 rows -> req = 22 > max_req=1 (stays Record!).
            // Row 4,999 has only 1 key -> req drops to 1 <= 1 -> flips to Map! (SE-1 + SE-4!)
            let mut full = String::from("{");
            for k in 0..22 {
                if k > 0 {
                    full.push(',');
                }
                let _ = write!(full, "\"k{k}\":\"v{k}\"");
            }
            full.push('}');
            for _ in 0..4_999 {
                rows.push(Some(full.clone()));
            }
            rows.push(Some(r#"{"k0":"only_one"}"#.to_string()));
            let mut icfg = base_icfg;
            icfg.wrap_root = Some("m".into());
            icfg.map_threshold = 20;
            icfg.map_max_required_keys = Some(1);
            let mut ncfg = base_ncfg;
            ncfg.wrap_root = Some("m".into());
            Ok(Workload {
                name: "adv_struct_to_map_late_5k",
                split,
                rows,
                infer_cfg: icfg,
                norm_cfg: ncfg,
                prune: HashSet::new(),
            })
        }
        "adv_dup_keys_10k" => {
            let mut rows = Vec::with_capacity(10_000);
            for i in 0..9_999u64 {
                rows.push(Some(format!(r#"{{"id":{i},"name":"n{}","val":{}}}"#, i % 100, i % 50)));
            }
            rows.push(Some(r#"{"id":9999,"name":"dup","val":1,"val":2}"#.to_string()));
            Ok(Workload {
                name: "adv_dup_keys_10k",
                split,
                rows,
                infer_cfg: base_icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "adv_union_late_10k" => {
            let mut rows = Vec::with_capacity(10_000);
            for i in 0..9_999u64 {
                rows.push(Some(format!(r#"{{"id":{i},"x":{},"s":"ok"}}"#, i % 500)));
            }
            rows.push(Some(r#"{"id":9999,"x":"oops_string","s":"ok"}"#.to_string()));
            Ok(Workload {
                name: "adv_union_late_10k",
                split,
                rows,
                infer_cfg: base_icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "syn_giant_homog_16" => {
            // Train control for Target A: 16 giant (~400 KB each, ~6.4 MB total) homogeneous
            // nested-record rows with NO mixed union. Ensures Target A does not throw away
            // Org 3's 1-pass advantage on small-row-count giant homogeneous corpora.
            let mut rng = Rng(0x2026_0001);
            let mut rows = Vec::with_capacity(16);
            for i in 0..16u64 {
                let mut s = String::with_capacity(420_000);
                let _ = write!(s, r#"{{"doc_id":"DOC-{i:04}","rev":{},"records":["#, 100 + i);
                for j in 0..2_500u64 {
                    if j > 0 {
                        s.push(',');
                    }
                    let _ = write!(
                        s,
                        r#"{{"seq":{j},"code":"C{:04}","val":{}.25,"ok":{},"meta":{{"src":"s{}","rank":{}}}}}"#,
                        rng.below(9999),
                        rng.below(10_000),
                        if (i + j) % 2 == 0 { "true" } else { "false" },
                        rng.below(32),
                        rng.below(1000)
                    );
                }
                s.push_str(r#"],"summary":{"count":2500,"status":"active"}}"#);
                rows.push(Some(s));
            }
            Ok(Workload {
                name: "syn_giant_homog_16",
                split,
                rows,
                infer_cfg: base_icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "p2_ho_flat_events_60k" => {
            let mut rng = Rng(0x2026_0101);
            let mut rows = Vec::with_capacity(60_000);
            for i in 0..60_000u64 {
                let tag = if i % 11 == 0 {
                    format!(r#""ev\"{}""#, rng.below(500))
                } else {
                    format!(r#""ev_{}""#, rng.below(500))
                };
                let note = if i % 7 == 0 {
                    "null".to_string()
                } else {
                    format!(r#""n{}""#, rng.below(200))
                };
                rows.push(Some(format!(
                    r#"{{"seq":{i},"ts":{},"kind":{tag},"lat":{}.125,"active":{},"note":{note},"bucket":{}}}"#,
                    1_700_000_000 + i * 3,
                    rng.below(900),
                    if rng.below(2) == 0 { "true" } else { "false" },
                    rng.below(64)
                )));
            }
            Ok(Workload {
                name: "p2_ho_flat_events_60k",
                split,
                rows,
                infer_cfg: base_icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "p2_ho_nested_opt_15k" => {
            let mut rng = Rng(0x2026_0202);
            let mut rows = Vec::with_capacity(15_000);
            for i in 0..15_000u64 {
                let mut s = String::with_capacity(256);
                let _ = write!(
                    s,
                    r#"{{"id":"N{i}","env":{{"region":"r{}","host":{{"name":"h{}","port":{}}}}},"#,
                    i % 8,
                    rng.below(500),
                    8000 + (i % 100)
                );
                if i % 9 == 0 {
                    s.push_str(r#""ctx":null,"#);
                } else {
                    let _ = write!(
                        s,
                        r#""ctx":{{"trace":"t{}","depth":{}}},"#,
                        rng.below(10_000),
                        rng.below(6)
                    );
                }
                s.push_str(r#""spans":["#);
                let n = 1 + (i % 4);
                for k in 0..n {
                    if k > 0 {
                        s.push(',');
                    }
                    let _ = write!(
                        s,
                        r#"{{"op":"op{}","dur_ms":{}.5}}"#,
                        rng.below(40),
                        rng.below(500)
                    );
                }
                s.push_str("]}");
                rows.push(Some(s));
            }
            Ok(Workload {
                name: "p2_ho_nested_opt_15k",
                split,
                rows,
                infer_cfg: base_icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "p2_ho_wide_650_stable" => {
            let mut rows = Vec::with_capacity(1_200);
            for i in 0..1_200u64 {
                let mut s = String::with_capacity(12_000);
                s.push('{');
                for f in 0..325u64 {
                    if f > 0 {
                        s.push(',');
                    }
                    let _ = write!(
                        s,
                        "\"col-{f}\":{},\"col_{f}\":\"s{}\"",
                        (i + f) % 10_000,
                        (i * 3 + f) % 200
                    );
                }
                s.push('}');
                rows.push(Some(s));
            }
            let mut icfg = base_icfg;
            icfg.map_threshold = 2000;
            Ok(Workload {
                name: "p2_ho_wide_650_stable",
                split,
                rows,
                infer_cfg: icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "p2_ho_wide_550_late_drift" => {
            let mut rows = Vec::with_capacity(1_200);
            for i in 0..1_200u64 {
                let mut s = String::with_capacity(10_000);
                s.push('{');
                for f in 0..500u64 {
                    if f > 0 {
                        s.push(',');
                    }
                    if f % 3 == 0 {
                        let _ = write!(s, "\"b{f}\":\"v{}\"", (i + f) % 500);
                    } else if f % 3 == 1 {
                        let _ = write!(s, "\"b{f}\":{}", i + f);
                    } else {
                        let _ = write!(s, "\"b{f}\":{}.5", (i + f) % 100);
                    }
                }
                if i >= 900 {
                    for d in 0..50u64 {
                        let _ = write!(s, ",\"drift_{d}\":{}", (i + d) % 1000);
                    }
                }
                s.push('}');
                rows.push(Some(s));
            }
            let mut icfg = base_icfg;
            icfg.map_threshold = 2000;
            Ok(Workload {
                name: "p2_ho_wide_550_late_drift",
                split,
                rows,
                infer_cfg: icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "p2_ho_forced_map_3field_12k" => {
            let mut rng = Rng(0x2026_0505);
            let mut rows = Vec::with_capacity(12_000);
            for i in 0..12_000u64 {
                let mut s = format!(r#"{{"svc":"S{}","metrics":{{"#, i % 64);
                let n = 2 + rng.below(5);
                for k in 0..n {
                    if k > 0 {
                        s.push(',');
                    }
                    let _ = write!(
                        s,
                        r#""m{}":{{"val":{}.5,"count":{},"ok":{}}}"#,
                        (i + k * 13) % 60,
                        rng.below(1000),
                        rng.below(50),
                        if (i + k) % 2 == 0 { "true" } else { "false" }
                    );
                }
                s.push_str("}}");
                rows.push(Some(s));
            }
            let mut icfg = base_icfg;
            icfg.force_field_types
                .insert("metrics".into(), "map".into());
            Ok(Workload {
                name: "p2_ho_forced_map_3field_12k",
                split,
                rows,
                infer_cfg: icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "p2_ho_unforced_map_native_15k" => {
            let mut rng = Rng(0x2026_0606);
            let mut rows = Vec::with_capacity(15_000);
            for i in 0..15_000u64 {
                let mut s = format!(r#"{{"item":"I{i}","scores":{{"#);
                let n = 3 + rng.below(5);
                for k in 0..n {
                    if k > 0 {
                        s.push(',');
                    }
                    let _ = write!(
                        s,
                        r#""k{}":{}"#,
                        (i * 3 + k * 11) % 90,
                        rng.below(5000)
                    );
                }
                s.push_str("}}");
                rows.push(Some(s));
            }
            let mut icfg = base_icfg;
            icfg.map_threshold = 20;
            let ncfg = NormaliseConfig {
                map_encoding: MapEncoding::Mapping,
                ..base_ncfg
            };
            Ok(Workload {
                name: "p2_ho_unforced_map_native_15k",
                split,
                rows,
                infer_cfg: icfg,
                norm_cfg: ncfg,
                prune: HashSet::new(),
            })
        }
        "p2_ho_giant_mixed_union_16" => {
            // Fresh disjoint giant mixed-union fallback workload (~500 KB/row, 16 rows, ~8 MB).
            let mut rng = Rng(0x2026_0707);
            let mut rows = Vec::with_capacity(16);
            for i in 0..16u64 {
                let mut s = String::with_capacity(520_000);
                let _ = write!(s, r#"{{"bundle":"B{i:03}","items":["#);
                for j in 0..2_600u64 {
                    if j > 0 {
                        s.push(',');
                    }
                    // Mixed-type union on `payload` (int / string / array / nested object)
                    match (i + j) % 4 {
                        0 => {
                            let _ = write!(
                                s,
                                r#"{{"k":{j},"tag":"t{}","payload":{},"nested":{{"a":{},"b":"x{}"}}}}"#,
                                rng.below(100),
                                rng.below(100_000),
                                rng.below(50),
                                rng.below(50)
                            );
                        }
                        1 => {
                            let _ = write!(
                                s,
                                r#"{{"k":{j},"tag":"t{}","payload":"str_{}","nested":{{"a":{},"b":"x{}"}}}}"#,
                                rng.below(100),
                                rng.below(100_000),
                                rng.below(50),
                                rng.below(50)
                            );
                        }
                        2 => {
                            let _ = write!(
                                s,
                                r#"{{"k":{j},"tag":"t{}","payload":[{},{},{}],"nested":{{"a":{},"b":"x{}"}}}}"#,
                                rng.below(100),
                                rng.below(10),
                                rng.below(10),
                                rng.below(10),
                                rng.below(50),
                                rng.below(50)
                            );
                        }
                        _ => {
                            let _ = write!(
                                s,
                                r#"{{"k":{j},"tag":"t{}","payload":{{"inner":"v{}","flag":true}},"nested":{{"a":{},"b":"x{}"}}}}"#,
                                rng.below(100),
                                rng.below(1000),
                                rng.below(50),
                                rng.below(50)
                            );
                        }
                    }
                }
                s.push_str(r#"],"ver":2}"#);
                rows.push(Some(s));
            }
            Ok(Workload {
                name: "p2_ho_giant_mixed_union_16",
                split,
                rows,
                infer_cfg: base_icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        "p2_ho_combo_drift_25k" => {
            // Combines SE-6 (late Int64->Float64 with 2^53+1), SE-3 (late Null->Record),
            // and SE-8 (cross-block key order permutation + late brand-new field).
            let mut rows = Vec::with_capacity(25_000);
            for i in 0..12_500u64 {
                rows.push(Some(format!(
                    r#"{{"id":{i},"big":{},"opt_rec":null,"lbl":"a{}"}}"#,
                    (1i64 << 53) + 1 + (i % 100) as i64,
                    i % 64
                )));
            }
            for i in 12_500..24_999u64 {
                rows.push(Some(format!(
                    r#"{{"lbl":"b{}","opt_rec":{{"x":{},"y":"z"}},"big":{},"id":{i}}}"#,
                    i % 64,
                    i % 1000,
                    (1i64 << 53) + 1 + (i % 100) as i64
                )));
            }
            rows.push(Some(
                r#"{"lbl":"end","opt_rec":{"x":99,"y":"last"},"big":123.75,"id":24999,"late_flag":true}"#
                    .to_string(),
            ));
            Ok(Workload {
                name: "p2_ho_combo_drift_25k",
                split,
                rows,
                infer_cfg: base_icfg,
                norm_cfg: base_ncfg,
                prune: HashSet::new(),
            })
        }
        _ => Err(format!("unknown workload: {name}")),
    }
}

fn parse_org(s: &str) -> Result<StorageOrg, String> {
    match s {
        "org0a" | "org0a_base_tape" => Ok(StorageOrg::BaselineTape),
        "org0b" | "org0b_base_stream" => Ok(StorageOrg::BaselineStream),
        "org1" | "org1_direct_pipe_ir" => Ok(StorageOrg::DirectPipeIr),
        "org2" | "org2_spec_infer_decode" => Ok(StorageOrg::SpecInferDecode),
        "org3" | "org3_dyn_col_one_pass" => Ok(StorageOrg::DynColOnePass),
        "org4" | "org4_shared_tape_rej" => Ok(StorageOrg::SharedTape),
        _ => Err(format!("unknown org: {s}")),
    }
}

/// Full-lifetime execution window including output drop AND worker pool teardown drain!
#[inline(never)]
fn measured_window(
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
    prune: &HashSet<String>,
    org: StorageOrg,
) -> (u64, genson_core::storage_org::OrgStats) {
    let out = run_cold_pipe(rows, infer_cfg, norm_cfg, prune, org).expect("run_cold_pipe");
    let mut hash = xxhash_rust::xxh64::xxh64(out.avro_schema_json.as_bytes(), 0);
    let total_rows: usize = out.batches.iter().map(|b| b.len()).sum();
    hash ^= (total_rows as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    hash ^= (out.pruned.len() as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let stats = out.stats.clone();
    // Explicitly drop full output AND drain any async `rayon::spawn(drop)` tasks!
    drop(out);
    rayon::broadcast(|_| {});
    (hash, stats)
}

fn concat_struct(batches: &[StructArray], _fields: &arrow::datatypes::Fields) -> StructArray {
    let refs: Vec<&dyn Array> = batches.iter().map(|b| b as &dyn Array).collect();
    let arr = arrow::compute::concat(&refs).expect("concat");
    arr.as_any()
        .downcast_ref::<StructArray>()
        .expect("StructArray")
        .clone()
}

fn verify_workload(name: &str) -> Result<(), String> {
    let wl = load_workload(name)?;
    let refs: Vec<Option<&str>> = wl.rows.iter().map(|o| o.as_deref()).collect();
    let orgs = [
        StorageOrg::BaselineTape,
        StorageOrg::BaselineStream,
        StorageOrg::DirectPipeIr,
        StorageOrg::SpecInferDecode,
        StorageOrg::DynColOnePass,
        StorageOrg::SharedTape,
    ];
    let mut outs: Vec<ColdPipeOutput> = Vec::with_capacity(orgs.len());
    for org in orgs {
        outs.push(run_cold_pipe(&refs, &wl.infer_cfg, &wl.norm_cfg, &wl.prune, org)?);
    }
    let base_arr = concat_struct(&outs[0].batches, &outs[0].fields);
    for (idx, out) in outs.iter().enumerate().skip(1) {
        if out.avro_schema_json != outs[0].avro_schema_json {
            return Err(format!("[{name}] {} avro mismatch", orgs[idx].name()));
        }
        if out.fields != outs[0].fields {
            return Err(format!("[{name}] {} fields mismatch", orgs[idx].name()));
        }
        let arr = concat_struct(&out.batches, &out.fields);
        if arr.to_data() != base_arr.to_data() {
            return Err(format!("[{name}] {} Arrow data mismatch", orgs[idx].name()));
        }
        if out.pruned != outs[0].pruned {
            return Err(format!("[{name}] {} pruned mismatch", orgs[idx].name()));
        }
    }
    println!(
        "VERIFY PASS {:<28} ({:<7}) rows={:<6} org2_abort={:<5} org3_fast={}/{}",
        wl.name,
        wl.split,
        wl.rows.len(),
        outs[3].stats.spec_aborted,
        outs[4].stats.blocks_fast,
        outs[4].stats.blocks_total
    );
    Ok(())
}

fn read_vm_hwm_kb() -> u64 {
    let Ok(s) = std::fs::read_to_string("/proc/self/status") else {
        return 0;
    };
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            if let Some(kb) = rest.split_whitespace().next() {
                if let Ok(v) = kb.parse::<u64>() {
                    return v;
                }
            }
        }
    }
    0
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--list") {
        for (n, s) in WORKLOAD_NAMES {
            println!("{n}\t{s}");
        }
        return Ok(());
    }
    let get_arg = |flag: &str| -> Option<String> {
        args.windows(2)
            .find(|w| w[0] == flag)
            .map(|w| w[1].clone())
    };
    let mode = get_arg("--mode").unwrap_or_else(|| "verify".into());
    let wl_name = get_arg("--workload").unwrap_or_else(|| "all".into());
    let org_name = get_arg("--org").unwrap_or_else(|| "org0a".into());
    let rounds: usize = get_arg("--rounds")
        .and_then(|s| s.parse().ok())
        .unwrap_or(7);
    let threads: usize = get_arg("--threads")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .map_err(|e| e.to_string())?;

    if mode == "verify" {
        return pool.install(|| {
            if wl_name == "all" {
                for (n, _) in WORKLOAD_NAMES {
                    verify_workload(n)?;
                }
                Ok(())
            } else {
                verify_workload(&wl_name)
            }
        });
    }

    let org = parse_org(&org_name)?;
    let wl = load_workload(&wl_name)?;
    let refs: Vec<Option<&str>> = wl.rows.iter().map(|o| o.as_deref()).collect();
    let total_bytes: usize = refs.iter().flatten().map(|s| s.len()).sum();

    match mode.as_str() {
        "callgrind" => {
            let (hash, stats) = pool.install(|| {
                measured_window(&refs, &wl.infer_cfg, &wl.norm_cfg, &wl.prune, org)
            });
            println!(
                "{{\"mode\":\"callgrind\",\"workload\":\"{}\",\"split\":\"{}\",\"org\":\"{}\",\"rows\":{},\"bytes\":{},\"hash\":\"{:016x}\",\"blocks_fast\":{},\"blocks_total\":{},\"spec_aborted\":{},\"lex_passes_est\":{:.3}}}",
                wl.name, wl.split, org.name(), wl.rows.len(), total_bytes, hash,
                stats.blocks_fast, stats.blocks_total, stats.spec_aborted, stats.lex_passes_est
            );
        }
        "alloc" => {
            #[cfg(feature = "alloc-stats")]
            {
                let ((hash, stats), allocs, bytes, peak_live) = pool.install(|| {
                    genson_core::phase::measure_window_alloc(|| {
                        measured_window(&refs, &wl.infer_cfg, &wl.norm_cfg, &wl.prune, org)
                    })
                });
                println!(
                    "{{\"mode\":\"alloc\",\"workload\":\"{}\",\"split\":\"{}\",\"org\":\"{}\",\"hash\":\"{:016x}\",\"allocs\":{},\"bytes\":{},\"peak_live_bytes\":{},\"blocks_fast\":{},\"blocks_total\":{},\"spec_aborted\":{}}}",
                    wl.name, wl.split, org.name(), hash, allocs, bytes, peak_live,
                    stats.blocks_fast, stats.blocks_total, stats.spec_aborted
                );
            }
            #[cfg(not(feature = "alloc-stats"))]
            {
                return Err("compile with --features storage-org,alloc-stats for alloc mode".into());
            }
        }
        "wall" => {
            // 1 warm-up + `rounds` full-lifetime measured runs
            let (mut hash, mut stats) = pool.install(|| {
                measured_window(&refs, &wl.infer_cfg, &wl.norm_cfg, &wl.prune, org)
            });
            let mut wall_ms = Vec::with_capacity(rounds);
            for _ in 0..rounds {
                let t0 = Instant::now();
                let (h, st) = pool.install(|| {
                    measured_window(&refs, &wl.infer_cfg, &wl.norm_cfg, &wl.prune, org)
                });
                wall_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
                hash = h;
                stats = st;
            }
            let hwm_kb = read_vm_hwm_kb();
            println!(
                "{{\"mode\":\"wall\",\"workload\":\"{}\",\"split\":\"{}\",\"org\":\"{}\",\"threads\":{},\"rows\":{},\"bytes\":{},\"hash\":\"{:016x}\",\"wall_ms\":{:?},\"peak_rss_kb\":{},\"blocks_fast\":{},\"blocks_total\":{},\"spec_aborted\":{},\"lex_passes_est\":{:.3}}}",
                wl.name, wl.split, org.name(), threads, wl.rows.len(), total_bytes, hash,
                wall_ms, hwm_kb, stats.blocks_fast, stats.blocks_total, stats.spec_aborted, stats.lex_passes_est
            );
        }
        other => return Err(format!("unknown mode: {other}")),
    }
    Ok(())
}
