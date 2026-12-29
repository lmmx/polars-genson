"""Capture, project or compare ad hoc 2.5.0 records."""

import argparse
from pathlib import Path

from shared import P, read, write
from evidence import distill
from projector_b import project, pair


def main():
    parser = argparse.ArgumentParser()
    parsers = parser.add_subparsers(dest="step", required=True)
    for name in ("distill", "project", "compare"):
        command = parsers.add_parser(name)
        command.add_argument("input", type=Path)
        command.add_argument("--out", type=Path, required=True)
        if name == "distill":
            command.add_argument("--spec", nargs="+", required=True)
        if name == "compare":
            command.add_argument("candidate", type=Path)
    a = parser.parse_args()
    if a.out.exists():
        parser.error("use a fresh output path")
    if a.step == "distill":
        result = distill(a.spec, a.input)
    else:
        result = project(read(a.input))
        if a.step == "compare":
            other = project(read(a.candidate))
            result = dict(
                requires_equal_output_check=True,
                conditional={p: pair(result, other, p) for p in P},
            )
    write(a.out, result)


if __name__ == "__main__":
    main()
