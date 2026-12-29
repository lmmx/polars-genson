"""Tests on earlier controls. No split-C data is needed."""

from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
import json
from context_c import B, WITNESS, P, VERSION, read
import experiment_c as study
from service_c import MODEL, extend, project, calibrate, project_b, mix, pair
from evidence import checked
from probes import vectors
from sources_c import transform, canonical


def control(label="permute"):
    # 'rpath_000' and all the original path control keys are nine bytes.
    d = read(B / f"checks/path-12-{label}.json")
    groups = {}
    for p in P:
        blocks = checked(d["primary"]["arenas"][p], d["reuse"]["blocks"][p])
        groups[p] = []
        for b in blocks:
            row = [0] * 32
            row[9] = b["key_visits"] - b["key_hits"] - b["keys"]
            groups[p].append(row)
    return dict(
        version=VERSION,
        prior=d,
        key_profile=dict(driver=read(MODEL)["driver"], histograms=groups),
    )


class Isolated(unittest.TestCase):
    def test_calibration(self):
        book = read(MODEL)
        self.assertEqual(book, calibrate(book["driver"]))

    def test_lengths(self):
        freq = [0] * 32
        freq[0] = 2
        freq[7] = 4
        freq[19] = 2
        freq[31] = 3
        self.assertEqual(mix(freq), {"7": 7, "31": 4})

    def test_inactive(self):
        d = control("stable")
        before = project_b(d["prior"])
        after = project(d)
        for k in ("ms", "bounds"):
            self.assertEqual(before[k], after[k])
        for p in P:
            bill = after["stages"]["rows"]["lookup"][p]
            self.assertEqual(bill["paid_ns"], 0)
            self.assertEqual(bill["debit_ns"], 0)

    def test_ownership(self):
        d = control()
        before = project_b(d["prior"])
        after = project(d)
        rows = after["stages"]["rows"]
        self.assertEqual(rows["ir"], before["stages"]["rows"]["ir"])
        for name, stage in before["stages"].items():
            if name != "rows":
                self.assertEqual(stage, after["stages"][name])
        for p in P:
            bill = rows["lookup"][p]
            self.assertAlmostEqual(
                sum(bill["counts"].values()), (2048 - 4 * int(p)) * 12
            )
            self.assertGreater(bill["paid_ns"], bill["debit_ns"])
            self.assertLess(bill["debit_ns"], bill["before_ns"])
            self.assertAlmostEqual(
                rows["detail"][p]["service_ns"],
                bill["before_ns"] - bill["debit_ns"] + bill["paid_ns"],
            )
            self.assertEqual(pair(after, after, p)["decision"], "ABSTAIN")

    def test_missing(self):
        for f in (
            lambda d: d.update(version="old"),
            lambda d: d.update(key_profile=None),
            lambda d: d["key_profile"].update(driver="a" * 64),
            lambda d: d["key_profile"]["histograms"].pop("1"),
            lambda d: d["key_profile"]["histograms"]["4"].pop(),
            lambda d: d["key_profile"]["histograms"]["2"][0].pop(),
            lambda d: d["key_profile"]["histograms"]["1"][0].__setitem__(0, True),
            lambda d: d["key_profile"]["histograms"]["2"][1].__setitem__(1, 1),
        ):
            d = control()
            f(d)
            with self.assertRaises(ValueError):
                project(d)

    @unittest.skipUnless(WITNESS.is_file(), "native key driver")
    def test_decoded_bytes_and_overflow(self):
        from merge.census import census

        keys = ["é", "家", "c" * 64]
        with TemporaryDirectory() as d:
            path = Path(d) / "u.ndjson"
            for escaped in (True, False):
                rows = []
                for i in range(96):
                    j = i % 3
                    rows.append(
                        json.dumps(
                            {k: i for k in keys[j:] + keys[:j]}, ensure_ascii=escaped
                        )
                    )
                path.write_text("\n".join(rows) + "\n")
                for p in P:
                    c = census(
                        ["infer", "item", "default_ndjson"],
                        path,
                        int(p),
                        binary=WITNESS,
                    )
                    for b in c["blocks"]:
                        self.assertEqual(
                            {i: x for i, x in enumerate(b["repeat"]) if x},
                            {i: b["rows"] - 1 for i in (2, 3, 31)},
                        )

    def test_transform(self):
        objects = [{"x": "q", "z": i, "û": True} for i in range(100)]
        rows = transform(objects, "plain")
        for arm in ("rotate", "burst", "rare"):
            altered = transform(objects, arm)
            self.assertNotEqual(rows, altered)
            self.assertEqual(rows[0], altered[0])
            self.assertEqual(list(map(canonical, rows)), list(map(canonical, altered)))

    def test_scores(self):
        d = control()
        methods = dict(v25=project_b(d["prior"]), v26=project(d))
        arms = {k: methods for k, *_ in study.cases()}
        forecast = dict(arms=arms, pairs=study.actions(arms))
        h = dict(schema_hash="c" * 16)
        fake = {
            k: {
                p: dict(bare=h, recorder=h, blocks_ms=[[12.0] * 11 for _ in range(3)])
                for p in P
            }
            for k in arms
        }
        result = study.metrics(forecast, fake)
        self.assertFalse(result["promote"])
        self.assertEqual(len(study.sequence()[0]), 168)
        for k in ("v25", "v26"):
            self.assertEqual(result[k]["paired"]["ties"]["abstained"], 126)
            self.assertTrue(result[k]["gates"]["parity"])
            self.assertEqual(result[k]["paired_by_source"]["public"]["all"]["n"], 63)
            self.assertEqual(result[k]["paired_by_source"]["generated"]["all"]["n"], 63)
            self.assertFalse(result[k]["gates"]["coverage"])
            self.assertEqual(result[k]["overall"]["wall4"]["interval"]["n"], 56)

    @unittest.skipUnless(WITNESS.is_file(), "native key driver")
    def test_exact_native(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "rows.ndjson"
            for label in ("stable", "permute", "switch"):
                path.write_text("\n".join(vectors(12, label)) + "\n")
                d = control(label)
                self.assertEqual(extend(d["prior"], path), d)
