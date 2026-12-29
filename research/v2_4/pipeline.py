"""Small API for arbitrary covered workloads, separate from the frozen evaluator."""

import argparse
from pathlib import Path

from common import P, read, write
from capture import distill
from projector import project
from uncertainty import bounds, pair


def main():
    cli = argparse.ArgumentParser()
    commands = cli.add_subparsers(dest="step", required=True)
    d = commands.add_parser("distill")
    d.add_argument("path", type=Path)
    d.add_argument(
        "--spec",
        nargs="+",
        required=True,
        help="command column mode [route or labels.avsc]",
    )
    d.add_argument("--out", type=Path, required=True)
    p = commands.add_parser("project")
    p.add_argument("trace", type=Path)
    p.add_argument("--out", type=Path, required=True)
    c = commands.add_parser("compare")
    c.add_argument("base", type=Path)
    c.add_argument("candidate", type=Path)
    c.add_argument("--out", type=Path, required=True)
    args = cli.parse_args()
    if args.out.exists():
        cli.error("use a new output file")
    if args.step == "distill":
        result = distill(args.spec, args.path)
    elif args.step == "project":
        result = project(read(args.trace))
        result["bounds"] = bounds(result)
    else:
        a, b = project(read(args.base)), project(read(args.candidate))
        result = dict(
            requires_equal_output_check=True, conditional={p: pair(a, b, p) for p in P}
        )
    write(args.out, result)


if __name__ == "__main__":
    main()
