"""Install only the lifetime harness in a disposable worktree at an integration pin."""

import sys
from pathlib import Path

source = Path(__file__).resolve().parents[3] / "genson-core"
target = Path(sys.argv[1]).resolve() / "genson-core"
assert target != source and not (target / "src/finalise_probe.rs").exists()


def edit(rel, old, new, count=1):
    path = target / rel
    s = path.read_text()
    assert s.count(old) == count, (path, old)
    path.write_text(s.replace(old, new))


edit("Cargo.toml", "default = []", 'default = []\nfinalise-bench = ["avro", "parquet"]')
edit("src/lib.rs", "pub mod schema;", "pub mod schema;\npub mod finalise_probe;")
edit(
    "src/schema.rs",
    "rayon::spawn(move || drop(builder));",
    "crate::finalise_probe::defer(builder);",
    2,
)
# One call per process. An independent bit records actual admission.
if (target / "src/schema/record_avro.rs").exists():
    edit(
        "src/schema.rs",
        "return Rewritten::Avro(record);",
        "crate::finalise_probe::HIT.store(true, std::sync::atomic::Ordering::Relaxed);\n"
        "                    return Rewritten::Avro(record);",
    )

phase = (source / "src/phase.rs").read_text()
(target / "src/phase.rs").write_text(phase)
probe = (source / "src/finalise_probe.rs").read_text()
probe = probe[probe.index("use crate::normalise::PrunedValue;") :]
probe = (
    probe[: probe.index('    #[cfg(feature = "compile-direct-arrow")]')]
    + probe[probe.index('    #[cfg(not(feature = "compile-direct-arrow"))]') :].split(
        "\n", 1
    )[1]
)
probe = probe[: probe.index("#[test]")]
(target / "src/finalise_probe.rs").write_text(
    """use crate::{SchemaInferenceConfig, genson_rs::SchemaBuilder};
use crate::normalise::{NormaliseConfig, NormalisePlan, prune_schema};
use crate::parquet::avro_record_fields;
use arrow::datatypes::Fields as ArrowFields;
use std::collections::HashSet;
use serde_json::Value;
pub static HIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
"""
    + probe
)

s = (source / "examples/finalise_bench.rs").read_text()
s = (
    s[: s.index("    use genson_core::finalise_probe::{")]
    + s[s.index("    use genson_core::normalise::") :]
)
s = s[: s.index("    fn measured<")] + s[s.index("    fn rusage()") :]
s = s[: s.index("    fn stages_json")] + s[s.index("    // Callgrind toggles") :]
s = (
    s[: s.index('        if mode == "census"')]
    + s[s.index('        let corpus_name = flag("--corpus")') :]
)
s = (
    s[: s.index('            "ladder" =>')]
    + s[s.index('            "verify" | "lifetime"') :]
)
s = (
    s[: s.index('            "cand_ladder" =>')]
    + s[s.index('            other => panic!("unknown mode') :]
)
s = s.replace(
    '"processed":processed,',
    '"hit":genson_core::finalise_probe::HIT.load(std::sync::atomic::Ordering::Relaxed),"processed":processed,',
)
(target / "examples/finalise_bench.rs").write_text(s)
