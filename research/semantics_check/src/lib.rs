pub mod avro_check;
pub mod cost_vocab;
pub mod counterexamples;
pub mod exhaustive;
pub mod heldout;
pub mod layer2;
pub mod model;

use std::sync::Mutex;

/// Global lock serializing tests/checks that toggle `GENSON_PARALLEL`.
pub static ENV_LOCK: Mutex<()> = Mutex::new(());

/// Run `f` with `GENSON_PARALLEL` temporarily set to `mode`, restoring the prior value afterwards.
pub fn with_genson_parallel<T>(mode: &str, f: impl FnOnce() -> T) -> T {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let prev = std::env::var_os("GENSON_PARALLEL");
    std::env::set_var("GENSON_PARALLEL", mode);
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    match prev {
        Some(v) => std::env::set_var("GENSON_PARALLEL", v),
        None => std::env::remove_var("GENSON_PARALLEL"),
    }
    match out {
        Ok(v) => v,
        Err(p) => std::panic::resume_unwind(p),
    }
}
