//! Opt-in research laboratory for discovering fundamentally cheaper exact
//! intermediate representations (IRs) for general JSON schema inference.
//!
//! Strictly gated behind `--features exact-ir`; zero impact on default builds
//! or shipped code paths.

pub mod c6_ctor;
pub mod census;
pub mod constructors;
pub mod consumer;
pub mod pr336_summary;

/// Numeric classification matching `interned::number_kind` (`false` = i64 integer,
/// `true` = f64 number, `Err(())` = out-of-range / simd-json unsupported fallback).
#[inline]
pub(crate) fn classify_long_number(text: &str) -> Result<bool, ()> {
    let integer = !text.contains(['.', 'e', 'E']);
    if integer {
        if text.starts_with('-') {
            return text.parse::<i64>().map(|_| false).map_err(|_| ());
        }
        return Ok(text.parse::<i64>().is_err());
    }
    match text.parse::<f64>() {
        Ok(f) if f.abs() < 1e308 => Ok(true),
        _ => Err(()),
    }
}

/// Mirror of `interned::read_whole` for non-NDJSON brace-splitting check.
#[inline]
pub(crate) fn read_whole_doc(text: &str, wrapped: bool) -> bool {
    let text = text.trim_end().as_bytes();
    let mut depth = i32::from(wrapped);
    for i in memchr::memchr2_iter(b'{', b'}', text) {
        if text[i] == b'{' {
            depth += 1;
        } else {
            depth -= 1;
            if depth == 0 && (wrapped || i + 1 < text.len()) {
                return false;
            }
        }
    }
    true
}
