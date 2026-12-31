use super::{infer_in_place, infer_json_schema_from_strings, SchemaInferenceConfig};

/// A small deterministic generator (xorshift), so the cases are the same on every run.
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

    fn one<'a, T: ?Sized>(&mut self, items: &[&'a T]) -> &'a T {
        items[self.below(items.len() as u64) as usize]
    }
}

/// Keys: few, so that rows share them and objects repeat them, some the configs name, one
/// that is another escaped.
const KEYS: [&str; 12] = [
    "a", "b", "c", "\\u0061", "é", "mainsnak", "datavalue", "qualifiers", "type", "required", "",
    "7",
];
const SCALARS: [&str; 14] = [
    "null", "null", "true", "1", "-3", "2.5", "1e3", "\"s\"", "\"\\u00e9{\"", "\"\"",
    "9223372036854775807", "9223372036854775808", "123456789012345678901234567890", "{}",
];

fn value(rng: &mut Rng, depth: u32, out: &mut String) {
    let pick = if depth == 0 { 0 } else { rng.below(10) };
    match pick {
        0..=3 => out.push_str(rng.one(&SCALARS)),
        4 => out.push_str(rng.one(&["{}", "[]", "[{}]", "[[]]"])),
        5..=7 => object(rng, depth, out),
        _ => {
            let long = rng.chance(6);
            let n = if long { 10 + rng.below(4) } else { rng.below(4) };
            out.push('[');
            for i in 0..n {
                if i > 0 {
                    out.push(',');
                }
                value(rng, depth - 1, out);
            }
            out.push(']');
        }
    }
}

fn object(rng: &mut Rng, depth: u32, out: &mut String) {
    // Now and then a wide one, whose keys are found by hash
    let wide = rng.chance(25);
    let n = if wide { 14 + rng.below(80) } else { rng.below(6) };
    out.push('{');
    for i in 0..n {
        if i > 0 {
            out.push_str(if rng.chance(5) { " , " } else { "," });
        }
        let key = match wide {
            true => format!("k{}", if rng.chance(8) { rng.below(100) } else { i }),
            false => rng.one(&KEYS).to_string(),
        };
        out.push_str(&format!("\"{key}\":"));
        value(rng, if wide { 0 } else { depth.saturating_sub(1) }, out);
    }
    out.push('}');
}

fn random_config(rng: &mut Rng) -> SchemaInferenceConfig {
    let mut config = SchemaInferenceConfig {
        delimiter: [None, Some(b'\n')][rng.below(2) as usize],
        ignore_outer_array: rng.chance(2),
        schema_uri: [None, Some("AUTO"), Some("NULL"), Some("urn:x")][rng.below(4) as usize]
            .map(String::from),
        map_threshold: [0, 1, 3, 20][rng.below(4) as usize],
        map_max_required_keys: [None, Some(0), Some(2)][rng.below(3) as usize],
        unify_maps: rng.chance(2),
        wrap_scalars: !rng.chance(3),
        coerce_strings: rng.chance(4),
        no_root_map: rng.chance(2),
        wrap_root: [None, Some("root"), Some("a"), Some("q\"{")][rng.below(4) as usize]
            .map(String::from),
        max_builders: [None, Some(1), Some(3)][rng.below(3) as usize],
        ..Default::default()
    };
    if rng.chance(3) {
        config.no_unify.insert("qualifiers".to_string());
    }
    if rng.chance(3) {
        config.force_scalar_promotion.insert("datavalue".to_string());
    }
    if rng.chance(3) {
        let record = ("mainsnak".to_string(), "record".to_string());
        config.force_field_types.extend([record.clone()]);
        config.force_parent_field_types.extend([record]);
    }
    #[cfg(feature = "avro")]
    {
        config.avro = rng.chance(3);
    }
    config
}

fn shipped(rows: &[String], config: &SchemaInferenceConfig) -> Result<String, String> {
    infer_json_schema_from_strings(rows, config.clone()).map(|result| result.schema.to_string())
}

/// The in-place schema, where rows are read so, and the shipped one (or its error).
fn both(
    rows: &[String],
    config: &SchemaInferenceConfig,
    threads: usize,
) -> (Option<String>, Result<String, String>) {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(|| {
        let in_place = infer_in_place(rows, config).map(|schema| schema.to_string());
        (in_place, shipped(rows, config))
    })
}

