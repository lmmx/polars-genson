//! Inference as the suites call it, checked on the way against reading the rows once.
//!
//! A suite that takes `infer_json_schema_from_strings` from here has each of its inputs read
//! by both implementations: its own assertions hold for the usual one, and the rows read once
//! must give the same Avro schema text, Arrow fields and values. How they were read is checked
//! too. Rows are to be read once, except by the tests a suite names in its `FALLBACKS` with
//! the route each takes, so a test cannot pass by falling back unnoticed.
//!
//! The including module brings the crate in as `lib` (this file is compiled both within it
//! and by its integration tests), and `FALLBACKS`.
#![allow(dead_code)]

use super::{lib, FALLBACKS};
use arrow::array::{Array, StructArray};
use arrow::datatypes::Fields;
use lib::normalise::{MapEncoding, NormaliseConfig, NormalisePlan};
use lib::one_pass::{covers, infer_and_decode, Route};
use lib::parquet::{avro_record_fields, values_to_struct_array};
use lib::{SchemaInferenceConfig, SchemaInferenceResult};
use serde_json::Value;
use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// What became of rows handed to both implementations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// Every row read once
    Once,
    /// Read once for the schema, and again (some or all batches) for the values
    Reread,
    /// The columns given up, for inference and then decoding
    InferredFirst,
    /// Left to the usual implementation: an option that reading once does not cover
    NotCovered,
    /// Both fail, or the usual one has no typed output for the rows (a root that is no record)
    NoOutput,
}

/// The rows inferred and then decoded, as typed output does it without reading once.
pub fn infer_then_normalise(
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
) -> Result<(String, Fields, StructArray), String> {
    let present: Vec<&str> = rows.iter().flatten().copied().collect();
    let schema = lib::infer_json_schema_from_strings(&present, infer_cfg.clone())?.schema;
    let fields = avro_record_fields(&schema, norm_cfg.map_encoding == MapEncoding::Mapping)?;
    let none = HashSet::new();
    let plan = NormalisePlan::new(&schema, norm_cfg, &none);
    let typed = plan.to_typed(&fields, false, false);
    let batch_rows = rows.len().div_ceil(rayon::current_num_threads() * 4).max(1);
    let batches = rows
        .chunks(batch_rows)
        .map(|chunk| {
            if let Some((array, _)) = typed.as_ref().and_then(|t| t.normalise(chunk, 0)) {
                return Ok(array);
            }
            let values: Vec<Value> = chunk
                .iter()
                .map(|s| match s {
                    Some(s) => {
                        plan.normalise(serde_json::from_str(s).unwrap_or(Value::Null))
                            .0
                    }
                    None => Value::Null,
                })
                .collect();
            values_to_struct_array(&values, &fields)
        })
        .collect::<Result<Vec<_>, String>>()?;
    let array = concat_struct(&batches, &fields);
    Ok((schema.to_string(), fields, array))
}

pub fn concat_struct(batches: &[StructArray], fields: &Fields) -> StructArray {
    if batches.is_empty() {
        return StructArray::new_null(fields.clone(), 0);
    }
    let refs: Vec<&dyn Array> = batches.iter().map(|b| b as &dyn Array).collect();
    let array = arrow::compute::concat(&refs).expect("concat struct batches");
    array
        .as_any()
        .downcast_ref::<StructArray>()
        .expect("a struct array")
        .clone()
}

