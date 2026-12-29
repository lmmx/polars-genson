// Only used by differential.sh. Compare token offsets, flags, order, number
// classification, slots and all other Summary fields, including on refusal.
use super::{before, summary};
use crate::{before_tape, tape};

#[derive(Default, Debug)]
struct Counts {
    groups: usize,
    rows: usize,
    accepted: usize,
    tape_ok: usize,
}

fn check(rows: &[String], count: &mut Counts) {
    let mut old_tokens = Vec::new();
    let mut new_tokens = Vec::new();
    for row in rows {
        let a = before_tape::lex(row, &mut old_tokens).is_ok();
        let b = tape::lex(row, &mut new_tokens).is_ok();
        assert_eq!(a, b, "{row:?}");
        assert_eq!(
            format!("{old_tokens:?}"),
            format!("{new_tokens:?}"),
            "{row:?}"
        );
        count.tape_ok += usize::from(a);
        count.rows += 1;
    }
    let a = before::replay_state(rows);
    let b = summary::replay_state(rows);
    assert_eq!(format!("{a:?}"), format!("{b:?}"), "{rows:?}");
    count.groups += 1;
    count.accepted += usize::from(a.1);
}

#[test]
fn numeric_terminators() {
    let mut count = Counts::default();
    for n in [
        1, 2, 5, 6, 7, 8, 9, 17, 18, 19, 20, 296, 297, 298, 299, 300, 301, 307, 308, 309,
    ] {
        for sign in ["", "-"] {
            let whole = format!("{sign}{}", "9".repeat(n));
            for suffix in [
                "", ".", ".0", ".00001", ".1E", ".2E+03", "e0", "e+", "e-360", "E308", "e309",
                ".e7",
            ] {
                for gap in ["", " ", "\r\n", "\u{b}", "\t", "😀"] {
                    for row in [
                        format!("{whole}{suffix}{gap}"),
                        format!(r#"{{"k":{whole}{suffix}{gap},"k":2,"a":[false]}}"#),
                        format!("[{whole}{suffix}{gap},0,0,0,0,0]"),
                        format!("[{sign}0.{}1{suffix}{gap},0,0,0,0]", "0".repeat(n)),
                    ] {
                        check(&[row], &mut count);
                    }
                }
            }
        }
    }
    for prefix in ["0", "-0", "-1", "19", "9.2", "-9.85", "12.3", "1234567"] {
        for byte in 0..=u8::MAX {
            for pad in 0..=8 {
                let mut text = format!("[{prefix}{}", char::from(byte));
                text.push_str(&" ".repeat(pad));
                text.push_str(",2,null]");
                check(&[text], &mut count);
            }
        }
    }
    assert!(count.accepted > 1000 && count.tape_ok < count.rows);
    eprintln!("numeric {count:?}");
}

#[test]
fn state_after_key_permutations() {
    let mut count = Counts::default();
    let mut state = 0xd17e_c750_1234_5678u64;
    let mut next = |m: usize| {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 32) as usize % m
    };
    let values = [
        "1",
        "2.5",
        "1e2",
        "null",
        "false",
        "[]",
        "{}",
        r#"{"s":12}"#,
        r#"[{},[],{"s":1.2}]"#,
        r#""😀""#,
        "9223372036854775808",
        "-0.0",
    ];
    let gaps = ["", " ", "\t", "\n", "\r\n "];
    for width in [1, 15, 16, 17, 31, 32, 63, 64, 65, 80, 128, 257] {
        for group in 0..24 {
            let mut order = (0..width).collect::<Vec<_>>();
            let mut rows = Vec::new();
            for step in 0..12 {
                if step != 0 && step % 3 != 0 {
                    for i in (1..width).rev() {
                        order.swap(i, next(i + 1));
                    }
                }
                let mut fields = Vec::new();
                for &idx in &order {
                    if step > 0 && next(6) == 0 {
                        continue;
                    }
                    let gap = gaps[next(gaps.len())];
                    let val = values[next(values.len())];
                    let key = if next(4) == 0 { r"\u006b" } else { "k" };
                    fields.push(format!(r#"{gap}"{key}{idx}"{gap}:{gap}{val}{gap}"#));
                    if next(11) == 0 {
                        fields.push(format!(r#""k{idx}":[-1.25]"#));
                    }
                }
                rows.push(format!("{{{}}}", fields.join(",")));
            }
            if group % 2 == 0 {
                rows.push(r#"{"k1":1.2, "k1": [3, ]}"#.to_string());
            }
            check(&rows, &mut count);
        }
    }
    assert_eq!(count.groups, 288);
    assert_eq!(count.accepted, 144);
    eprintln!("keys {count:?}");
}
