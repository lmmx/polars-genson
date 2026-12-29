import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

import polars as pl

from common import REC, P, read
from development import DEV, CASES
from experiment import CENSUS, PARITY, estimates, parity
from capture import distill
from evaluate import parity_ok
from pricing import MODEL, calibrate
from projector import project
from uncertainty import pair


def development(key):
    return dict(
        **read(DEV / (key + ".json")), arenas=read(DEV / (key + ".arenas.json"))
    )


class Projection(unittest.TestCase):
    def test_control_prices(self):
        self.assertEqual(calibrate(), read(MODEL))

    def test_ownership(self):
        for key in CASES:
            t = development(key)
            forecasts = estimates(t, read(MODEL))
            x = forecasts["v24"]
            for p in P:
                ns = x["dispatch_ns"][p]
                for k, d in x["stages"].items():
                    if d.get("empty"):
                        self.assertEqual(t["inventory"][k], "empty_marker")
                        self.assertEqual(d["ns"][p], 0)
                        continue
                    s = d["detail"][p]
                    self.assertAlmostEqual(
                        d["ns"][p], s["serial_ns"] + s["ns"] + s["remote_ns"]
                    )
                    self.assertAlmostEqual(s["ns"], s["task_ns"] + s["overhead_ns"])
                    self.assertGreaterEqual(s["ns"] + 1e-6, s["lower_ns"])
                    self.assertGreaterEqual(s["ns"] + 1e-6, s["ideal_ns"])
                    self.assertAlmostEqual(
                        s["idle_ns"], int(p) * s["ns"] - s["service_ns"]
                    )
                    ns += d["ns"][p]
                self.assertAlmostEqual(ns, x["ms"][p] * 1e6)
                self.assertEqual(pair(x, x, p)["decision"], "ABSTAIN")
                self.assertLess(x["bounds"]["wall" + p][0], x["ms"][p])
            if key == "r30_claims":
                self.assertEqual(x["stages"]["merge"]["detail"]["4"]["tasks"], 286)
                self.assertLess(
                    abs(x["stages"]["merge"]["ir"]["1"] / 34207514 - 1), 0.02
                )
            if key == "r30_sites":
                self.assertEqual(x["stages"]["merge"]["detail"]["4"]["groups"], 27)
                self.assertEqual(x["stages"]["merge"]["detail"]["4"]["tasks"], 148)

    def test_target_times_inert(self):
        t = development("r30_claims")
        before = project(t)
        for sample in [t, *t["samples"]]:
            sample["wall"] = 1234
            for obs in sample["sched"].values():
                obs["glue"] = 10**15
                for s in obs["stages"].values():
                    s.update(span=10**18, work=0, gap=1234, workers=0)
        self.assertEqual(project(t), before)

    def test_corruption(self):
        for change in (
            lambda t: t.update(version="2.3"),
            lambda t: t["samples"][0].update(skew=0.1),
            lambda t: t["samples"][-1]["counts"].pop("merge"),
            lambda t: t["arenas"].pop("4"),
            lambda t: t["sched"]["2"].update(read_parts=0),
            lambda t: t["samples"][0]["census"].update(driver="foreign"),
            lambda t: t.update(spec=["infer", "claims", "claims_infer", "sequential"]),
        ):
            t = development("r30_claims")
            change(t)
            with self.assertRaises(ValueError):
                project(t)

    @unittest.skipUnless(
        all(p.exists() for p in (REC, CENSUS, PARITY)), "build native witnesses"
    )
    def test_end_to_end(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "fresh.parquet"
            pl.DataFrame(
                {"labels": ['{"dev":"probe %d"}' % i for i in range(21)]}
            ).write_parquet(path)
            results = []
            for spec in (
                ["pipe", "labels", "map_labels_pipe", "labels.avsc"],
                ["cold_pipe", "labels", "map_labels"],
            ):
                t = distill(spec, path)
                r = project(t)
                self.assertEqual(r["stages"]["extract"]["ns"]["1"], 0)
                check = parity(spec, path, "2", t)
                self.assertTrue(parity_ok(check, True))
                results.append(check["ipc"])
            self.assertEqual(*results)
