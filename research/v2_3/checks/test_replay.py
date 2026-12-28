"""Adversarial replay checks outside the frozen model."""

import copy
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(HERE))
from model import project

sys.path.insert(0, str(HERE))  # trace_work prepends the legacy sampler directory.
from pipeline import audit


class Replay(unittest.TestCase):
    def test_xl(self):
        for path in [HERE / "receipts/diagnostic_xl.json", HERE / "results/xl.json"]:
            trace = json.loads(path.read_text())
            self.assertEqual([s["rows"] for s in trace["samples"]], [16, 32])
            for s in trace["samples"]:
                self.assertGreater(s["counts"]["merge"]["Ir"], 0)
                self.assertEqual(s["sched"]["4"]["stages"]["rows"]["tasks"], 16)
            damaged = copy.deepcopy(trace)
            damaged["samples"][0]["counts"]["merge"]["Ir"] = 0
            with self.assertRaises(ValueError):
                project(damaged)
            damaged = copy.deepcopy(trace)
            damaged["samples"][0]["rows"] = 4
            with self.assertRaises(ValueError):
                project(damaged)

    def test_receipt_substitution(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "results"
            shutil.copytree(HERE / "results", out)
            self.assertTrue(audit(out)["integrity"])
            for file in ["actual.json", "predictions.json", "s10_sites.json", "xl.json"]:
                path = out / file
                original = path.read_bytes()
                if file == "actual.json":
                    changed = json.loads(original)
                    for r in changed["workloads"]["xl"]["1"]["runs"]:
                        r["wall"] *= 2
                    path.write_text(json.dumps(changed))
                else:
                    path.write_bytes(original + b" ")
                with self.assertRaises(ValueError, msg=file):
                    audit(out)
                path.write_bytes(original)

    def test_publication_order_and_immutability(self):
        def git(*args):
            return subprocess.check_output(["git", *args], cwd=HERE.parents[1])

        chain = ["29822a6", "d7a6b54", "cfd8bd0", "1f0f5ee", "9c83140", "28301bb", "HEAD"]
        for older, newer in zip(chain, chain[1:]):
            git("merge-base", "--is-ancestor", older, newer)
        git("diff", "--exit-code", "28301bb", "--", "research/v2_3/results")
        git("diff", "--exit-code", "1f0f5ee", "--", "research/v2_3/freeze.json")
        git("diff", "--exit-code", "d7a6b54", "--", "research/v2_3/split.json")
        for revision, file in [("1f0f5ee", "predictions.json"), ("9c83140", "actual.json")]:
            self.assertFalse(git("ls-tree", revision, "research/v2_3/results/" + file))
        changed = git("diff", "--name-only", "9c83140", "28301bb").decode().splitlines()
        self.assertEqual(
            changed, ["research/v2_3/results/actual.json", "research/v2_3/results/report.json"]
        )

    def test_unsampled_counts(self):
        from trace_work import digest
        from ablation import main

        receipts = HERE / "receipts"
        self.assertEqual(main(), json.loads((receipts / "ablation.json").read_text()))
        observed = json.loads((HERE / "results/actual.json").read_text())["workloads"]
        routes = json.loads((receipts / "routes.json").read_text())["records"]
        for name, key in [
            ("diagnostic", None),
            ("reserve", "xl"),
            ("r30_claims", "r30_claims"),
            ("r30_sites", "r30_sites"),
        ]:
            path = HERE / "results" / (key + ".json") if key else receipts / "diagnostic_xl.json"
            full = json.loads((receipts / f"full_{name}.json").read_text())
            trace = json.loads(path.read_text())
            self.assertEqual(full["source"], trace["sha256"])
            self.assertEqual(full["trace"], digest(path))
            expected = (
                observed[key]["1"]["bare"]["schema_hash"]
                if key
                else next(r["1"]["hash"] for r in routes if r["kind"] == "xl" and r["n"] == 120)
            )
            self.assertEqual(full["schema"], expected)
            work = {k: v["Ir"] for k, v in full["counts"].items()}
            forecast = {k: v["Ir"] for k, v in project(trace)["stages"].items()}
            work["total"] = sum(work.values())
            forecast["total"] = sum(forecast.values())
            self.assertEqual(work, full["actual_ir"])
            self.assertEqual(forecast, full["predicted_ir"])
            self.assertEqual(
                full["errors_pct"], {k: 100 * (forecast[k] / v - 1) for k, v in work.items()}
            )

    def test_route_witnesses(self):
        matrix = json.loads((HERE / "receipts/routes.json").read_text())["records"]
        hashes = {}
        for rec in matrix:
            n = rec["n"]
            for p in (1, 2, 4):
                cell = rec[str(p)]
                parallel = rec["route"] == "parallel" or (n >= 10 and rec["route"] == "auto")
                self.assertEqual(cell["merge_ns"] > 0, parallel)
                self.assertEqual(hashes.setdefault(rec["sample"], cell["hash"]), cell["hash"])
                block = (n + 4 * p - 1) // (4 * p)
                self.assertEqual(cell["tasks"], (n + block - 1) // block if parallel else 0)
