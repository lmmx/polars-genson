//! Inference as the suites call it, checked on the way against the other ways of reading rows.
//!
//! A suite that takes `infer_json_schema_from_strings` from here has each of its inputs read
//! both ways: its own assertions hold for each row inferred on its own and the results merged,
//! and the rows inferred in place (as `infer_json_schema_only` does it) must give the same
//! schema text, plain and Avro. The rows are then decoded against it by way of tokens and
//! streamed, which must give the same values. Which way the rows went is checked too: they are
//! to be inferred in place, and all streamed, except by the tests a suite names in its
//! `FALLBACKS` with what else they take, so a test cannot pass by falling back unnoticed.
//!
//! The including module brings the crate in as `lib` (this file is compiled both within it
//! and by its integration tests), and `FALLBACKS`.
#![allow(dead_code)]

use super::{lib, FALLBACKS};
use arrow::array::{Array, StructArray};
use arrow::datatypes::Fields;
use lib::normalise::{MapEncoding, NormaliseConfig, NormalisePlan};
use lib::parquet::avro_record_fields;
use lib::schema::infer_in_place;
use lib::{SchemaInferenceConfig, SchemaInferenceResult};
use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// What became of rows read both ways.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// Inferred in place
    InPlace,
    /// Left to be inferred row by row: a field forced to be a map, too few rows, a long list
    /// that puts both an object and a list at one place
    ByRow,
    /// Rejected both ways
    Rejected,
    /// Every row's text streamed into columns
    Streamed,
    /// Some of them decoded by way of tokens: a repeated key, a value of another type
    Taped,
    /// Decoded neither way (the root is no record, or the types have no typed decoder)
    NotTyped,
}

/// What a test's rows take unless it is named in `FALLBACKS`.
const USUAL: &[Taken] = &[Taken::InPlace, Taken::Streamed];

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

/// Read the rows both ways and assert that they agree: on the schema's text and the values,
/// or on there being none. Gives how they were inferred, and how decoded.
pub fn assert_both_agree(
    label: &str,
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
) -> [Taken; 2] {
    let present: Vec<&str> = rows.iter().flatten().copied().collect();
    let infer = |cfg: &SchemaInferenceConfig| {
        let in_place = infer_in_place(&present, cfg);
        // (some roots that are not records are a panic when written as Avro)
        let by_row = catch_unwind(AssertUnwindSafe(|| {
            lib::infer_json_schema_from_strings(&present, cfg.clone())
        }))
        .unwrap_or_else(|_| Err("panicked".into()))
        .map(|result| result.schema);
        match (in_place, by_row) {
            (Some(a), Ok(b)) => {
                assert_eq!(a.to_string(), b.to_string(), "[{label}] schema");
                (Taken::InPlace, Some(b))
            }
            (Some(_), Err(e)) => panic!("[{label}] inferred in place where rows fail: {e}"),
            (None, Ok(b)) => (Taken::ByRow, Some(b)),
            (None, Err(_)) => (Taken::Rejected, None),
        }
    };
    if !infer_cfg.avro {
        infer(infer_cfg);
    }
    let (inferred, schema) = infer(&SchemaInferenceConfig {
        avro: true,
        ..infer_cfg.clone()
    });
    let decoded = schema.map_or(Taken::NotTyped, |schema| {
        decode_both(label, rows, &schema, norm_cfg)
    });
    [inferred, decoded]
}

/// Decode rows by way of tokens and streamed, and assert that they agree.
fn decode_both(
    label: &str,
    rows: &[Option<&str>],
    schema: &serde_json::Value,
    norm_cfg: &NormaliseConfig,
) -> Taken {
    let native_map = norm_cfg.map_encoding == MapEncoding::Mapping;
    let Ok(fields) = avro_record_fields(schema, native_map) else {
        return Taken::NotTyped;
    };
    let none = HashSet::new();
    let plan = NormalisePlan::new(schema, norm_cfg, &none);
    let (tape, stream) = (
        plan.to_typed(&fields, false, false),
        plan.to_typed(&fields, false, true),
    );
    let (tape, stream) = match (tape, stream) {
        (Some(tape), Some(stream)) => (tape, stream),
        (None, None) => return Taken::NotTyped,
        (tape, _) => panic!("[{label}] only one decoder, tape: {}", tape.is_some()),
    };
    let batch_rows = rows.len().div_ceil(rayon::current_num_threads() * 4).max(1);
    let mut all = true;
    for (b, chunk) in rows.chunks(batch_rows).enumerate() {
        let (taped, streamed) = (tape.normalise(chunk, b), stream.normalise(chunk, b));
        all &= taped.is_some();
        assert_eq!(
            streamed.map(|(array, _)| array.to_data()),
            taped.map(|(array, _)| array.to_data()),
            "[{label}] values"
        );
    }
    let stats = stream.stream_stats().expect("it streams");
    match (all, stats.taped) {
        (false, _) => Taken::NotTyped,
        (true, 0) => Taken::Streamed,
        _ => Taken::Taped,
    }
}

/// The few rows most tests have would be read in batches of one, and inferred row by row. They
/// are repeated to this many.
const ENOUGH_ROWS: usize = 96;

/// `infer_json_schema_from_strings`, with the rows read the other ways as well (see the module
/// docs): as given, and repeated. The ways taken are checked on the repeated rows.
pub fn infer_json_schema_from_strings<S: AsRef<str> + Sync>(
    rows: &[S],
    config: SchemaInferenceConfig,
) -> Result<SchemaInferenceResult, String> {
    let given: Vec<Option<&str>> = rows.iter().map(|r| Some(r.as_ref())).collect();
    // Printing apart, `debug` changes nothing, and has rows inferred one by one
    let quiet = SchemaInferenceConfig {
        debug: false,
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
    expect_routes(name, taken);
    if quiet.force_field_types.values().any(|t| t == "map") {
        // The same rows with no map forced, so that they are inferred in place all the same
        let unforced = SchemaInferenceConfig {
            force_field_types: Default::default(),
            ..quiet
        };
        expect_routes(name, check_repeated(name, &given, &unforced, &norm_cfg));
    }
    lib::infer_json_schema_from_strings(rows, config)
}

/// Read rows both ways as they are and, where they are few, repeated. Gives how the more were
/// read.
fn check_repeated(
    name: &str,
    given: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
) -> [Taken; 2] {
    let taken = assert_both_agree(name, given, infer_cfg, norm_cfg);
    if given.is_empty() || given.len() >= ENOUGH_ROWS {
        return taken;
    }
    let repeated = given.repeat(ENOUGH_ROWS.div_ceil(given.len()));
    assert_both_agree(&format!("{name}, repeated"), &repeated, infer_cfg, norm_cfg)
}

/// Fail a test whose rows went a way it is not named for in `FALLBACKS`.
fn expect_routes(name: &str, taken: [Taken; 2]) {
    let short = name.rsplit("::").next().unwrap_or(name);
    let named = FALLBACKS.iter().find(|(test, _)| *test == short);
    let named = named.map_or(&[][..], |(_, routes)| routes);
    if std::env::var_os("GENSON_SHOW_ROUTES").is_some() {
        eprintln!("\nROUTE {name} {taken:?}.");
        return;
    }
    for route in taken {
        assert!(
            USUAL.contains(&route) || named.contains(&route),
            "[{name}] rows were {route:?}: if that is meant, name the test in FALLBACKS"
        );
    }
}
