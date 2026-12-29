// Append to summary.rs in a disposable archive only. Exercise both sinks
// and an independent JSON parser on inputs without unsupported numeric values.
#[test]
fn reader_grammar_sweep() {
    let mut checked = 0;
    let mut valid = 0;
    let mut tokens = Vec::new();
    let mut compare = |text: &str| {
        let reference = serde_json::from_str::<serde_json::Value>(text).is_ok();
        let tape = crate::tape::lex(text, &mut tokens).is_ok();
        let mut summary = Summary::new();
        let in_place = summary.ingest_row_text(text, summary.root).is_ok();
        assert_eq!(tape, reference, "tape {text:?}");
        assert_eq!(in_place, reference, "summary {text:?}");
        checked += 1;
        valid += usize::from(reference);
    };
    for depth in [1, 2, 126, 127, 128] {
        compare(&format!("{}0{}", "[ ".repeat(depth), " ]".repeat(depth)));
        compare(&format!(
            "{}0{}",
            "{\"a\":".repeat(depth),
            "}".repeat(depth)
        ));
    }
    let gaps = ["", " ", "\t", "\r\n", " \t\r\n ", "\u{b}", "\u{a0}"];
    for left in gaps {
        for right in gaps {
            for middle in [",", ",,", ":", "", ";"] {
                for (open, first, other, close) in [
                    ("[", "1.5", "[true]", "]"),
                    ("{", "\"a\":1", "\"b\":{}", "}"),
                    ("{", "\"😀\":0", r#""\uD83D\uDE00":null"#, "}"),
                ] {
                    let text =
                        format!("{open}{left}{first}{right}{middle}{left}{other}{right}{close}");
                    compare(&text);
                    for (i, _) in text.char_indices() {
                        compare(&text[..i]);
                    }
                }
            }
        }
    }
    for n in 1..=36 {
        let whole = "7".repeat(n);
        for suffix in ["", ".", ".0", ".5e-2", "e", "E-2", "e+", ".a", "_", "😀"] {
            for pad in 0..=9 {
                let spaces = " ".repeat(pad);
                compare(&format!("[{whole}{suffix}{spaces}]"));
                compare(&format!("{{\"n\":{whole}{suffix}{spaces},\"z\":true}}"));
            }
        }
        for c in (0u8..=127).map(char::from) {
            compare(&format!("[{whole}{c}0,0,0,0,0,0]"));
        }
    }
    eprintln!("reader grammar cases {checked}, valid {valid}");
}
