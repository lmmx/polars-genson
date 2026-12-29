/// Alternate value kinds at the same wide slots, including a duplicate reached
/// by its escaped spelling. A previous value never determines the next type.
#[test]
fn wide_keys_change_type_and_order() {
    let values = [
        "null",
        "false",
        "true",
        "-12",
        "0.015",
        "1e+3",
        r#""\u0061""#,
        "[]",
        "[1,null]",
        "{}",
        r#"{"q":1}"#,
        r#"[{"r":false}]"#,
    ];
    let cfg = SchemaInferenceConfig {
        map_threshold: 1000,
        ..ndjson()
    };
    for width in [15, 16, 17, 63, 64, 65, 81] {
        let rows = (0..72)
            .map(|row| {
                let mut fields = (0..width)
                    .map(|j| (j + row * 7) % width)
                    .filter(|&k| k == 0 || (row + k) % 11 != 0)
                    .map(|k| format!(r#""k{k}": {}"#, values[(k + row) % values.len()]))
                    .collect::<Vec<_>>();
                fields.push(r#""\u006b0":true"#.into());
                format!("{{ {} }}", fields.join(" , "))
            })
            .collect::<Vec<_>>();
        assert_same(&rows, &cfg);
    }
}

#[test]
fn malformed_value_after_repeated_keys_refuses_the_block() {
    let cfg = ndjson();
    for bad in [
        "",
        "nul",
        "nullx",
        "truee",
        "fals",
        "01",
        "1.",
        "1e-",
        "+2",
        "-",
        "1e400",
        r#""\uD800""#,
        r#""\uDC00""#,
        r#""\q""#,
        "\"a\tb\"",
        "[1,]",
        "{,}",
    ] {
        let mut rows = repeated(&[r#"{"a":1,"b":null}"#], 48);
        rows[46] = format!(r#"{{"a":1,"b":{bad}}}"#);
        assert!(infer_in_place(&rows, &cfg).is_none(), "{bad:?}");
    }
}
