import copy
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from common import REC, P
from inventory import expected, witness, verify
from capture import simulate
import polars as pl

INFER = ["infer", "item", "default_ndjson"]
KNOWN = ["pipe", "labels", "map_labels_pipe", "labels.avsc"]


class Inventory(unittest.TestCase):
    def test_route_matrix(self):
        for n in (1, 8, 9, 10, 11, 100, 101):
            for extra in ([], ["parallel"], ["sequential"]):
                route, stages, states = expected(INFER + extra, n)
                use = extra == ["parallel"] or not extra and n >= 10
                self.assertEqual("interned" if use else "sequential", route)
                self.assertEqual("merge" in stages, use)
                self.assertEqual("not_on_route", states["avro"])
        self.assertEqual(expected(KNOWN, 100)[2]["extract"], "empty_marker")
        self.assertEqual(expected(KNOWN, 100)[2]["normalise"], "inside_decode")
        self.assertEqual(
            expected(["cold_pipe", "claims", "claims_cold_pipe"], 101)[2]["extract"],
            "work",
        )
        with self.assertRaises(ValueError):
            expected(["infer", "x", "unknown"], 100)

    @unittest.skipUnless(REC.exists(), "build inventory recorder first")
    def test_pipeline(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "rows.parquet"
            data = pl.DataFrame({"labels": ['{"x":"some value"}'] * 167})
            for step in (167, 25):
                data.write_parquet(path, row_group_size=step)
                sample = dict(
                    **simulate(KNOWN, path),
                    inventory=expected(KNOWN, 167)[2],
                    sched={p: witness(KNOWN, path, int(p)) for p in P},
                )
                self.assertEqual(verify(KNOWN, sample, calibration=True), "known")
                self.assertEqual(sample["sched"]["1"]["read_parts"] == 0, step == 167)
                self.assertGreater(sample["counts"]["extract"]["Ir"], 0)
                # Empty extraction still needs the instrumentation witness.
                for name in ("extract", "decode", "drop"):
                    bad = copy.deepcopy(sample)
                    bad["total_ir"] -= bad["counts"].pop(name)["Ir"]
                    bad["order"].remove(name)
                    del bad["visits"][name]
                    bad["visits"]["glue"] -= 1
                    for sched in bad["sched"].values():
                        sched["order"].remove(name)
                        del sched["stages"][name]
                    with self.assertRaises(ValueError):
                        verify(KNOWN, bad, calibration=True)
                for field in ("read_parts", "rows", "bytes"):
                    bad = copy.deepcopy(sample)
                    bad["sched"]["1"][field] += 1
                    with self.assertRaises(ValueError):
                        verify(KNOWN, bad, calibration=True)
                for field in ("tasks", "weight", "visits"):
                    bad = copy.deepcopy(sample)
                    bad["sched"]["2"]["stages"]["decode"][field] -= 1
                    with self.assertRaises(ValueError):
                        verify(KNOWN, bad, calibration=True)
                sample["total_ir"] += 1
                with self.assertRaises(ValueError):
                    verify(KNOWN, sample, calibration=True)


class Structural(unittest.TestCase):
    def test_missing_census_and_wrong_weights(self):
        from common import HERE, read

        record = read(HERE / "receipts/development/r30_sites.json")
        self.assertEqual(verify(record["spec"], record, False), "forced")
        del record["census"]
        with self.assertRaisesRegex(ValueError, "census"):
            verify(record["spec"], record, False)
        record = read(HERE / "receipts/development/r30_claims.json")
        self.assertEqual(verify(record["spec"], record, False), "interned")
        weights = record["sched"]["2"]["stages"]["rows"]["weights"]
        weights[0] += 1
        weights[1] -= 1
        with self.assertRaisesRegex(ValueError, "chunk"):
            verify(record["spec"], record, False)
