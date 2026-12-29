"""Development checks on control widths and a reader population outside pricing sets."""

from pathlib import Path
from tempfile import TemporaryDirectory
from statistics import median
import polars as pl
from shared import P, HERE, check, digest, read, write
from common import PRIOR, VERSION as PRIOR_VERSION
from projector import project as prior
from evidence import distill, physical_check
from probes import FLAT, KNOWN, row_cases, PRICES
from reader_probe import readers as inputs
from merge.census import census
import paths
import readers
from kernels import measure

OUT = HERE / "checks"


def collect():
    OUT.mkdir(exist_ok=True)
    with TemporaryDirectory() as d:
        for name, rows in row_cases():
            if not name.startswith(("path-12-", "stream-9-")):
                continue
            path = Path(d) / "rows.ndjson"
            path.write_text("\n".join(rows) + "\n")
            out = OUT / (name + ".json")
            if not out.exists():
                print(name, flush=True)
                record = distill(FLAT, path)
                check(
                    read(PRICES / out.name)["sha256"] == digest(path),
                    "changed row control",
                )
                write(out, record, compact=True)
        for name, rows, opts in inputs():
            if not name.startswith("reader-check-"):
                continue
            path = Path(d) / "reader.parquet"
            pl.DataFrame({"labels": rows}).write_parquet(path, **opts)
            out = OUT / (name + ".json")
            if not out.exists():
                print(name, flush=True)
                check(
                    read(PRICES / out.name)["sha256"] == digest(path),
                    "changed reader control",
                )
                write(out, census(KNOWN, path), compact=True)


def reader_input(rec, c):
    full = {
        k: v
        for k, v in rec.items()
        if k not in {"native", "physical", "blocks", "spec", "driver"}
    }
    full.update(census=c, skew=0.0)
    chunks = {p: rec["sched"][p]["stages"]["decode"]["weights"] for p in P}
    return dict(
        **full,
        spec=KNOWN,
        version=PRIOR_VERSION,
        schema_sha256=digest(PRIOR / KNOWN[3]),
        samples=[full],
        arenas={p: [] for p in P},
        chunks=chunks,
        read_ir=rec["counts"]["parquet_read"]["Ir"],
    )


def assess(book, controls):
    results = {}
    for f in sorted(OUT.glob("*.json")):
        r = controls[f.stem]
        if f.stem.startswith("reader"):
            k = "parquet_read"
            t = reader_input(r, read(f))
            physical_check(r["physical"], t)
            a = prior(t)["stages"][k]
            b = readers.project(
                r["physical"], r["sched"], t["read_ir"], book["physical"]
            )
        else:
            k = "rows"
            d = read(f)
            check(r["sha256"] == d["primary"]["sha256"], "check trace identity")
            a = prior(d["primary"])["stages"][k]
            b, flag = paths.project(d, book["rows"])
            check(b and not flag, "no supported test")
        spans = {p: measure(r, k, p, "span") for p in P}
        observed = r["counts"][k]["Ir"]

        def errors(pred, observed=observed, spans=spans):
            return dict(
                ir=100 * (pred["ir"]["1"] / observed - 1),
                **{p: 100 * (pred["ns"][p] / spans[p] - 1) for p in P},
            )

        results[f.stem] = dict(
            kind=k, ir=observed, ns=spans, v24=errors(a), v25=errors(b)
        )
    check(len(results) == 17, "missing control checks")

    def group(which):
        group = [x for x in results.values() if x["kind"] == which]
        return {
            m: {p: median(abs(r[m][p]) for r in group) for p in ("ir", *P)}
            for m in ("v24", "v25")
        }

    return dict(details=results, rows=group("rows"), physical=group("parquet_read"))


if __name__ == "__main__":
    collect()
