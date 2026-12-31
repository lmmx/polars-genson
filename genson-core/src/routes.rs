//! Which way rows are read, and how many were read each way, for the tests.
//!
//! Rows are inferred by reading them all into one tree in place, and decoded by streaming
//! their text into columns. Each has another way it can take, for rows or options it does not
//! cover, with the same result: so a test of the result cannot tell which it tested, and the
//! tests of this crate and the Python package read the counts kept here.
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// A way of reading rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// A call's rows inferred in place
    InPlace,
    /// A call's rows inferred each on its own, and the results merged
    ByRow,
    /// A batch with rows decoded as their text is read
    Streamed,
    /// A batch with rows decoded by way of their tokens
    Taped,
    /// A batch decoded by way of `Value`s
    ByValue,
}

impl Route {
    const ALL: [Route; 5] = [
        Route::InPlace,
        Route::ByRow,
        Route::Streamed,
        Route::Taped,
        Route::ByValue,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Route::InPlace => "in_place",
            Route::ByRow => "by_row",
            Route::Streamed => "streamed",
            Route::Taped => "taped",
            Route::ByValue => "by_value",
        }
    }
}

static TAKEN: [AtomicUsize; 5] = [const { AtomicUsize::new(0) }; 5];

/// Count one more read by `route`.
#[inline]
pub fn count(route: Route) {
    TAKEN[route as usize].fetch_add(1, Relaxed);
}

/// The routes taken in this process since the last call, with how many times each was.
pub fn take() -> Vec<(Route, usize)> {
    Route::ALL
        .into_iter()
        .map(|route| (route, TAKEN[route as usize].swap(0, Relaxed)))
        .filter(|(_, n)| *n > 0)
        .collect()
}

/// Whether the environment variable `name` turns off what is on without it.
fn off(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == "0" || v.eq_ignore_ascii_case("false"))
}

/// Whether to infer rows in place where that covers them (not with `GENSON_IN_PLACE=0`).
pub fn in_place() -> bool {
    !off("GENSON_IN_PLACE")
}

/// Whether to stream rows into columns where that covers them (not with
/// `GENSON_STREAM_DECODE=0`).
pub fn stream_decode() -> bool {
    !off("GENSON_STREAM_DECODE")
}
