"""Second diagnostic, timing the destructor of the duplicate forced builders."""

from build_probe import build, edit


def add_retire_events(core):
    src = core / "src"
    edit(core / "Cargo.toml", "cfar-schedule = []", "cfar-retire = []")
    with (src / "schedule24.rs").open("a") as out:
        out.write("\npub static LOCAL: AtomicBool = AtomicBool::new(false);\n")
    driver = core / "examples/retire24.rs"
    (core / "examples/schedule24.rs").rename(driver)
    edit(
        driver,
        "let clock = args[8].parse().unwrap();",
        """let clock = args[8].parse().unwrap();
    obs::LOCAL.store(args[9].parse().unwrap(), Relaxed);""",
    )
    schema = src / "schema.rs"
    edit(
        schema,
        """        let mut forced: Vec<(Option<SchemaBuilder>, u64)> =
            distinct[new.clone()].par_iter().enumerate().map(|(i,item)| {""",
        """        let apply = |(i,item): (usize,_)| {""",
    )
    edit(
        schema,
        """            }).collect();
        crate::schedule24::finish(group,""",
        """            };
        let mut forced: Vec<(Option<SchemaBuilder>, u64)> =
            if crate::schedule24::LOCAL.load(std::sync::atomic::Ordering::Relaxed) {
                distinct[new.clone()].iter().enumerate().map(apply).collect()
            } else {
                distinct[new.clone()].par_iter().enumerate().map(apply).collect()
            };
        crate::schedule24::finish(group,""",
    )
    edit(
        schema,
        "                builders.extend(row.take());",
        """                builders.extend(row.take());
                crate::schedule24::finish(crate::schedule24::begin(), "kept", i, 1);""",
    )
    edit(
        schema,
        """        builder.add_builders(builders);
        next = new.end;""",
        """        let duplicates = new.len() - builders.len();
        builder.add_builders(builders);
        next = new.end;
        let t = crate::schedule24::begin();
        drop(forced);
        crate::schedule24::finish(t, "retire", new.start, duplicates);""",
    )


if __name__ == "__main__":
    build(retire=True)
