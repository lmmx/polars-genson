//! Benchmark & profiling harness for the finalization/conversion boundary (`F0..F7` cost ladder,
//! structural census, end-to-end inference, and cold-pipe decode attribution).
//!
//! Usage (requires `--features finalise-bench`):
//!   finalise_bench --list
//!   finalise_bench --mode census [--corpus NAME | --all]
//!   finalise_bench --mode ladder --corpus NAME [--runs N]
//!   finalise_bench --mode e2e --corpus NAME [--avro 0|1] [--runs N]
//!   finalise_bench --mode verify|lifetime --consumer json|avro|pipe|metadata --corpus NAME [--native 1]

#[cfg(not(feature = "finalise-bench"))]
fn main() {
    eprintln!("Build with `--features finalise-bench` to run finalise_bench.");
    std::process::exit(2);
}

#[cfg(feature = "finalise-bench")]
mod bench_impl {
    use arrow::array::Array;
    use std::collections::HashSet;
    use std::fmt::Write as _;
    use std::fs;
    use std::path::Path;

    use genson_core::finalise_probe::{
        build_merged, collect_census, run_candidate_ladder_once, run_fallback_schema_probe,
        run_ladder_once, stage_v_values_path,
    };
    use genson_core::normalise::{MapEncoding, NormaliseConfig};
    use genson_core::parquet::read_string_column_arrays;
    use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig};

    struct Rng(u64);
    impl Rng {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
        fn chance(&mut self, n: u64) -> bool {
            self.below(n) == 0
        }
        fn one<'a>(&mut self, items: &[&'a str]) -> &'a str {
            items[self.below(items.len() as u64) as usize]
        }
        fn popular(&mut self, n: u64) -> u64 {
            let r = self.below(1 << 20) as f64 / (1 << 20) as f64;
            ((n as f64).powf(r) - 1.0) as u64
        }
    }

    const LANGUAGES: [&str; 40] = [
        "en", "fr", "de", "es", "it", "nl", "pl", "ru", "ja", "zh", "pt", "sv", "uk", "ca", "cs",
        "fi", "hu", "ko", "ar", "he", "id", "ro", "tr", "vi", "fa", "da", "nb", "el", "bg", "sr",
        "en-gb", "zh-hant", "zh-hans", "pt-br", "eo", "la", "cy", "ga", "eu", "gl",
    ];

    fn datavalue(rng: &mut Rng, property: u64, out: &mut String) {
        let kind = property % 7;
        let (value, t) = match kind {
            0 | 1 => (format!("\"v{}\"", rng.below(100_000)), "string"),
            2 => {
                let q = rng.below(1_000_000);
                (
                    format!("{{\"entity-type\":\"item\",\"numeric-id\":{q},\"id\":\"Q{q}\"}}"),
                    "wikibase-entityid",
                )
            }
            3 => (
                format!(
                    "{{\"time\":\"+{}-01-01T00:00:00Z\",\"timezone\":0,\"before\":0,\"after\":0,\"precision\":{},\"calendarmodel\":\"http://www.wikidata.org/entity/Q1985727\"}}",
                    1800 + rng.below(220),
                    9 + rng.below(3)
                ),
                "time",
            ),
            4 => {
                let bounds = if rng.chance(4) {
                    ",\"upperBound\":\"+2\",\"lowerBound\":\"+1\""
                } else {
                    ""
                };
                (
                    format!(
                        "{{\"amount\":\"+{}\",\"unit\":\"1\"{bounds}}}",
                        rng.below(10_000)
                    ),
                    "quantity",
                )
            }
            5 => (
                format!(
                    "{{\"text\":\"t{}\",\"language\":\"{}\"}}",
                    rng.below(1000),
                    rng.one(&LANGUAGES)
                ),
                "monolingualtext",
            ),
            _ => (
                format!(
                    "{{\"latitude\":{}.5,\"longitude\":{}.25,\"altitude\":null,\"precision\":0.0001,\"globe\":\"http://www.wikidata.org/entity/Q2\"}}",
                    rng.below(90),
                    rng.below(180)
                ),
                "globecoordinate",
            ),
        };
        let _ = write!(out, "{{\"value\":{value},\"type\":\"{t}\"}}");
    }

    fn snak(rng: &mut Rng, property: u64, out: &mut String) {
        let snaktype = match rng.below(40) {
            0 => "somevalue",
            1 => "novalue",
            _ => "value",
        };
        let _ = write!(
            out,
            "{{\"snaktype\":\"{snaktype}\",\"property\":\"P{property}\",\"hash\":\"{:016x}\"",
            rng.below(u64::MAX)
        );
        if snaktype == "value" {
            out.push_str(",\"datavalue\":");
            datavalue(rng, property, out);
        }
        let _ = write!(out, ",\"datatype\":\"t{}\"}}", property % 7);
    }

    fn snaks(rng: &mut Rng, out: &mut String) -> Vec<u64> {
        let mut properties: Vec<u64> = Vec::new();
        for _ in 0..1 + rng.below(3) {
            let p = rng.popular(400);
            if !properties.contains(&p) {
                properties.push(p);
            }
        }
        out.push('{');
        for (i, &p) in properties.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "\"P{p}\":[");
            snak(rng, p, out);
            out.push(']');
        }
        out.push('}');
        properties
    }

    fn order(properties: &[u64]) -> String {
        let names: Vec<String> = properties.iter().map(|p| format!("\"P{p}\"")).collect();
        format!("[{}]", names.join(","))
    }

    fn statement(rng: &mut Rng, property: u64, out: &mut String) {
        out.push_str("{\"mainsnak\":");
        snak(rng, property, out);
        let rank = match rng.below(20) {
            0 => "preferred",
            1 => "deprecated",
            _ => "normal",
        };
        let _ = write!(
            out,
            ",\"type\":\"statement\",\"id\":\"Q{}${:08x}\",\"rank\":\"{rank}\"",
            rng.below(1_000_000),
            rng.below(1 << 32)
        );
        if rng.chance(3) {
            out.push_str(",\"qualifiers\":");
            let qualifiers = snaks(rng, out);
            let _ = write!(out, ",\"qualifiers-order\":{}", order(&qualifiers));
        }
        if rng.chance(2) {
            let _ = write!(
                out,
                ",\"references\":[{{\"hash\":\"{:016x}\",\"snaks\":",
                rng.below(u64::MAX)
            );
            let references = snaks(rng, out);
            let _ = write!(out, ",\"snaks-order\":{}}}]", order(&references));
        }
        out.push('}');
    }

    fn claims(rng: &mut Rng, properties: u64, out: &mut String) {
        let mut seen: Vec<u64> = Vec::new();
        out.push('{');
        for _ in 0..properties {
            let p = rng.popular(3000);
            if seen.contains(&p) {
                continue;
            }
            if !seen.is_empty() {
                out.push(',');
            }
            seen.push(p);
            let _ = write!(out, "\"P{p}\":[");
            for i in 0..1 + rng.popular(4) {
                if i > 0 {
                    out.push(',');
                }
                statement(rng, p, out);
            }
            out.push(']');
        }
        out.push('}');
    }

    fn label_map(rng: &mut Rng, languages: u64, out: &mut String) {
        let mut seen: Vec<u64> = Vec::new();
        out.push('{');
        for _ in 0..languages {
            let l = rng.popular(LANGUAGES.len() as u64 * 8);
            if seen.contains(&l) {
                continue;
            }
            if !seen.is_empty() {
                out.push(',');
            }
            seen.push(l);
            let code = match LANGUAGES.get(l as usize) {
                Some(code) => code.to_string(),
                None => format!("x{l}"),
            };
            let _ = write!(
                out,
                "\"{code}\":{{\"language\":\"{code}\",\"value\":\"n{}\"}}",
                rng.below(1000)
            );
        }
        out.push('}');
    }

    fn event(rng: &mut Rng, i: u64, out: &mut String) {
        let kind = rng.one(&[
            "PushEvent",
            "IssuesEvent",
            "PullRequestEvent",
            "WatchEvent",
            "ForkEvent",
            "IssueCommentEvent",
            "CreateEvent",
        ]);
        let user = |rng: &mut Rng| {
            let id = rng.below(10_000_000);
            let extra = if rng.chance(5) {
                ",\"display_name\":\"d\""
            } else {
                ""
            };
            format!(
                "{{\"id\":{id},\"login\":\"user{}\",\"site_admin\":{}{extra}}}",
                id % 5000,
                rng.chance(50)
            )
        };
        let actor = user(rng);
        let _ = write!(
            out,
            "{{\"id\":\"{}\",\"type\":\"{kind}\",\"actor\":{actor},\"repo\":{{\"id\":{},\"name\":\"org{}/repo{}\"}},\"payload\":",
            10_000_000_000u64 + i,
            rng.below(100_000_000),
            rng.below(500),
            rng.below(500)
        );
        match kind {
            "PushEvent" => {
                let commits: Vec<String> = (0..rng.below(4))
                    .map(|_| {
                        format!(
                            "{{\"sha\":\"{:016x}\",\"author\":{{\"name\":\"a\",\"email\":\"e\"}},\"message\":\"m\",\"distinct\":{}}}",
                            rng.below(u64::MAX),
                            rng.chance(9)
                        )
                    })
                    .collect();
                let _ = write!(
                    out,
                    "{{\"push_id\":{},\"size\":{},\"ref\":\"refs/heads/main\",\"commits\":[{}]}}",
                    rng.below(1 << 40),
                    commits.len(),
                    commits.join(",")
                );
            }
            "IssuesEvent" | "IssueCommentEvent" | "PullRequestEvent" => {
                let labels: Vec<String> = (0..rng.below(3))
                    .map(|_| format!("{{\"name\":\"l{}\",\"color\":\"c\"}}", rng.below(20)))
                    .collect();
                let closed = if rng.chance(2) {
                    "\"2026-01-02T03:04:05Z\""
                } else {
                    "null"
                };
                let issue = format!(
                    "{{\"number\":{},\"title\":\"t\",\"state\":\"{}\",\"labels\":[{}],\"user\":{},\"comments\":{},\"closed_at\":{closed}}}",
                    rng.below(10_000),
                    rng.one(&["open", "closed"]),
                    labels.join(","),
                    user(rng),
                    rng.below(50)
                );
                let key = if kind == "PullRequestEvent" {
                    "pull_request"
                } else {
                    "issue"
                };
                let comment = if kind == "IssueCommentEvent" {
                    format!(
                        ",\"comment\":{{\"id\":{},\"body\":\"b\",\"user\":{}}}",
                        rng.below(1 << 30),
                        user(rng)
                    )
                } else {
                    String::new()
                };
                let _ = write!(
                    out,
                    "{{\"action\":\"{}\",\"{key}\":{issue}{comment}}}",
                    rng.one(&["opened", "closed", "reopened"])
                );
            }
            "ForkEvent" => {
                let _ = write!(
                    out,
                    "{{\"forkee\":{{\"id\":{},\"full_name\":\"f\",\"public\":true}}}}",
                    rng.below(1 << 30)
                );
            }
            "CreateEvent" => {
                let _ = write!(
                    out,
                    "{{\"ref\":\"v{}\",\"ref_type\":\"{}\",\"master_branch\":\"main\"}}",
                    rng.below(9),
                    rng.one(&["tag", "branch"])
                );
            }
            _ => out.push_str("{\"action\":\"started\"}"),
        }
        let org = if rng.chance(3) {
            format!(
                ",\"org\":{{\"id\":{},\"login\":\"org{}\"}}",
                rng.below(1 << 20),
                rng.below(500)
            )
        } else {
            String::new()
        };
        let _ = write!(
            out,
            ",\"public\":{},\"created_at\":\"2026-03-10T13:00:00Z\"{org}}}",
            !rng.chance(30)
        );
    }

    fn narrow(rng: &mut Rng, i: u64, out: &mut String) {
        let score = if rng.chance(3) {
            format!("{}.5", rng.below(9))
        } else {
            rng.below(9).to_string()
        };
        let tags: Vec<&str> = (0..rng.below(4))
            .map(|_| rng.one(&["\"a\"", "\"b\"", "\"c\"", "\"d\""]))
            .collect();
        let extra = if rng.chance(5) { ",\"extra\":null" } else { "" };
        let _ = write!(
            out,
            "{{\"id\":{i},\"name\":\"user{i}\",\"active\":{},\"score\":{score},\"tags\":[{}],\"meta\":{{\"source\":\"{}\",\"v\":{}{extra}}}}}",
            rng.chance(2),
            tags.join(","),
            rng.one(&["web", "app"]),
            1 + rng.below(3)
        );
    }

    fn entity(rng: &mut Rng, i: u64, out: &mut String) {
        let _ = write!(out, "{{\"type\":\"item\",\"id\":\"Q{i}\",\"labels\":");
        let n = 5 + rng.below(60);
        label_map(rng, n, out);
        out.push_str(",\"descriptions\":");
        let n = rng.below(30);
        label_map(rng, n, out);
        out.push_str(",\"claims\":");
        let n = 3 + rng.below(40);
        claims(rng, n, out);
        out.push_str(",\"sitelinks\":{");
        for j in 0..rng.below(20) {
            if j > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "\"w{j}wiki\":{{\"site\":\"w{j}wiki\",\"title\":\"t\",\"badges\":[]}}"
            );
        }
        out.push_str("}}");
    }

    fn wikidata_claims_config() -> SchemaInferenceConfig {
        let set = |names: &[&str]| names.iter().map(|s| s.to_string()).collect();
        SchemaInferenceConfig {
            delimiter: Some(b'\n'),
            schema_uri: None,
            map_threshold: 0,
            unify_maps: true,
            force_field_types: [("mainsnak".to_string(), "record".to_string())].into(),
            force_scalar_promotion: set(&[
                "mainsnak",
                "datavalue",
                "precision",
                "latitude",
                "longitude",
            ]),
            no_unify: set(&["qualifiers"]),
            wrap_root: Some("claims".to_string()),
            max_builders: Some(100),
            avro: true,
            ..Default::default()
        }
    }

    fn read_jsonl_lines(rel_path: &str) -> Vec<String> {
        let p = Path::new(rel_path);
        let text = fs::read_to_string(p).unwrap_or_else(|e| panic!("failed reading {rel_path}: {e}"));
        text.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()
    }

    fn read_parquet_col(rel_path: &str, col: &str) -> Vec<String> {
        let data = read_string_column_arrays(rel_path, col)
            .unwrap_or_else(|e| panic!("failed reading {rel_path}:{col}: {e}"));
        data.rows().into_iter().flatten().map(str::to_string).collect()
    }

    pub const CORPORA: &[&str] = &[
        // Real corpora
        "real_pp_claims_30",
        "real_x1818_l26_wiki",
        "real_x1818_l26_def",
        "real_x1818_l12_wiki",
        "real_x1818_l12_def",
        "real_claims_pq",
        "real_labels_pq_map",
        "real_labels_pq_forced",
        "real_prune_sensors",
        "real_ddminv2",
        // Synthetic scorecard + targeted finalization regimes
        "syn_sc_claims",
        "syn_sc_entities",
        "syn_sc_labels",
        "syn_sc_events",
        "syn_sc_narrow",
        "syn_sc_usual",
        "syn_wide_norewrite_2000",
        "syn_wide_collision_500",
        "syn_unify_hetero_200",
        "syn_deep_12_norewrite",
        "syn_many_unions_100",
        "syn_many_unions_100_nowrap",
    ];

    pub struct CorpusSpec {
        pub rows: Vec<String>,
        pub config: SchemaInferenceConfig,
        pub prune: HashSet<String>,
        pub native_map: bool,
    }

    pub fn load_corpus(name: &str) -> Option<CorpusSpec> {
        let mut prune = HashSet::new();
        let native_map = false;
        let gen_rows = |n: u64, rng: &mut Rng, f: &mut dyn FnMut(&mut Rng, u64, &mut String)| {
            (0..n)
                .map(|i| {
                    let mut out = String::new();
                    f(rng, i, &mut out);
                    out
                })
                .collect::<Vec<_>>()
        };

        let (rows, config) = match name {
            "guard_clean" | "guard_first" | "guard_last" | "guard_depth" => {
                let mut fields = Vec::new();
                for i in 0..500 {
                    let key = match (name, i) {
                        ("guard_first", 0) => "#/$defs/x".to_owned(),
                        ("guard_last", 499) => "#/definitions/y".to_owned(),
                        _ => format!("field{i}"),
                    };
                    let depth = if name == "guard_depth" && i == 499 { 36 } else { 0 };
                    fields.push(format!(r#""{key}":{}1{}"#, "[".repeat(depth), "]".repeat(depth)));
                }
                let row = format!("{{{}}}", fields.join(","));
                (vec![row; 8], SchemaInferenceConfig {
                    map_threshold: 1000,
                    avro: true,
                    ..Default::default()
                })
            }
            "real_pp_claims_30" => {
                for p in ["mainsnak__string", "value__string", "value", "error"] {
                    prune.insert(p.to_string());
                }
                (
                    read_jsonl_lines("genson-cli/tests/data/claims_fixture_x30.jsonl"),
                    wikidata_claims_config(),
                )
            }
            "real_x1818_l26_wiki" => (
                read_jsonl_lines("genson-cli/tests/data/claims/x1818_L26.jsonl"),
                wikidata_claims_config(),
            ),
            "real_x1818_l26_def" => (
                read_jsonl_lines("genson-cli/tests/data/claims/x1818_L26.jsonl"),
                SchemaInferenceConfig {
                    avro: true,
                    ..Default::default()
                },
            ),
            "real_x1818_l12_wiki" => (
                read_jsonl_lines("genson-cli/tests/data/claims/x1818_L12.jsonl"),
                wikidata_claims_config(),
            ),
            "real_x1818_l12_def" => (
                read_jsonl_lines("genson-cli/tests/data/claims/x1818_L12.jsonl"),
                SchemaInferenceConfig {
                    avro: true,
                    ..Default::default()
                },
            ),
            "real_claims_pq" => {
                for p in ["mainsnak__string", "value__string", "value", "error"] {
                    prune.insert(p.to_string());
                }
                (
                    read_parquet_col("bench/data/claims.parquet", "claims"),
                    wikidata_claims_config(),
                )
            }
            "real_labels_pq_map" => (
                read_parquet_col("bench/data/labels.parquet", "labels"),
                SchemaInferenceConfig {
                    schema_uri: None,
                    map_threshold: 0,
                    wrap_root: Some("labels".to_string()),
                    avro: true,
                    ..Default::default()
                },
            ),
            "real_labels_pq_forced" => (
                read_parquet_col("bench/data/labels.parquet", "labels"),
                SchemaInferenceConfig {
                    schema_uri: None,
                    force_field_types: [("labels".to_string(), "map".to_string())].into(),
                    wrap_root: Some("labels".to_string()),
                    avro: true,
                    ..Default::default()
                },
            ),
            "real_prune_sensors" => (
                read_jsonl_lines("genson-cli/tests/data/prune_sensors.jsonl"),
                SchemaInferenceConfig {
                    avro: true,
                    ..Default::default()
                },
            ),
            "real_ddminv2" => (
                read_jsonl_lines(
                    "genson-cli/tests/data/claims/chunk_0-00024-of-00546_ddminv2_REDUCED.jsonl",
                ),
                SchemaInferenceConfig {
                    map_threshold: 20,
                    unify_maps: true,
                    avro: true,
                    ..Default::default()
                },
            ),
            "syn_sc_claims" => {
                let mut rng = Rng(0x2545_f491_4f6c_dd1d ^ "claims".len() as u64);
                let rows = gen_rows(2000, &mut rng, &mut |rng, _, out| {
                    let n = 1 + rng.popular(30);
                    claims(rng, n, out);
                });
                let mut cfg = wikidata_claims_config();
                cfg.schema_uri = Some("AUTO".to_string());
                (rows, cfg)
            }
            "syn_sc_entities" => {
                let mut rng = Rng(0x2545_f491_4f6c_dd1d ^ "entities".len() as u64);
                let rows = gen_rows(150, &mut rng, &mut entity);
                (
                    rows,
                    SchemaInferenceConfig {
                        avro: true,
                        ..Default::default()
                    },
                )
            }
            "syn_sc_labels" => {
                let mut rng = Rng(0x2545_f491_4f6c_dd1d ^ "labels".len() as u64);
                let rows = gen_rows(1000, &mut rng, &mut |rng, _, out| {
                    let n = 20 + rng.below(250);
                    label_map(rng, n, out);
                });
                (
                    rows,
                    SchemaInferenceConfig {
                        avro: true,
                        ..Default::default()
                    },
                )
            }
            "syn_sc_events" => {
                let mut rng = Rng(0x2545_f491_4f6c_dd1d ^ "events".len() as u64);
                let rows = gen_rows(20_000, &mut rng, &mut event);
                (
                    rows,
                    SchemaInferenceConfig {
                        avro: true,
                        ..Default::default()
                    },
                )
            }
            "syn_sc_narrow" => {
                let mut rng = Rng(0x2545_f491_4f6c_dd1d ^ "narrow".len() as u64);
                let rows = gen_rows(100_000, &mut rng, &mut narrow);
                (
                    rows,
                    SchemaInferenceConfig {
                        avro: true,
                        ..Default::default()
                    },
                )
            }
            "syn_sc_usual" => {
                let mut rng = Rng(0x2545_f491_4f6c_dd1d ^ "events".len() as u64);
                let rows = gen_rows(20_000, &mut rng, &mut event);
                (
                    rows,
                    SchemaInferenceConfig {
                        force_field_types: [("payload".to_string(), "map".to_string())].into(),
                        avro: true,
                        ..Default::default()
                    },
                )
            }
            "syn_wide_norewrite_2000" => {
                let mut rng = Rng(0x9182_7364_5566_7788);
                let rows = gen_rows(20, &mut rng, &mut |rng, r, out| {
                    out.push('{');
                    for f in 0..2000u64 {
                        if f > 0 {
                            out.push(',');
                        }
                        let opt = if (r + f) % 3 == 0 {
                            format!(",\"opt\":{}", f % 10)
                        } else {
                            String::new()
                        };
                        let nul = if r % 2 == 0 { "null" } else { "\"ok\"" };
                        let tag = if rng.chance(5) { "[]" } else { "[\"t\"]" };
                        let _ = write!(
                            out,
                            "\"f_{f:04}\":{{\"id\":{f},\"label\":\"v{r}\",\"flag\":{},\"note\":{nul},\"tags\":{tag}{opt}}}",
                            (f + r) % 2 == 0
                        );
                    }
                    out.push('}');
                });
                (
                    rows,
                    SchemaInferenceConfig {
                        map_threshold: 5000,
                        avro: true,
                        ..Default::default()
                    },
                )
            }
            "syn_wide_collision_500" => {
                let mut rng = Rng(0x4433_2211_aa55_6677);
                let rows = gen_rows(10, &mut rng, &mut |_rng, r, out| {
                    out.push('{');
                    for f in 0..500u64 {
                        if f > 0 {
                            out.push(',');
                        }
                        // Four distinct shapes of nested `meta` record, repeated across fields
                        // plus sanitized-name collisions (`k-0` vs `k_0`)
                        let meta = match f % 4 {
                            0 => format!("{{\"x\":{r},\"y\":\"a\"}}"),
                            1 => format!("{{\"x\":{r},\"z\":true}}"),
                            2 => format!("{{\"a\":{r}.5,\"b\":[1,2]}}"),
                            _ => format!("{{\"k\":\"v{r}\"}}"),
                        };
                        let key = if f < 250 {
                            format!("k-{f}")
                        } else {
                            format!("k_{}", f - 250)
                        };
                        let _ = write!(out, "\"{key}\":{{\"meta\":{meta},\"v\":{f}}}");
                    }
                    out.push('}');
                });
                (
                    rows,
                    SchemaInferenceConfig {
                        map_threshold: 5000,
                        avro: true,
                        ..Default::default()
                    },
                )
            }
            "syn_unify_hetero_200" => {
                let mut rng = Rng(0x1357_2468_ace0_bdf1);
                let rows = gen_rows(10, &mut rng, &mut |rng, r, out| {
                    out.push_str("{\"m\":{");
                    for k in 0..200u64 {
                        if k > 0 {
                            out.push(',');
                        }
                        let _ = write!(out, "\"k{k}\":{{\"c0\":{k},\"c1\":\"s{r}\"");
                        for j in 2..12u64 {
                            if (k + j) % 3 != 0 {
                                match j % 4 {
                                    0 => {
                                        let _ = write!(out, ",\"c{j}\":{}", rng.below(100));
                                    }
                                    1 => {
                                        let _ = write!(out, ",\"c{j}\":\"x{k}\"");
                                    }
                                    2 => {
                                        let _ = write!(out, ",\"c{j}\":{{\"sub\":{j},\"tag\":\"t\"}}");
                                    }
                                    _ => {
                                        let _ = write!(out, ",\"c{j}\":[{j},{}]", j + 1);
                                    }
                                }
                            }
                        }
                        out.push('}');
                    }
                    out.push_str("}}");
                });
                (
                    rows,
                    SchemaInferenceConfig {
                        map_threshold: 0,
                        unify_maps: true,
                        avro: true,
                        ..Default::default()
                    },
                )
            }
            "syn_deep_12_norewrite" => {
                let mut rng = Rng(0x7777_8888_9999_aaaa);
                let rows = gen_rows(50, &mut rng, &mut |_rng, r, out| {
                    fn write_depth(d: usize, r: u64, out: &mut String) {
                        if d == 0 {
                            let _ = write!(
                                out,
                                "{{\"leaf_i\":{r},\"leaf_s\":\"s{r}\",\"leaf_b\":{}}}",
                                r % 2 == 0
                            );
                            return;
                        }
                        let _ = write!(out, "{{\"lvl\":{d},\"left\":");
                        write_depth(d - 1, r, out);
                        if d <= 5 {
                            out.push_str(",\"right\":");
                            write_depth(d - 1, r + 1, out);
                        }
                        out.push('}');
                    }
                    write_depth(10, r, out);
                });
                (
                    rows,
                    SchemaInferenceConfig {
                        map_threshold: 100,
                        avro: true,
                        ..Default::default()
                    },
                )
            }
            "syn_many_unions_100" | "syn_many_unions_100_nowrap" => {
                let wrap = name == "syn_many_unions_100";
                let mut rng = Rng(0xdead_beef_cafe_1234);
                let rows = gen_rows(500, &mut rng, &mut |_rng, r, out| {
                    out.push('{');
                    for f in 0..100u64 {
                        if f > 0 {
                            out.push(',');
                        }
                        let val = match (r + f) % 6 {
                            0 => format!("{r}"),
                            1 => format!("\"str_{r}\""),
                            2 => format!("{}", r % 2 == 0),
                            3 => "null".to_string(),
                            4 => format!("{{\"nested\":{f},\"ok\":true}}"),
                            _ => format!("[{f},\"a\"]"),
                        };
                        let _ = write!(out, "\"u{f:03}\":{val}");
                    }
                    out.push('}');
                });
                (
                    rows,
                    SchemaInferenceConfig {
                        map_threshold: 500,
                        wrap_scalars: wrap,
                        avro: true,
                        ..Default::default()
                    },
                )
            }
            _ => return None,
        };

        Some(CorpusSpec {
            rows,
            config,
            prune,
            native_map,
        })
    }

    fn measured<R: Send>(f: impl FnOnce() -> R + Send) -> R {
        #[inline(never)]
        fn on_the_pool<R>(f: impl FnOnce() -> R) -> R {
            f()
        }
        rayon::ThreadPoolBuilder::new()
            .build()
            .unwrap()
            .install(|| on_the_pool(f))
    }

    fn rusage() -> (f64, f64, i64) {
        let mut ru: [i64; 18] = [0; 18];
        extern "C" {
            fn getrusage(who: i32, usage: *mut [i64; 18]) -> i32;
        }
        unsafe { getrusage(0, &mut ru) };
        let user = ru[0] as f64 + ru[1] as f64 / 1e6;
        let sys = ru[2] as f64 + ru[3] as f64 / 1e6;
        (user, sys, ru[4])
    }

    fn stages_json(runs: usize) -> String {
        #[cfg(feature = "alloc-stats")]
        {
            let recorded = genson_core::phase::take_stats();
            let stride = if runs > 0 { recorded.len() / runs } else { 0 };
            let from = recorded.len().saturating_sub(stride);
            let entries: Vec<String> = recorded[from..]
                .iter()
                .map(|s| {
                    format!(
                        "{{\"stage\":\"{}\",\"allocations\":{},\"bytes\":{},\"peak_live\":{}}}",
                        s.stage, s.allocations, s.bytes, s.peak_live
                    )
                })
                .collect();
            format!("[{}]", entries.join(","))
        }
        #[cfg(not(feature = "alloc-stats"))]
        {
            let _ = runs;
            "[]".to_string()
        }
    }

    // Callgrind toggles this symbol on one worker. Verification is a separate
    // invocation so neither schema emission nor IPC writing enters the timings.
    #[inline(never)]
    fn lifetime_window(
        spec: &CorpusSpec,
        cfg: SchemaInferenceConfig,
        norm: &NormaliseConfig,
        views: &[Option<&str>],
        pipe: bool,
        metadata: bool,
        verify: bool,
    ) -> (usize, usize, bool, Vec<u8>, Vec<u8>, Option<String>, u128) {
        use genson_core::finalise_probe::{cold_pipe, drain};
        let mut schema = Vec::new();
        let mut evidence = Vec::new();
        let mut error = None;
        let mut decoded = 0;
        let processed;
        let mut direct = false;
        if pipe {
            let config_bytes = if metadata {
                Some(serde_json::to_vec(norm).unwrap())
            } else {
                None
            };
            let result = cold_pipe(
                &spec.rows,
                views,
                cfg,
                &spec.prune,
                spec.native_map,
                norm,
                metadata,
                verify,
            )
            .unwrap();
            processed = result.processed;
            direct = result.direct;
            if verify {
                schema = result.schema.unwrap();
            } else {
                drop(std::hint::black_box(result.schema));
            }
            drop(std::hint::black_box(config_bytes));
            match result.decoded {
                Ok(data) => {
                    for (array, _, _) in &data.batches {
                        decoded += array.len();
                    }
                    if verify {
                        evidence = data.evidence();
                    }
                    drop(std::hint::black_box(data));
                }
                Err(e) => error = Some(e),
            }
        } else {
            let result = infer_json_schema_from_strings(&spec.rows, cfg).unwrap();
            processed = result.processed_count;
            if verify {
                schema = serde_json::to_vec(&result.schema).unwrap();
            }
            drop(std::hint::black_box(result));
        }
        let tail = std::time::Instant::now();
        drain();
        (
            processed,
            decoded,
            direct,
            schema,
            evidence,
            error,
            tail.elapsed().as_nanos(),
        )
    }

    fn lifetime(spec: &CorpusSpec, norm: &NormaliseConfig, consumer: &str, verify: bool) {
        let mut cfg = spec.config.clone();
        cfg.avro = consumer != "json";
        let metadata = consumer == "metadata";
        let pipe = consumer == "pipe" || metadata;
        assert!(matches!(consumer, "json" | "avro" | "pipe" | "metadata"));
        let views: Vec<_> = if pipe {
            spec.rows.iter().map(|s| Some(s.as_str())).collect()
        } else {
            Vec::new()
        };
        let pool = rayon::ThreadPoolBuilder::new().build().unwrap();
        pool.broadcast(|_| ());
        let ((processed, decoded, direct, schema, evidence, error, drain_ns), wall, cpu, rss, heap) =
            pool.install(|| {
                #[cfg(feature = "alloc-stats")]
                let start = genson_core::phase::window_start();
                let (u, s, _) = rusage();
                let t = std::time::Instant::now();
                let out = lifetime_window(spec, cfg, norm, &views, pipe, metadata, verify);
                let elapsed = t.elapsed().as_nanos();
                let (u1, s1, rss) = rusage();
                #[cfg(feature = "alloc-stats")]
                let heap = Some(genson_core::phase::window_end(start));
                #[cfg(not(feature = "alloc-stats"))]
                let heap: Option<[u64; 5]> = None;
                (
                    out,
                    elapsed,
                    ((u1 + s1 - u - s) * 1e6).round() as i64,
                    rss,
                    heap,
                )
            });
        if verify {
            if let Ok(path) = std::env::var("FINALISE_EVIDENCE") {
                fs::write(format!("{path}.schema"), &schema).unwrap();
                fs::write(format!("{path}.ipc"), &evidence).unwrap();
            }
        }
        let hash =
            |bytes: &[u8]| verify.then(|| format!("{:016x}", xxhash_rust::xxh64::xxh64(bytes, 0)));
        println!(
            "{}",
            serde_json::json!({
                "processed":processed, "decoded":decoded, "direct_arrow":direct,
                "error":error, "threads":pool.current_num_threads(), "heap":heap,
                "wall_ns":wall, "cpu_us":cpu, "rss_kib":rss, "drain_ns":drain_ns,
                "schema_hash":hash(&schema), "decode_hash":hash(&evidence),
                "schema_bytes":schema.len(), "decode_bytes":evidence.len()
            })
        );
    }

    pub fn run_main() {
        let args: Vec<String> = std::env::args().collect();
        if args.iter().any(|a| a == "--list") {
            for c in CORPORA {
                println!("{c}");
            }
            return;
        }
        let flag = |f: &str| {
            args.iter()
                .position(|a| a == f)
                .and_then(|i| args.get(i + 1))
                .map(String::as_str)
        };
        let mode = flag("--mode").unwrap_or("ladder");
        let runs: usize = flag("--runs").map_or(1, |s| s.parse().unwrap());

        if mode == "census" {
            let names: Vec<&str> = match flag("--corpus") {
                Some(c) => vec![c],
                None => CORPORA.to_vec(),
            };
            let mut entries = Vec::new();
            for name in names {
                let spec = load_corpus(name).unwrap_or_else(|| panic!("unknown corpus {name}"));
                let bytes: usize = spec.rows.iter().map(String::len).sum();
                let (builder, processed) = build_merged(&spec.rows, &spec.config).unwrap();
                let norm_cfg = NormaliseConfig {
                    empty_as_null: true,
                    coerce_string: spec.config.coerce_strings,
                    map_encoding: MapEncoding::KeyValueEntries,
                    wrap_root: spec.config.wrap_root.clone(),
                };
                let (census, receipt) = collect_census(
                    &builder,
                    &spec.config,
                    &spec.prune,
                    spec.native_map,
                    &norm_cfg,
                );
                entries.push(serde_json::json!({
                    "corpus": name,
                    "rows": spec.rows.len(),
                    "bytes": bytes,
                    "processed": processed,
                    "census": census,
                    "receipt": receipt,
                }));
            }
            println!("{}", serde_json::to_string_pretty(&entries).unwrap());
            return;
        }

        if mode == "fallback" {
            let kind = flag("--kind").unwrap_or("early_root");
            let mut props = serde_json::Map::new();
            for i in 0..2000usize {
                let v = if kind == "last_prop" && i == 1999 {
                    serde_json::json!({"type": "string", "format": "uuid"})
                } else {
                    serde_json::json!({"type": "object", "properties": {"id": {"type": "integer"}, "label": {"type": "string"}}})
                };
                props.insert(format!("f_{i:04}"), v);
            }
            let schema = match kind {
                "early_root" => serde_json::json!({
                    "type": "object",
                    "description": "exotic root trigger",
                    "properties": props,
                }),
                "last_prop" => serde_json::json!({
                    "type": "object",
                    "properties": props,
                }),
                "depth_36" => {
                    let mut deep = serde_json::json!({"type": "integer"});
                    for _ in 0..36 {
                        deep = serde_json::json!({"type": "array", "items": deep});
                    }
                    serde_json::json!({"type": "object", "properties": {"d": deep}})
                }
                "admitted_wide" => serde_json::json!({
                    "type": "object",
                    "properties": props,
                }),
                other => panic!("unknown fallback kind {other}"),
            };
            #[cfg(feature = "alloc-stats")]
            genson_core::phase::take_stats();
            let (admitted, h) = measured(|| run_fallback_schema_probe(&schema));
            let allocs: serde_json::Value = serde_json::from_str(&stages_json(1)).unwrap();
            println!(
                "{}",
                serde_json::to_string(&serde_json::json!({
                    "mode": "fallback",
                    "kind": kind,
                    "admitted": admitted,
                    "avro_hash": format!("{h:016x}"),
                    "allocs": allocs,
                }))
                .unwrap()
            );
            return;
        }

        let corpus_name = flag("--corpus").expect("--corpus NAME required");
        let spec = load_corpus(corpus_name).unwrap_or_else(|| panic!("unknown corpus {corpus_name}"));
        let bytes: usize = spec.rows.iter().map(String::len).sum();
        let norm_cfg = NormaliseConfig {
            empty_as_null: true,
            coerce_string: spec.config.coerce_strings,
            map_encoding: MapEncoding::KeyValueEntries,
            wrap_root: spec.config.wrap_root.clone(),
        };

        match mode {
            "ladder" => {
                let (builder, processed) = build_merged(&spec.rows, &spec.config).unwrap();
                let include_v = flag("--values").map_or(false, |s| s == "1");
                #[cfg(feature = "alloc-stats")]
                genson_core::phase::take_stats();

                let mut last = None;
                let mut run_timings = Vec::new();
                for _ in 0..runs {
                    let b = builder.clone();
                    let cfg = spec.config.clone();
                    let prune = spec.prune.clone();
                    let nc = norm_cfg.clone();
                    let (u0, s0, _) = rusage();
                    let t = std::time::Instant::now();
                    let receipt = measured(|| {
                        let r = run_ladder_once(&b, &cfg, &prune, spec.native_map, &nc);
                        if include_v {
                            let _ = stage_v_values_path(&b, &cfg);
                        }
                        r
                    });
                    let wall = t.elapsed().as_secs_f64();
                    let (u1, s1, _) = rusage();
                    run_timings.push(serde_json::json!({
                        "wall": wall,
                        "user": u1 - u0,
                        "sys": s1 - s0,
                        "stage_times_us": receipt.stage_times_us,
                    }));
                    last = Some(receipt);
                }
                let receipt = last.unwrap();
                let (_, _, rss_kb) = rusage();
                let allocs: serde_json::Value = serde_json::from_str(&stages_json(runs)).unwrap();
                println!(
                    "{}",
                    serde_json::to_string(&serde_json::json!({
                        "mode": "ladder",
                        "corpus": corpus_name,
                        "rows": spec.rows.len(),
                        "bytes": bytes,
                        "processed": processed,
                        "threads": rayon::current_num_threads(),
                        "peak_rss_kb": rss_kb,
                        "receipt": receipt,
                        "runs": run_timings,
                        "allocs": allocs,
                    }))
                    .unwrap()
                );
            }
            "e2e" => {
                let avro_flag = flag("--avro").map_or(spec.config.avro, |s| s == "1");
                let mut cfg = spec.config.clone();
                cfg.avro = avro_flag;
                #[cfg(feature = "alloc-stats")]
                genson_core::phase::take_stats();

                let mut run_timings = Vec::new();
                let mut last_hash = 0u64;
                let mut last_bytes = 0usize;
                let mut last_processed = 0usize;
                for _ in 0..runs {
                    let rows = &spec.rows;
                    let c = cfg.clone();
                    let (u0, s0, _) = rusage();
                    let t = std::time::Instant::now();
                    let res = measured(|| infer_json_schema_from_strings(rows, c)).unwrap();
                    let wall = t.elapsed().as_secs_f64();
                    let (u1, s1, _) = rusage();
                    let txt = serde_json::to_string(&res.schema).unwrap();
                    last_hash = xxhash_rust::xxh64::xxh64(txt.as_bytes(), 0);
                    last_bytes = txt.len();
                    last_processed = res.processed_count;
                    run_timings.push(serde_json::json!({
                        "wall": wall,
                        "user": u1 - u0,
                        "sys": s1 - s0,
                    }));
                }
                let (_, _, rss_kb) = rusage();
                let allocs: serde_json::Value = serde_json::from_str(&stages_json(runs)).unwrap();
                println!(
                    "{}",
                    serde_json::to_string(&serde_json::json!({
                        "mode": "e2e",
                        "avro": avro_flag,
                        "corpus": corpus_name,
                        "rows": spec.rows.len(),
                        "bytes": bytes,
                        "processed": last_processed,
                        "schema_hash": format!("{last_hash:016x}"),
                        "schema_bytes": last_bytes,
                        "threads": rayon::current_num_threads(),
                        "peak_rss_kb": rss_kb,
                        "runs": run_timings,
                        "allocs": allocs,
                    }))
                    .unwrap()
                );
            }
            "verify" | "lifetime" | "cold_pipe" | "cand_cold_pipe" => {
                assert_eq!(runs, 1, "use fresh processes for lifetime runs");
                let mut spec = spec;
                spec.native_map = flag("--native") == Some("1");
                let mut norm_cfg = norm_cfg;
                if spec.native_map {
                    norm_cfg.map_encoding = MapEncoding::Mapping;
                }
                lifetime(&spec, &norm_cfg, flag("--consumer").unwrap_or("pipe"), mode != "lifetime");
            }
            "cand_ladder" => {
                let (builder, processed) = build_merged(&spec.rows, &spec.config).unwrap();
                #[cfg(feature = "alloc-stats")]
                genson_core::phase::take_stats();

                let mut last = None;
                let mut run_timings = Vec::new();
                for _ in 0..runs {
                    let b = builder.clone();
                    let cfg = spec.config.clone();
                    let prune = spec.prune.clone();
                    let nc = norm_cfg.clone();
                    let (u0, s0, _) = rusage();
                    let t = std::time::Instant::now();
                    let receipt =
                        measured(|| run_candidate_ladder_once(&b, &cfg, &prune, spec.native_map, &nc));
                    let wall = t.elapsed().as_secs_f64();
                    let (u1, s1, _) = rusage();
                    run_timings.push(serde_json::json!({
                        "wall": wall,
                        "user": u1 - u0,
                        "sys": s1 - s0,
                        "stage_times_us": receipt.stage_times_us,
                    }));
                    last = Some(receipt);
                }
                let receipt = last.unwrap();
                let (_, _, rss_kb) = rusage();
                let allocs: serde_json::Value = serde_json::from_str(&stages_json(runs)).unwrap();
                println!(
                    "{}",
                    serde_json::to_string(&serde_json::json!({
                        "mode": "cand_ladder",
                        "corpus": corpus_name,
                        "rows": spec.rows.len(),
                        "bytes": bytes,
                        "processed": processed,
                        "threads": rayon::current_num_threads(),
                        "peak_rss_kb": rss_kb,
                        "receipt": receipt,
                        "runs": run_timings,
                        "allocs": allocs,
                    }))
                    .unwrap()
                );
            }
            other => panic!("unknown mode {other}"),
        }
    }
}

#[cfg(feature = "finalise-bench")]
fn main() {
    bench_impl::run_main();
}
