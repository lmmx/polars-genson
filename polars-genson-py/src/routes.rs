//! Which way typed output read its rows, for the tests.
//!
//! The rows are read once where that gives the usual result, and inferred and then decoded
//! otherwise. The output is the same either way, so a test of it cannot tell which it tested:
//! the package's tests read the counts kept here, and have each input read both ways. Neither
//! is part of the package's interface.
use genson_core::normalise::NormaliseConfig;
use genson_core::one_pass::{infer_and_decode, Decoded, Route};
use genson_core::SchemaInferenceConfig;
use pyo3::prelude::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

/// Calls by route, in the order of `NAMES`.
static TAKEN: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
const NAMES: [&str; 4] = ["one_read", "reread", "inferred_first", "not_covered"];
static USUAL_ONLY: AtomicBool = AtomicBool::new(false);

/// `infer_and_decode` where the caller's options allow it (`covered`), counting the route.
pub(crate) fn read_once(
    covered: bool,
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
) -> Option<Decoded> {
    let once = (covered && !USUAL_ONLY.load(Relaxed))
        .then(|| infer_and_decode(rows, infer_cfg, norm_cfg))
        .flatten();
    let route = match once.as_ref().map(Decoded::route) {
        Some(Route::OneRead) => 0,
        Some(Route::Reread) => 1,
        Some(Route::InferredFirst) => 2,
        None => 3,
    };
    TAKEN[route].fetch_add(1, Relaxed);
    once
}

/// The routes taken since the last call, with how many times each was.
#[pyfunction]
pub fn _typed_routes_taken() -> Vec<(&'static str, usize)> {
    let taken = TAKEN.iter().map(|n| n.swap(0, Relaxed));
    NAMES
        .into_iter()
        .zip(taken)
        .filter(|(_, n)| *n > 0)
        .collect()
}

/// Have typed output infer and then decode, whatever the rows, or not.
#[pyfunction]
pub fn _typed_usual_route_only(on: bool) {
    USUAL_ONLY.store(on, Relaxed);
}
