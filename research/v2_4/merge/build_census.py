"""Build the count-only structural witness in a disposable 7b97888 tree."""

import os
import shutil
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
BASE = "7b97888a734f96d6ccd568a9b6c2d59821e59be3"
DRIVER = HERE.parents[1] / "distillate/recorder/distill_driver.rs"


def edit(path, before, after, *, n=1):
    source = path.read_text()
    if source.count(before) != n:
        raise ValueError(f"unexpected occurrences of {before!r} in {path}")
    path.write_text(source.replace(before, after))


def after(path, anchor, addition):
    edit(path, anchor, anchor + "\n" + addition)


def append(path, addition):
    with path.open("a") as out:
        out.write("\n" + addition + "\n")


def helpers(example):
    original = DRIVER.read_text()
    load = original[original.index("fn load_rows(") : original.index("#[inline(never)]")]
    cfg = original[original.index("fn config_for(") : original.index("fn fields_to_polars_spec")]
    edit(example, "// INSERT SHARED HELPERS", load + cfg)


def insert_shared(example):
    shutil.copyfile(HERE / "driver.rs", example)
    helpers(example)
    original = DRIVER.read_text()
    cold = original[original.index("fn run_cold_pipe(") :]
    invariants = cold[cold.index("let is_claims =") : cold.index("let prune:")]
    edit(example, "// INSERT INVARIANTS", invariants)


