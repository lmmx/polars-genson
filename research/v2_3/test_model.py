import json
import unittest

from model import calibrate, decide, project
from trace_work import HERE
from validate import SPLIT


class Projection(unittest.TestCase):
    def setUp(self):
        self.probes = json.loads((HERE / "receipts/probes.json").read_text())
        self.model = calibrate(self.probes)
        self.assertEqual(self.model, json.loads((HERE / "model.json").read_text()))

    def control(self, i):
        r = self.probes["records"][i]
        s = {
            **r["sample"],
            "counts": r["counts"],
            "sched": {k: v[0] for k, v in r["schedules"].items()},
            "visits": {k: v["visits"] for k, v in r["schedules"]["1"][0]["stages"].items()},
        }
        return dict(
            spec=r["spec"],
            samples=[s],
            chunks={p: [1] * 16 for p in ["1", "2", "4"]},
            rows=s["rows"],
            bytes=s["bytes"],
        )

    def test_calibration_provenance(self):
        self.probes["c0"] = SPLIT["reserve"]["s50"]
        with self.assertRaises(ValueError):
            calibrate(self.probes)

    def test_timing_blind_conservation(self):
        for i in range(len(self.probes["records"])):
            trace = self.control(i)
            a = project(trace)
            for p, sched in trace["samples"][0]["sched"].items():
                total = sum(s["serial_ns"] + s["task_ns"][p] for s in a["stages"].values())
                self.assertAlmostEqual(total + a["dispatch_ns"][p], a["ms"][p] * 1e6, places=5)
                sched["window"] = sched["glue"] = 10**18
                for stage in sched["stages"].values():
                    stage["span"] = stage["gap"] = stage["work"] = 10**18
            self.assertEqual(a, project(trace))

    def test_serial_and_forced_merge(self):
        m = project(self.control(0))["stages"]["merge"]
        self.assertGreater(m["serial_ns"], 0)
        self.assertEqual(m["task_ns"]["4"], 0)
        forced = project(self.control(3))["stages"]["merge"]
        self.assertGreater(forced["task_ns"]["4"], 0)
        self.assertGreater(forced["serial_ns"], 0)
        self.assertNotIn("merge", project(self.control(5))["stages"])

    def test_decision_precision(self):
        base = {"ms": {"4": 100.0}}
        tiny = decide(base, {"ms": {"4": 100.00001}}, "4")
        self.assertGreater(tiny["pred"], 0)
        self.assertEqual(tiny["decision"], "ABSTAIN")
