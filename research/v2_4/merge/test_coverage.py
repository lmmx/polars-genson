"""Disjoint shape contrasts, worker accounting and raw escalation evidence."""

import json
import unittest

from .census import HERE
from .growth import coverage, grow, merge_work
from .stretch import calibrate, verify


def read(name):
    return json.loads((HERE / f"receipts/{name}.json").read_text())


def frame(rec):
    c = rec["census"]
    return {
        "rows": c["rows"],
        "bytes": c["bytes"],
        "census": c,
        "counts": {"merge": {"Ir": rec["Ir"]["merge"]}},
    }


class CoverageTest(unittest.TestCase):
    def test_balance(self):
        self.assertEqual(calibrate(), json.loads((HERE / "stretch.json").read_text()))

    def test_timer_coverage(self):
        control = read("stretch")["records"]["nested"]
        obs = control["sweeps"]["4"]
        obs["samples"][2][2][0][3] += 1
        with self.assertRaisesRegex(ValueError, "missing callbacks"):
            verify(control["census"], obs, 4)

    def test_branch(self):
        stress = read("stress")
        escalation = read("escalation")
        lo, hi = frame(stress["low"]), frame(stress["high"])
        flat = stress["0"]["census"]
        self.assertEqual(coverage(flat, hi["census"]), [])
        self.assertFalse(escalation["0"])
        for name in ("64", "256"):
            target = frame(stress[name])
            self.assertEqual(merge_work(target["census"]), merge_work(flat))
            expected = {
                "forced_nested_objects",
                "forced_schema_diversity",
                "forced_lists",
                "forced_property_batches",
            }
            self.assertEqual(set(coverage(target["census"], hi["census"])), expected)
            larger = frame(escalation[name][0])
            self.assertEqual(larger["rows"], 2 * hi["rows"])
            self.assertFalse(coverage(target["census"], larger["census"]))
            raw = grow("merge", lo, hi, target)
            recovered = grow("merge", lo, larger, target)
            actual = stress[name]["Ir"]["merge"]
            self.assertGreater(abs(raw / actual - 1), abs(recovered / actual - 1))

    def test_transfer(self):
        matched = read("matched")["records"]
        for name, trial in read("transfer").items():
            full = trial[2] if len(trial) == 3 else matched[name]
            lo, hi, target = map(frame, [trial[0], trial[1], full])
            self.assertFalse(coverage(target["census"], hi["census"]))
            self.assertGreater(grow("merge", lo, hi, target), 0)
            self.assertEqual(coverage(target["census"], target["census"]), [])


if __name__ == "__main__":
    unittest.main()
