// Compile together with the exact short_number function from the experiment.
// Its caller has checked the first digit is nonzero and consumed any sign.
fn oracle(word: &[u8; 8]) -> Option<(usize, bool)> {
    let mut at = 1;
    while word.get(at)?.is_ascii_digit() {
        at += 1;
    }
    let mut integer = true;
    if word[at] == b'.' {
        integer = false;
        at += 1;
        if !word.get(at)?.is_ascii_digit() {
            return None;
        }
        while word.get(at)?.is_ascii_digit() {
            at += 1;
        }
    }
    if !matches!(word[at], b',' | b']' | b'}' | 32 | 9 | 10 | 13) {
        return None;
    }
    Some((at, integer))
}

#[test]
fn suffix_classes_in_every_lane() {
    let classes = [b'0', b'9', b'.', b'E', b'e', b',', 0x80, 0xff];
    for first in [b'1', b'9'] {
        for bits in 0usize..(1 << 21) {
            let mut word = [first; 8];
            for i in 0..7 {
                word[i + 1] = classes[(bits >> (3 * i)) & 7];
            }
            assert_eq!(short_number(word), oracle(&word), "{word:?}");
        }
    }
}