/// Assert that rows are read in place, to the shipped schema, on any number of threads.
fn assert_same(rows: &[String], config: &SchemaInferenceConfig) {
    for threads in [1, 2, 4] {
        let (in_place, shipped) = both(rows, config, threads);
        assert_eq!(in_place.map(Ok), Some(shipped), "{threads} threads");
    }
}

fn repeated(rows: &[&str], times: usize) -> Vec<String> {
    let all = std::iter::repeat_n(rows, times).flatten();
    all.map(|row| row.to_string()).collect()
}

fn ndjson() -> SchemaInferenceConfig {
    SchemaInferenceConfig {
        delimiter: Some(b'\n'),
        ..Default::default()
    }
}

/// Random rows under random configs: where rows are read in place, the schema is the shipped
/// one, key order included; where the shipped path raises an error, they never are.
#[test]
fn test_in_place_matches_shipped() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let n = if cfg!(debug_assertions) { 1500 } else { 12_000 };
    let mut compared = 0;
    for case in 0..n {
        let depth = 1 + rng.below(4) as u32;
        let rows: Vec<String> = (0..10 + rng.below(40))
            .map(|_| {
                let mut row = String::new();
                match rng.below(60) {
                    0 => row.push_str("  \t"),
                    1 => row.push_str("{}"),
                    _ => object(&mut rng, depth, &mut row),
                }
                row
            })
            .collect();
        let config = random_config(&mut rng);
        let (in_place, shipped) = both(&rows, &config, [1, 2, 4][rng.below(3) as usize]);
        if let Some(in_place) = in_place {
            compared += 1;
            assert_eq!(Ok(in_place), shipped, "case {case}: {config:?}\n{rows:#?}");
        }
    }
    assert!(compared > n / 3, "{compared} of {n} compared");
}