def instrument(src):
    shutil.copyfile(HERE / "shape.rs", src / "shape.rs")
    append(src / "lib.rs", "pub mod shape;")
    schema = src / "schema.rs"
    intern = src / "genson_rs/interned.rs"
    node = src / "genson_rs/node.rs"
    obj = src / "genson_rs/strategy/object.rs"

    for module in [schema, node, obj]:
        append(module, "use crate::shape::{add, Event};")
    edit(
        schema,
        "let processed_count = if use_parallel {",
        """
            crate::shape::ACTIVE.store(use_parallel, std::sync::atomic::Ordering::Relaxed);
            if !use_parallel { crate::shape::put("route", json!("sequential")); }
            let processed_count = if use_parallel {""",
    )
    after(
        schema,
        "None => crate::phase::rows(|| {",
        'crate::shape::put("route", json!("fallback"));',
    )
    after(schema, "let mut states = RowStates::new();", "add(Event::row_tasks, 1);")
    after(
        schema,
        "// A field forced to be a map is rewritten in each row's schema before the merge",
        """
    crate::shape::rows(&blocks, config.max_builders.unwrap_or(json_strings.len()).max(1),
                        config.force_field_types.values().any(|t| t == "map"));""",
    )
    after(
        schema,
        "let force = |&(states, state): &(&_, _)| {",
        "add(Event::force_tasks, 1);",
    )
    after(
        schema,
        "// Get final schema",
        """
            crate::shape::finish(&mut builder, processed_count);
            crate::shape::dag_snapshot("before_write");""",
    )
    after(
        schema,
        "let schema = crate::phase::write_schema(|| builder.to_dag(&mut on.dag));",
        'crate::shape::dag_snapshot("write_schema");',
    )
    edit(
        schema,
        "crate::phase::materialise(|| on.dag.to_value(schema))",
        """
            crate::shape::dag_snapshot("rewrite");
            crate::phase::materialise(|| on.dag.to_value(schema))""",
    )
    after(
        schema,
        "let mut final_schema = rewrite_merged(builder, &config, way);",
        'crate::shape::put("materialised", json!(crate::shape::value_nodes(&final_schema)));',
    )
    append(
        intern,
        """
impl RowStates {
    pub(crate) fn inventory(&self, n: usize) -> serde_json::Value {
        serde_json::json!({"rows":n, "keys":self.keys.len(), "states":self.states.len(),
                          "objects":self.objs.len(), "joins":self.joins.len()})
    }
}""",
    )
    # Both fast (singleton) and deferred state-absorb sites. These are not row counts.
    edit(
        node,
        """if !self.absorbed.0.insert(rows.identity(state)) {
            return;
        }""",
        """if !self.absorbed.0.insert(rows.identity(state)) {
            add(Event::skipped, 1);
            return;
        }
        add(Event::absorbed, 1);
        if self.absorbed.0.len() == 1 { add(Event::fresh, 1); }""",
        n=2,
    )
    after(
        node,
        "pub(crate) fn absorb_interned(&mut self, rows: &RowStates, state: StateId) {",
        "add(Event::direct, 1);",
    )
    after(
        node,
        "pub fn absorb(&mut self, other: SchemaNode) {",
        "add(Event::builder_nodes, 1);",
    )
    append(
        node,
        """
impl SchemaNode {
    pub(crate) fn inventory(&self, s: &mut crate::shape::Accumulator, depth: usize) {
        s.nodes += 1;
        s.max_depth = s.max_depth.max(depth);
        s.states += self.absorbed.0.len();
        s.strategies += self.active_strategies.len();
        for strat in &self.active_strategies {
            match strat {
                BasicSchemaStrategy::Object(o) => o.inventory(s, depth),
                BasicSchemaStrategy::List(l) => {
                    s.lists += 1;
                    l.items_node().inventory(s, depth + 1);
                }
                BasicSchemaStrategy::Tuple(_) => panic!("unsupported tuple"),
                _ => {}
            }
        }
    }
}""",
    )
    append(
        obj,
        """
impl ObjectStrategy {
    pub(crate) fn inventory(&self, s: &mut crate::shape::Accumulator, depth: usize) {
        s.objects += 1;
        s.max_width = s.max_width.max(self.properties.len());
        s.properties += self.properties.len();
        s.required += self.required_properties.as_ref().map_or(0, |r| r.len());
        s.aliases += self.same_as.iter().filter(|&&i| i != NOT_SAME).count();
        for child in self.properties.values().chain(self.pattern_properties.values())
            .chain(self.additional_properties.iter()) {
            child.inventory(s, depth + 1);
        }
    }
}""",
    )
    after(
        obj,
        "let other = rows.obj(obj);",
        """
        add(Event::objects, 1);
        add(Event::properties, other.props.len());
        if self.required_properties.is_none() { add(Event::fresh_objects, 1); }""",
    )
    edit(
        obj,
        "let keys: KeySet<&str> = required().collect();",
        "add(Event::intersect, other.required.len());\nlet keys: KeySet<&str> = required().collect();",
    )
    after(
        obj,
        "self.same_as = Self::same_states(&self.properties, &groups);",
        "add(Event::aliases, self.same_as.iter().filter(|&&i| i != NOT_SAME).count());",
    )
    for name, call in [
        ("states", "absorb_interned_all(&states)"),
        ("nodes", "absorb_all(nodes)"),
    ]:
        indent = " " * (16 if name == "states" else 12)
        edit(
            obj,
            f"work.into_par_iter()\n{indent}.for_each(|(node, {name})| node.{call});",
            f"""let owners = crate::shape::fork(work.len());
             work.into_par_iter().enumerate().for_each(|(i, (node, {name}))| {{
                 crate::shape::task(&owners[i], || node.{call});
             }});""",
        )
    dag = src / "dag.rs"
    for anchor, event, count in [
        ("pub(crate) fn term(&self, id: Id) -> Term<'_> {", "DAG_TERM", "1"),
        ("pub(crate) fn get(&self, id: Id, key: Sym) -> Option<Id> {", "DAG_GET", "1"),
        ("fn intern_scratch(&mut self) -> Id {", "DAG_INTERN", "1"),
        ("fn intern_scratch(&mut self) -> Id {", "DAG_WORDS", "self.scratch.len()"),
    ]:
        after(
            dag,
            anchor,
            f"crate::shape::{event}.fetch_add({count}, std::sync::atomic::Ordering::Relaxed);",
        )
    after(
        src / "schema/map_inference/on_dag.rs",
        "fn rewrite_objects_anew(&mut self, schema: Id, field: Option<Sym>, is_root: bool) -> Id {",
        "crate::shape::REWRITTEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);",
    )


def build(patch=instrument, name="merge_census", example=insert_shared, markers=False):
    target = Path(os.environ.get("CARGO_TARGET_DIR", HERE / "target")).resolve()
    target.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target) as tmp:
        wt = Path(tmp) / "release"
        subprocess.run(["git", "worktree", "add", "--detach", wt, BASE], cwd=HERE, check=True)
        try:
            core = wt / "genson-core"
            patch(core / "src")
            example(core / "examples" / f"{name}.rs")
            edit(core / "Cargo.toml", "[features]", f"[features]\n{name} = []")
            link = []
            if markers:
                obj = Path(tmp) / "markers.o"
                subprocess.run(
                    ["cc", "-O2", "-c", HERE.parents[1] / "v2_3/markers.c", "-o", obj],
                    check=True,
                )
                link = ["--", "-C", f"link-arg={obj}"]
            subprocess.run(
                [
                    "cargo",
                    "rustc" if markers else "build",
                    "--release",
                    "--locked",
                    "--manifest-path",
                    core / "Cargo.toml",
                    "--features",
                    f"avro,parquet,{name}",
                    "--example",
                    name,
                    "--target-dir",
                    target,
                    *link,
                ],
                check=True,
            )
        finally:
            subprocess.run(["git", "worktree", "remove", "--force", wt], cwd=HERE, check=True)


if __name__ == "__main__":
    build()
