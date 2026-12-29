"""Executable invariants using only retained controls and previous development."""

from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
import polars as pl

from shared import HERE, LOCAL, P, VERSION, read
from common import REC
import book
import corpus_b
from crosscheck import OUT, reader_input
from evidence import distill, physical_check, validate
import experiment as a
from projector_b import project, pair
from projector import project as old
from scoreboard import actions, evaluate_all
from runner import layout_arm, sequence
import readers
from reader_probe import readers as probe_files
from kernels import token


def flat():
    return read(OUT / "path-12-stable.json")


def reader(label="dense"):
    name = "reader-check-" + label + ".json"
    c = read(HERE / "controls" / name)
    t = reader_input(c, read(OUT / name))
    return dict(version=VERSION, primary=t, reuse=None, physical=c["physical"])


class Coverage(unittest.TestCase):
    def test_corrupt_counts(self):
        for k, v in (
            ("new_members", 10**6),
            ("key_hits", True),
            ("object_hits", 512),
            ("lookup_hits", 2),
            ("key_visits", 1),
        ):
            d = flat()
            d["reuse"]["blocks"]["1"][0][k] = v
            with self.subTest(k=k), self.assertRaises(ValueError):
                project(d)

    def test_invalid_inputs(self):
        for change in (
            lambda d: d.update(version="2.4.0"),
            lambda d: d.update(reuse=None),
            lambda d: d["reuse"]["blocks"].pop("4"),
            lambda d: d["reuse"]["samples"].pop(),
            lambda d: d["reuse"].update(driver="0" * 64),
            lambda d: d["primary"]["inventory"].update(rows="empty_marker"),
            lambda d: d["primary"]["samples"][0]["counts"].pop("rows"),
        ):
            d = flat()
            change(d)
            with self.assertRaises(ValueError):
                project(d)

    def test_physical_inconsistency(self):
        for change in (
            lambda d: d.update(physical=None),
            lambda d: d["physical"]["readers"]["1"][0].update(groups=222),
            lambda d: d["physical"]["readers"]["2"][0].update(bytes=999),
            lambda d: d["physical"]["readers"]["4"][0].update(rows=1),
            lambda d: d["physical"]["groups"][0].update(codec="unknown"),
            lambda d: d["primary"]["sched"]["4"]["stages"]["parquet_read"].update(
                tasks=0
            ),
        ):
            d = reader()
            change(d)
            with self.assertRaises(ValueError):
                project(d)

    def test_consistent_fabricated_cuts(self):
        c = read(HERE / "controls/reader-bulk-dense.json")
        s = c["physical"]
        for rows in s["readers"].values():
            n = 0
            for i, v in enumerate(rows):
                n += v["rows"]
                if n == 2048:
                    v["bytes"] += 40
                    rows[i + 1]["bytes"] -= 40
                    break
        with self.assertRaisesRegex(ValueError, "byte cut"):
            physical_check(s, c)

    def test_covered_zero(self):
        d = reader()
        result = project(d)
        self.assertTrue(result["stages"]["extract"]["empty"])
        self.assertEqual(result["replaced"], ["parquet_read"])
        del d["primary"]["inventory"]["extract"]
        with self.assertRaises(ValueError):
            validate(d)

    def test_no_counters_from_elapsed_time(self):
        for d in (flat(), reader()):
            before = project(d)
            for rec in [d["primary"], *d["primary"]["samples"]]:
                rec["wall"] = 0
                for v in rec["sched"].values():
                    for s in v["stages"].values():
                        s.update(work=999999999, gap=0, workers=8, span=1)
            self.assertEqual(project(d), before)

    def test_ledger(self):
        for d in (flat(), reader(), reader("plain"), reader("pages")):
            out = project(d)
            for p in P:
                cost = out["dispatch_ns"][p]
                for name, v in out["stages"].items():
                    if v.get("empty"):
                        continue
                    b = v["detail"][p]
                    self.assertGreaterEqual(b["ns"] + 1e-5, b["lower_ns"])
                    self.assertAlmostEqual(
                        b["ns"] * int(p), b["service_ns"] + b["idle_ns"]
                    )
                    self.assertAlmostEqual(
                        v["ns"][p], b["serial_ns"] + b["ns"] + b["remote_ns"]
                    )
                    self.assertAlmostEqual(b["ns"], b["overhead_ns"] + b["task_ns"])
                    if name in out["replaced"]:
                        self.assertEqual(
                            b["tasks"],
                            d["primary"]["sched"][p]["stages"][name]["tasks"],
                        )
                    cost += v["ns"][p]
                self.assertAlmostEqual(out["ms"][p] * 1e6, cost)
                self.assertEqual(pair(out, out, p)["decision"], "ABSTAIN")

    def test_retention(self):
        for name in (
            "delta/claims",
            "ripple/sites",
            "movies/serial",
            "grove/automatic",
        ):
            rec = read(a.tracepath(name))
            out = project(dict(version=VERSION, primary=rec, reuse=None, physical=None))
            self.assertEqual(out["replaced"], [])
            self.assertEqual(old(rec)["ms"], out["ms"])

    def test_different_layout(self):
        x, y = reader("flat"), reader("four")
        self.assertNotEqual(token(x["physical"]), token(y["physical"]))
        self.assertNotEqual(
            project(x)["stages"]["parquet_read"]["service"]["group"],
            project(y)["stages"]["parquet_read"]["service"]["group"],
        )


