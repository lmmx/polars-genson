"""Capture and project 2.7.0. Decisions require independent parity."""

import argparse
from pathlib import Path

from context_d import P, read, write

# isort: split
from row_cost import distill, pair, project


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="operation", required=True)
    for verb in ("distill", "project", "compare"):
        command = commands.add_parser(verb)
        command.add_argument("input", type=Path)
        command.add_argument("--out", type=Path, required=True)
        if verb == "distill":
            command.add_argument("--spec", nargs="+", required=True)
        if verb == "compare":
            command.add_argument("other", type=Path)
    a = parser.parse_args()
    if a.out.exists():
        parser.error("fresh output path required")
    if a.operation == "distill":
        result = distill(a.spec, a.input)
    else:
        result = project(read(a.input))
        if a.operation == "compare":
            candidate = project(read(a.other))
            result = {
                "requires_equal_output_check": True,
                "conditional": {p: pair(result, candidate, p) for p in P},
            }
    write(a.out, result)


if __name__ == "__main__":
    main()
