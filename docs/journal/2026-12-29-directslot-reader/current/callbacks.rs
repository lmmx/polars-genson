// A test-only sink observes all callbacks, including partial reads on refusal.
// Value IDs are positions in the event log. Keep them to verify parentage.
use crate::{before_tape, tape};
use Event::*;

#[derive(Debug, PartialEq)]
enum Event {
    Null,
    Bool(bool),
    Str(u32, u32, bool),
    Num(u32, u32, bool),
    OpenArray,
    Item(usize, usize),
    CloseArray(usize, u32),
    OpenMap,
    Key(usize, u32, u32, bool),
    Field(usize, usize),
    CloseMap(usize, u32, bool),
}

#[derive(Debug, Default)]
struct Log<const FAST: bool> {
    events: Vec<Event>,
    refuse: Option<usize>,
}

impl<const FAST: bool> Log<FAST> {
    fn push(&mut self, event: Event) -> usize {
        let i = self.events.len();
        self.events.push(event);
        i
    }
}

macro_rules! observe {
    ($module:ident $(, $config:ident)*) => {
        impl<const FAST: bool> $module::Sink for Log<FAST> {
            $(const $config: bool = FAST;)*
            type Value = usize;
            type List = usize;
            type Object = usize;
            fn null(&mut self) -> usize { self.push(Null) }
            fn boolean(&mut self, x: bool) -> usize { self.push(Bool(x)) }
            fn string(&mut self, s: u32, e: u32, escaped: bool) -> usize {
                self.push(Str(s, e, escaped))
            }
            fn number(&mut self, s: u32, e: u32, short: bool) -> Result<usize, $module::Invalid> {
                let i = self.push(Num(s, e, short));
                if self.refuse == Some(i) { Err($module::Invalid) } else { Ok(i) }
            }
            fn open_list(&mut self) -> usize { self.push(OpenArray) }
            fn item(&mut self, list: &mut usize, value: usize) {
                self.push(Item(*list, value));
            }
            fn close_list(&mut self, list: usize, n: u32) -> Result<usize, $module::Invalid> {
                let i = self.push(CloseArray(list, n));
                if self.refuse == Some(i) { Err($module::Invalid) } else { Ok(i) }
            }
            fn open_object(&mut self) -> usize { self.push(OpenMap) }
            fn key(&mut self, obj: &mut usize, s: u32, e: u32, escaped: bool) {
                self.push(Key(*obj, s, e, escaped));
            }
            fn member(&mut self, obj: &mut usize, value: usize) {
                self.push(Field(*obj, value));
            }
            fn close_object(&mut self, obj: usize, n: u32, esc: bool) -> usize {
                self.push(CloseMap(obj, n, esc))
            }
        }
    };
}

observe!(before_tape);
observe!(tape, TABLE_WHITESPACE, WORD_DIGITS);

#[derive(Default, Debug)]
struct Coverage {
    rows: usize,
    accepted: usize,
    callbacks: usize,
    numeric_refusals: usize,
    list_refusals: usize,
}

fn compare<const FAST: bool>(
    row: &str,
    old: &[Event],
    result: Option<usize>,
    refuse: Option<usize>,
) {
    let mut sink = Log::<FAST> {
        refuse,
        ..Default::default()
    };
    assert_eq!(tape::read(row, &mut sink).ok(), result, "{row:?}");
    assert_eq!(old, sink.events, "{row:?}");
}

fn verify(row: &str, total: &mut Coverage) {
    let mut old = Log::<false>::default();
    let result = before_tape::read(row, &mut old).ok();
    total.rows += 1;
    total.callbacks += old.events.len();
    total.accepted += usize::from(result.is_some());
    compare::<true>(row, &old.events, result, None);
    compare::<false>(row, &old.events, result, None);
    for (i, event) in old.events.iter().enumerate() {
        match event {
            Num(..) => total.numeric_refusals += 1,
            CloseArray(..) => total.list_refusals += 1,
            _ => continue,
        }
        let mut stopped = Log::<false> {
            refuse: Some(i),
            ..Default::default()
        };
        assert!(before_tape::read(row, &mut stopped).is_err());
        assert_eq!(stopped.events, old.events[..=i]);
        compare::<true>(row, &stopped.events, None, Some(i));
        compare::<false>(row, &stopped.events, None, Some(i));
    }
}

#[test]
fn every_callback() {
    let mut total = Coverage::default();
    let mut trials = vec![
        r#"{"": [1,2.3,-4.50e+2,null], "": [{"x":0.1,"y":22},[]]}"#.to_owned(),
        r#"[{},[],true, false, -0, -0.0, -0E+3, 0.5, "é😀\t",{"\u0000":"\uD834\uDD1E"}]"#
            .to_owned(),
        r#"{"\u006b":1,"k":1.25,"k": [123456, -0.00005, 123.4567, -0.0e-1]}"#.to_owned(),
        r#"[9223372036854775807, -9223372036854775808, 9999999999999999999]"#.to_owned(),
        r#"[ [1.2, 3], {"q":[[0.7], 1e9, {"n":7}], "q":null}, false]"#.to_owned(),
    ];
    for n in [1, 6, 7, 8, 17, 18, 19, 296, 298, 299, 300, 301, 308, 309] {
        trials.push(format!(
            "[{}.3, -0.{}1, 123e308]",
            "9".repeat(n),
            "0".repeat(n)
        ));
    }
    for source in &trials {
        verify(source, &mut total);
        for (i, c) in source.char_indices() {
            let left = &source[..i];
            let right = &source[i + c.len_utf8()..];
            verify(left, &mut total);
            for replace in [
                "", " ", "\t", "\n", "\r", "\u{b}", ":", ",", "[", "}", "]", "0", ".", "e", "-",
                "+", "\\", "é", "\u{0}", ",null,", "\r \n,\t",
            ] {
                let modified = format!("{left}{replace}{right}");
                verify(&modified, &mut total);
            }
        }
    }
    for n in [125, 126, 127, 128, 129] {
        for pattern in [0, 1, 2] {
            let mut source = "1.25".to_owned();
            for i in 0..n {
                source = if pattern == 0 || (pattern == 2 && i % 2 == 0) {
                    format!("[ {source} ]")
                } else {
                    format!("{{ \"k\" : {source} }}")
                };
            }
            let prior = total.accepted;
            verify(&source, &mut total);
            assert_eq!(total.accepted - prior, usize::from(n <= 127));
        }
    }
    assert!(total.numeric_refusals > 10_000 && total.list_refusals > 100);
    eprintln!("{total:?}");
}
