"""Separate native timing build. Never link the counter census or wall driver."""

import shutil

from build_census import HERE, build, edit
from build_service import patch as original_patch


def patch(src):
    original_patch(src)
    edit(src / "lib.rs", "pub mod service;", "pub mod stretch;")
    edit(src / "schema.rs", "crate::service::", "crate::stretch::", n=2)
    edit(src / "genson_rs/strategy/object.rs", "crate::service::", "crate::stretch::")
    (src / "service.rs").unlink()
    shutil.copyfile(HERE / "stretch.rs", src / "stretch.rs")
    edit(
        src / "schema.rs",
        "let start = crate::stretch::begin();",
        "let start = std::time::Instant::now();",
    )
    edit(
        src / "genson_rs/strategy/object.rs",
        ".for_each(|(node, states)| node.absorb_interned_all(&states));",
        ".for_each(|(node, states)| crate::stretch::task(|| node.absorb_interned_all(&states)));",
    )


def example(path):
    from build_census import helpers

    shutil.copyfile(HERE / "stretch_driver.rs", path)
    helpers(path)


if __name__ == "__main__":
    build(patch, "merge_stretch", example)