class Calibration(unittest.TestCase):
    def test_replay(self):
        b, c = book.calibrate()
        self.assertEqual(read(book.MODEL), b)
        self.assertEqual(read(book.CONTROL_CHECK), c)
        self.assertEqual(len(c["details"]), 17)
        for x in ("rows", "physical"):
            for p in P:
                self.assertLess(c[x]["v25"][p], c[x]["v24"][p])
        priced = set(b["rows"]["controls"])
        for item in b["physical"]["codecs"].values():
            priced.update(item["controls"])
        self.assertFalse(priced.intersection(c["details"]))
        self.assertEqual(len(priced), 39)

    def test_reader_hashes(self):
        real = read(HERE / "intervention.json")
        for name, r in real["results"].items():
            r["hashes"]["4"] = "0" * 16
            break

        def alter(path):
            return real if path.name == "intervention.json" else read(path)

        with (
            patch.object(readers, "read", side_effect=alter),
            self.assertRaises(ValueError),
        ):
            readers.setup()


class Metrics(unittest.TestCase):
    def test_matched_rows(self):
        rows = ['{"a":1,"b":0}', '{"a":3,"b":4}']
        result = corpus_b.change(rows, "rotate")
        self.assertNotEqual(rows, result)
        self.assertEqual(
            list(map(corpus_b.canonical, rows)), list(map(corpus_b.canonical, result))
        )

    def test_sequence(self):
        blocks = sequence()
        self.assertEqual(len(blocks), 3)
        self.assertEqual(blocks[0], blocks[2])
        self.assertEqual(blocks[1], blocks[0][::-1])
        self.assertEqual(len(set(map(tuple, blocks[0]))), 126)

    def test_complete_roster(self):
        # No validation data. One mock trace and equal observations everywhere.
        d = flat()
        forecast = a.estimates(d["primary"], read(a.MODEL)) | {"v25": project(d)}
        arms = {key: forecast for key, *_ in corpus_b.cases()}
        f = dict(arms=arms, pairs=actions(arms))
        fake = dict(schema_hash="a" * 16, arrow_hash="b" * 16)
        raw = {
            key: {
                p: dict(
                    bare=fake,
                    recorder=fake,
                    ipc="d" * 64,
                    ipc_legacy="b" * 16,
                    blocks_ms=[[4000.0] * 3 + [1.0] * 8 for _ in range(3)],
                )
                for p in P
            }
            for key in arms
        }
        res = evaluate_all(f, raw)
        for m in ("v23", "v24", "v25"):
            p = res[m]
            self.assertTrue(p["gates"]["parity"] and p["gates"]["ties"])
            self.assertFalse(p["gates"]["coverage"] or p["gates"]["ordering"])
            self.assertEqual(p["paired"]["ties"]["abstained"], 72)
            self.assertEqual(
                p["overall"]["wall4"]["interval"]["n"], 0 if m == "v23" else 42
            )
            self.assertEqual(len(p["sources"]), 16)
        raw["vectors/known"]["2"]["ipc"] = "f" * 64
        res = evaluate_all(f, raw)
        self.assertFalse(res["v25"]["gates"]["parity"])
        self.assertLess(res["v25"]["paired"]["all"]["parity"], 72)


@unittest.skipUnless(all(x.is_file() for x in (REC, LOCAL, a.CENSUS)), "native drivers")
class Integration(unittest.TestCase):
    def test_wrapped_key(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "repeat.parquet"
            pl.DataFrame({"labels": ['{"k":"s"}'] * 32}).write_parquet(path)
            d = distill(["infer", "labels", "map_labels"], path)
            self.assertIsNone(d["reuse"])
            self.assertEqual(project(d)["ms"], old(d["primary"])["ms"])

    def test_unchanged_ladder(self):
        with TemporaryDirectory() as tmp:
            p = Path(tmp) / "reader.parquet"
            files = {
                name: (rows, opts)
                for name, rows, opts in probe_files()
                if name.startswith("reader-check-")
            }
            rows, opts = files["reader-check-flat"]
            pl.DataFrame({"labels": rows}).write_parquet(p, **opts)
            spec = ["pipe", "labels", "map_labels_pipe", "labels.avsc"]
            a = distill(spec, p)
            rows, opts = files["reader-check-plainmany"]
            pl.DataFrame({"labels": rows}).write_parquet(p, **opts)
            b = layout_arm(spec, p, a["primary"])
            self.assertEqual(a["primary"]["samples"], b["primary"]["samples"])
            self.assertNotEqual(a["primary"]["read_ir"], b["primary"]["read_ir"])
            self.assertNotEqual(project(a)["ms"], project(b)["ms"])