/// A list beside an object: the one a row put there first comes first, but an object that
/// is bare at the end of the row that brought both comes last.
#[test]
fn test_order_of_list_and_object() {
    for rows in [
        [r#"{"l":[{"x":{}},{"x":[1]}]}"#, r#"{"l":[{"x":{"a":1}}]}"#],
        [r#"{"l":[{"x":{}},{"x":[1]},{"x":{"a":1}}]}"#, r#"{"l":[]}"#],
        [r#"{"l":[{"x":[1]},{"x":{}},{"x":{"a":1}}]}"#, r#"{"l":[]}"#],
        [r#"{"l":[{"x":{}}]}"#, r#"{"l":[{"x":[1]},{"x":{"a":1}}]}"#],
        [r#"{"l":[{"x":[]}]}"#, r#"{"l":[{"x":{}},{"x":{"a":1}}]}"#],
        [r#"{"l":[{"x":{}},{"x":[]}]}"#, r#"{"l":[{"x":{}}]}"#],
    ] {
        // Once at the start of the rows, where one block reads both, and repeated
        for times in [1, 8] {
            let mut rows = repeated(&rows, times);
            rows.resize(rows.len().max(48), r#"{"l":[]}"#.to_string());
            for wrap_scalars in [true, false] {
                let config = SchemaInferenceConfig { wrap_scalars, ..ndjson() };
                assert_same(&rows, &config);
            }
        }
    }
}

/// A long list is refused where it puts a list at a place where its row had put an object (or
/// the reverse), not for what other rows held there.
#[test]
fn test_long_lists() {
    let list = |item: &str| format!(r#"{{"l":[{}]}}"#, [item; 12].join(","));
    let apart = [list(r#"{"x":{}}"#), list(r#"{"x":[]}"#), list(r#"{"x":{"a":1}}"#)];
    let apart: Vec<&str> = apart.iter().map(String::as_str).collect();
    assert_same(&repeated(&apart, 6), &ndjson());
    let mixed = list(r#"{"x":{}},{"x":[]}"#);
    assert_eq!(infer_in_place(&repeated(&[&mixed], 12), &ndjson()), None);
}

/// `required` across blocks: keys missing from one object of many, wide objects, keys given
/// twice, and objects first seen late.
#[test]
fn test_required() {
    let wide = |skip: usize| {
        let members: Vec<String> = (0..150)
            .filter(|i| *i != skip)
            .map(|i| format!(r#""k{i}":{{"v":{i}}}"#))
            .collect();
        format!("{{{}}}", members.join(","))
    };
    let mut rows: Vec<String> = (0..60).map(|_| wide(usize::MAX)).collect();
    rows[37] = wide(3);
    rows[59] = wide(149);
    let config = SchemaInferenceConfig { map_threshold: 1000, ..ndjson() };
    assert_same(&rows, &config);
    let required = &infer_in_place(&rows, &config).unwrap()["required"];
    assert_eq!(required.as_array().unwrap().len(), 148);
    // Objects of up to 64 keys and of more, one in another, any of whose keys can be missing
    for keys in [1, 63, 64, 65, 130] {
        let object = |skip: usize, first: &str| {
            let members = (0..keys).rev().filter(|i| *i != skip);
            let members: String = members.map(|i| format!(r#","k{i}":1"#)).collect();
            format!(r#"{{"first":{first}{members}}}"#)
        };
        for skip in [0, keys / 2, keys - 1, keys] {
            let mut rows = vec![object(keys, &object(keys, "1")); 12];
            rows[5] = object(skip, &object(keys - 1, "2.5"));
            assert_same(&rows, &config);
        }
    }
    let twice = [
        r#"{"a":1,"b":{"x":1},"a":"s","b":{"y":2}}"#,
        r#"{"b":{"x":1,"y":null},"a":2.5}"#,
    ];
    assert_same(&repeated(&twice, 8), &ndjson());
    let mut late = repeated(&[r#"{"a":1}"#], 30);
    late.push(r#"{"a":1,"n":{"x":1}}"#.to_string());
    late.push(r#"{"a":1,"n":{"x":1,"y":1}}"#.to_string());
    assert_same(&late, &ndjson());
}

/// Random maps from ids, whose values are of a few shapes, of ever new ones, or both: keys that
/// never come back, that come back a few times, that change shape when they do, late or in
/// another block.
#[test]
fn test_maps_from_ids_match_shipped() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let n = if cfg!(debug_assertions) { 150 } else { 1500 };
    let mut compared = 0;
    for case in 0..n {
        let mut shapes = Vec::new();
        for _ in 0..1 + rng.below(5) {
            let mut shape = String::new();
            value(&mut rng, 1 + case % 4, &mut shape);
            shapes.push(shape);
        }
        // Of the values, one in `odd` is of a shape of its own
        let odd = [2, 20, 400][rng.below(3) as usize];
        let ids = [5, 60, 1000, 1 << 40][rng.below(4) as usize];
        let width = 1 + rng.below(12);
        let late = rng.chance(2);
        let len = 10 + rng.below(if case % 10 == 0 { 1500 } else { 150 });
        let rows: Vec<String> = (0..len)
            .map(|i| {
                let mut row = "{\"m\":{".to_string();
                for j in 0..rng.below(width + 1) {
                    row.push_str(if j > 0 { "," } else { "" });
                    row.push_str(&format!("\"Q{}\":", rng.below(ids)));
                    if rng.chance(odd) && (!late || i + 5 > len) {
                        value(&mut rng, 1 + case % 4, &mut row);
                    } else {
                        row.push_str(&shapes[rng.below(shapes.len() as u64) as usize]);
                    }
                }
                row.push_str("}}");
                row
            })
            .collect();
        let config = random_config(&mut rng);
        let (in_place, shipped) = both(&rows, &config, [1, 2, 4][rng.below(3) as usize]);
        if let Some(in_place) = in_place {
            compared += 1;
            assert_eq!(Ok(in_place), shipped, "case {case}: {config:?}\n{:#?}", &rows[..10]);
        }
    }
    assert!(compared > n / 3, "{compared} of {n} compared");
}

/// Values whose shapes are nearly all their own stop being read as shapes to share, and what
/// was shared until then is still read right when its keys come back.
#[test]
fn test_shapes_that_are_not_shared() {
    let own = |i: usize| {
        let bits = (0..12).filter(|b| i >> b & 1 == 1);
        let fields: Vec<String> = bits.map(|b| format!(r#""f{b}":[{{"x":{b}}}]"#)).collect();
        format!("{{{}}}", fields.join(","))
    };
    let mut rows = repeated(&[r#"{"m":{"q":{"l":[{"y":{}},{"y":[1]}]},"r":{"z":{"w":1}}}}"#], 3);
    rows.extend((0..4000).map(|i| format!(r#"{{"m":{{"d{i}":{}}}}}"#, own(i))));
    rows.push(r#"{"m":{"q":{"l":[{"y":{"a":1}}]},"r":{"z":{"w":"s","v":null}}}}"#.to_string());
    for unify_maps in [true, false] {
        assert_same(&rows, &SchemaInferenceConfig { unify_maps, ..ndjson() });
    }
}

/// Every row brings keys of its own, each a record: read in place, however wide the records,
/// large the rows and whatever they hold beside them, on few threads and on many.
#[test]
fn test_map_churn() {
    // `keys` keys in all, `ids` of them a row, each a record of `fields` of `value`
    let maps = |rows: usize, keys: usize, ids: usize, fields: usize, value: &str, rest: &str| {
        let fields: Vec<String> = (0..fields)
            .map(|f| format!(r#""f{f}":{value}"#))
            .collect();
        let record = fields.join(",");
        let row = |i: usize| {
            let members: Vec<String> = (0..ids)
                .map(|j| format!(r#""d_{}":{{{record}}}"#, (i * ids + j) % keys))
                .collect();
            format!(r#"{{"m":{{{}}},"s":[{rest}]}}"#, members.join(","))
        };
        (0..rows).map(row).collect::<Vec<_>>()
    };
    let text = format!(r#""{}""#, "x".repeat(100));
    let shared = [r#"{"a":1}"#].repeat(9).join(",");
    for unify_maps in [true, false] {
        let config = SchemaInferenceConfig {
            unify_maps,
            ..ndjson()
        };
        let own = usize::MAX;
        for rows in [
            maps(1000, own, 12, 20, "1", ""),
            maps(1000, own, 12, 20, &text, &shared),
            maps(1000, own, 12, 20, "[1,2,3,4,5,6,7,8,9]", ""),
            maps(12, own, 1000, 20, "[1]", ""),
        ] {
            assert_same(&rows, &config);
        }
        let (in_place, shipped) = both(&maps(160, own, 12, 20, "1", ""), &config, 16);
        assert_eq!(in_place.map(Ok), Some(shipped));
        assert_same(&maps(15, own, 12, 20, "1", ""), &config);
        assert_same(&maps(2000, own, 12, 3, "1", &shared), &config);
        assert_same(&maps(1000, 100, 12, 20, "1", ""), &config);
    }
}

/// What the usual paths are left to: a field forced to be a map, debugging, few strings,
/// other delimiters, and rows they reject, whose errors are theirs.
#[test]
fn test_left_to_the_usual_paths() {
    let rows = repeated(&[r#"{"m":{"a":1}}"#], 12);
    assert!(infer_in_place(&rows, &ndjson()).is_some());
    let force = |t: &str| SchemaInferenceConfig {
        force_field_types: [("m".to_string(), t.to_string())].into(),
        ..ndjson()
    };
    assert!(infer_in_place(&rows, &force("record")).is_some());
    let debug = SchemaInferenceConfig { debug: true, ..ndjson() };
    let semicolon = SchemaInferenceConfig { delimiter: Some(b';'), ..ndjson() };
    for config in [force("map"), debug, semicolon] {
        assert_eq!(infer_in_place(&rows, &config), None);
    }
    assert_eq!(infer_in_place(&rows[..9], &ndjson()), None);
    assert_eq!(infer_in_place::<String>(&[], &ndjson()), None);
    assert_eq!(infer_in_place(&repeated(&[" "], 12), &ndjson()), None);
    for bad in ["{\"a\":", "{\"a\":01}", "[1]", "3", "{} {}", "{}\n{}", "{\"a\":1e999}"] {
        let mut rows = rows.clone();
        rows[7] = bad.to_string();
        assert_eq!(infer_in_place(&rows, &ndjson()), None, "{bad}");
    }
}
