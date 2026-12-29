"""Apply the record writer to a disposable, clean checkout of the pinned L1 handoff.
Do not transplant either reader or any measurement instrumentation.
"""

import subprocess
import sys
from pathlib import Path

checkout = Path(sys.argv[1]).resolve()
candidate = "27dd714e75ef560275b53cb0dced58986e1781c0"


def git(*args):
    return subprocess.check_output(["git", *args], cwd=checkout)


assert git("rev-parse", "HEAD").strip() == b"28400ee2314474b82be7bc607ce72c06212f94ac"
assert not git("status", "--porcelain")
patch = git(
    "diff",
    candidate + "^",
    candidate,
    "--",
    "genson-core/Cargo.toml",
    "genson-core/src/tests/schema.rs",
    "genson-core/src/schema/record_avro.rs",
)
subprocess.run(["git", "apply"], input=patch, cwd=checkout, check=True)
path = checkout / "genson-core/src/schema.rs"
s = path.read_text()
source = git("show", candidate + ":genson-core/src/schema.rs").decode()


def part(start, end):
    return source[source.index(start) : source.index(end, source.index(start))]


def edit(a, b):
    global s
    assert s.count(a) == 1, a
    s = s.replace(a, b)


edit(
    "mod map_inference;",
    'mod map_inference;\n#[cfg(feature = "record-avro")]\nmod record_avro;',
)
edit(
    "/// The builder's schema, rewritten.",
    part("enum Rewritten {", "fn rewrite_merged").rstrip(),
)
for name in ["rewrite_merged", "rewrite_on_dag"]:
    decl = s[s.index("fn " + name + "(") :].splitlines()[0]
    edit(decl, decl.replace("-> Value", "-> Rewritten"))
edit(
    "            schema\n        }\n        Rewrite::Dag =>",
    "            Rewritten::Json(schema)\n        }\n        Rewrite::Dag =>",
)
body = part("            crate::phase::materialise(|| {", "\n        }\n    }\n}")
edit(
    "    crate::phase::materialise(|| on.dag.to_value(schema))",
    "\n".join(line[8:] for line in body.splitlines()),
)
edit(
    "fn finish(mut schema: Value, config: &SchemaInferenceConfig) -> Value {",
    """fn finish(result: Rewritten, config: &SchemaInferenceConfig) -> Value {
    let mut schema = match result {
        Rewritten::Json(schema) => schema,
        #[cfg(feature = "record-avro")]
        Rewritten::Avro(record) => return record,
    };""",
)
path.write_text(s)
