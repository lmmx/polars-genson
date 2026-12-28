import unittest
from pathlib import Path

from scores import errors, historical, pair_summary


class Scoring(unittest.TestCase):
    def test_scale_and_wall_separate(self):
        e = errors({"1": 12, "2": 6, "4": 3}, {"1": 6, "2": 3, "4": 1.5})
        self.assertEqual(e["wall4"], 100)
        self.assertEqual(e["scale4"], 0)

    def test_zero_coverage_is_undefined(self):
        s = pair_summary(
            [
                dict(pred=0, actual=-6, parity=True, decision="ABSTAIN"),
                dict(pred=8, actual=5, parity=True, decision="STOP"),
            ],
            5,
        )
        self.assertIsNone(s["outside"]["conditional_accuracy"])
        self.assertEqual(s["outside"]["coverage"], 0)
        self.assertEqual(s["delta_error_pp"]["n"], 2)

    def test_published_pair_denominators(self):
        old = historical(Path(__file__).resolve().parents[1] / "v2_2/results")
        self.assertEqual(old["all"]["decided"], 15)
        self.assertEqual(old["all"]["n"], 20)
        self.assertEqual(old["outside"]["n"], 17)
        self.assertEqual(old["outside"]["decided"], 13)
        self.assertEqual(old["outside"]["correct"], 13)
        self.assertEqual(old["outside"]["raw_sign_ok"], 14)
