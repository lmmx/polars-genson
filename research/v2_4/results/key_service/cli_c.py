"""Read, project and compare experimental 2.6.0 distillates."""

from argparse import ArgumentParser
from pathlib import Path
from context_c import read, write, P
from service_c import distill, project, pair

parser = ArgumentParser()
commands = parser.add_subparsers(dest="command", required=True)
for name in ("distill", "project", "compare"):
    command = commands.add_parser(name)
    command.add_argument("input", type=Path)
    command.add_argument("--out", type=Path, required=True)
    if name == "compare":
        command.add_argument("other", type=Path)
    if name == "distill":
        command.add_argument("--spec", nargs="+", required=True)
args = parser.parse_args()
if args.out.exists():
    parser.error("use a new output path")
if args.command == "distill":
    result = distill(args.spec, args.input)
else:
    result = project(read(args.input))
    if args.command == "compare":
        right = project(read(args.other))
        result = dict(
            requires_equal_output_check=True,
            conditional={p: pair(result, right, p) for p in P},
        )
write(args.out, result)
