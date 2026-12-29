"""Build a separate calibration probe for unforced outer property batches."""

import shutil

from build_census import HERE, after, append, build, edit, helpers


def patch(src):
    shutil.copyfile(HERE / "service.rs", src / "service.rs")
    append(src / "lib.rs", "pub mod service;")
    schema = src / "schema.rs"
    edit(
        schema,
        "let chunk_size = config.max_builders.unwrap_or(json_strings.len()).max(1);",
        """let start = crate::service::begin();
           let chunk_size = config.max_builders.unwrap_or(json_strings.len()).max(1);""",
    )
    after(
        schema,
        "crate::phase::merge(|| builder.add_interned_row_chunks(chunks, config.schema_uri.as_deref()));",
        "crate::service::end(start);",
    )
    body = """work.into_par_iter()
                .for_each(|(node, states)| node.absorb_interned_all(&states));"""
    edit(
        src / "genson_rs/strategy/object.rs",
        body,
        "crate::service::group(|| { " + body + " });",
    )


def example(path):
    shutil.copyfile(HERE / "service_driver.rs", path)
    helpers(path)


if __name__ == "__main__":
    build(patch, "merge_service", example, markers=True)