/// Read the rows by both implementations and assert that they agree: on the schema's text,
/// the fields and the values, or on there being no output.
pub fn assert_both_agree(
    label: &str,
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
) -> Taken {
    let infer_cfg = SchemaInferenceConfig {
        avro: true,
        ..infer_cfg.clone()
    };
    let once = infer_and_decode(rows, &infer_cfg, norm_cfg);
    // Some roots that are not records are a panic on the usual route
    let usual = catch_unwind(AssertUnwindSafe(|| {
        infer_then_normalise(rows, &infer_cfg, norm_cfg)
    }))
    .unwrap_or_else(|_| Err("panicked".into()));
    match (once, usual) {
        (Some(once), Ok((schema, fields, array))) => {
            assert_eq!(once.avro_schema_json, schema, "[{label}] schema");
            assert_eq!(once.fields, fields, "[{label}] fields");
            let once_array = concat_struct(&once.batches, &once.fields);
            assert_eq!(once_array.to_data(), array.to_data(), "[{label}] values");
            match once.route() {
                Route::OneRead => Taken::Once,
                Route::Reread => Taken::Reread,
                Route::InferredFirst => Taken::InferredFirst,
            }
        }
        (Some(_), Err(e)) => panic!("[{label}] read once where the usual route fails: {e}"),
        (None, Ok(_)) if covers(rows, &infer_cfg, norm_cfg) => {
            panic!("[{label}] covered, but not read where the usual route gives output")
        }
        (None, Ok(_)) => Taken::NotCovered,
        (None, Err(_)) => Taken::NoOutput,
    }
}

/// Reading once looks for maps in the first rows only where there are enough rows (24), so
/// the few rows most tests have would show little of it. They are repeated to this many.
const ENOUGH_ROWS: usize = 96;

/// `infer_json_schema_from_strings`, with the rows read once as well (see the module docs):
/// as given, and repeated, each against what the usual route makes of the same rows. The
/// route is checked on the repeated rows.
pub fn infer_json_schema_from_strings<S: AsRef<str> + Sync>(
    rows: &[S],
    config: SchemaInferenceConfig,
) -> Result<SchemaInferenceResult, String> {
    let given: Vec<Option<&str>> = rows.iter().map(|r| Some(r.as_ref())).collect();
    // Printing apart, `debug` changes nothing, and reading once leaves it to the usual route
    let quiet = SchemaInferenceConfig {
        debug: false,
        avro: true,
        ..config.clone()
    };
    let norm_cfg = NormaliseConfig {
        wrap_root: config.wrap_root.clone(),
        coerce_string: config.coerce_strings,
        ..Default::default()
    };
    // The test's name, as the harness names its thread
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("main");
    let taken = check_repeated(name, &given, &quiet, &norm_cfg);
    expect_route(name, taken);
    if taken == Taken::NotCovered {
        // The same rows without what is not covered, so that they are read once all the same
        let covered = SchemaInferenceConfig {
            force_scalar_promotion: Default::default(),
            coerce_strings: false,
            max_builders: None,
            ..quiet
        };
        let norm_cfg = NormaliseConfig {
            coerce_string: false,
            ..norm_cfg
        };
        expect_route(name, check_repeated(name, &given, &covered, &norm_cfg));
    }
    lib::infer_json_schema_from_strings(rows, config)
}

/// Read rows by both implementations as they are and, where they are few, repeated. Gives
/// how the more were read.
fn check_repeated(
    name: &str,
    given: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
) -> Taken {
    let taken = assert_both_agree(name, given, infer_cfg, norm_cfg);
    if given.is_empty() || given.len() >= ENOUGH_ROWS {
        return taken;
    }
    let repeated = given.repeat(ENOUGH_ROWS.div_ceil(given.len()));
    assert_both_agree(&format!("{name}, repeated"), &repeated, infer_cfg, norm_cfg)
}

/// Fail a test whose rows took a route it is not named for in `FALLBACKS`.
fn expect_route(name: &str, taken: Taken) {
    let short = name.rsplit("::").next().unwrap_or(name);
    let expected = FALLBACKS
        .iter()
        .find(|(test, _)| *test == short)
        .map_or(&[Taken::Once][..], |(_, routes)| routes);
    if std::env::var_os("GENSON_SHOW_ROUTES").is_some() {
        eprintln!("\nROUTE {name} {taken:?}.");
        return;
    }
    assert!(
        expected.contains(&taken),
        "[{name}] rows were {taken:?}, not {expected:?}: if that is meant, name the test in \
         FALLBACKS"
    );
}
