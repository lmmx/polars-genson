"""Unit tests for Wave 2 (M2) static inventory, competing interfaces, and C6 generator."""

import json
import math
import unittest
from pathlib import Path

from m1_design import HERE
from m2_c6 import _build_c6_datasets, _quartet_seq, build_c6_cells
from m2_interfaces import (
    TAU_LOG_PCT,
    Contract,
    RuntimeState,
    _ht_makespan_ns,
    predict_all,
    predict_i1,
    winkler_score,
)
from work_inventory import extract_inventory

CAL = json.loads((HERE / "records" / "m2_calibration.json").read_text())


class TestWorkInventory(unittest.TestCase):
    def test_flat_vs_nested_oos(self):
        flat = ['{"a":"hello","b":123}', '{"a":"world","b":456}']
        inv_f = extract_inventory(flat, name="flat")
        self.assertFalse(inv_f["out_of_support"])
        self.assertEqual(inv_f["n_list_items"], 0)
        self.assertEqual(inv_f["n_nested_objs"], 0)

        nested = ['{"id":0,"items":[{"x":1},{"x":2}]}']
        inv_n = extract_inventory(nested, name="nested")
        self.assertTrue(inv_n["out_of_support"])
        self.assertEqual(inv_n["n_list_items"], 2)
        self.assertEqual(inv_n["n_nested_objs"], 2)

    def test_wide_and_escapes(self):
        row = '{"\\u0061":"\\u0062",   "c":1}'
        inv = extract_inventory([row] * 4, name="esc")
        t = inv["by_p"]["1"]["totals"]
        self.assertEqual(t["key_esc_visits"], 4)
        self.assertEqual(t["bytes_key_esc"], 24)
        self.assertEqual(t["bytes_val_esc"], 24)
        self.assertEqual(t["bytes_ws"], 12)


class TestInterfaces(unittest.TestCase):
    def test_ht_makespan_limits(self):
        ht = {1: 1.0, 2: 1.8, 3: 2.3, 4: 3.5}
        # Uniform blocks -> W / ht_eff[P]
        uniform = [100.0] * 16
        self.assertAlmostEqual(_ht_makespan_ns(uniform, 4, ht), 1600.0 / 3.5, places=6)
        # Single straggler -> runs solo at ht_eff[1] = 1.0
        straggler = [1000.0] + [0.0] * 15
        self.assertAlmostEqual(_ht_makespan_ns(straggler, 4, ht), 1000.0, places=6)

    def test_true_null_zero_epistemic_and_honest_fresh_abstention(self):
        rows = ['{"a":"xxxx","b":"yyyy","c":1,"d":2}'] * 2000
        inv = extract_inventory(rows, name="null")
        # 1T/2T/4T warm -> TIE; 4T fresh -> UNRESOLVABLE_AT_N
        for p in (1, 2, 4):
            res_w = predict_i1(inv, inv, RuntimeState(), RuntimeState(), Contract(p, "warm", 16, 16), CAL)
            self.assertEqual(res_w["y_hat_pct"], 0.0)
            self.assertEqual(res_w["regime_range_pct"], [0.0, 0.0])
            self.assertEqual(res_w["verdict"], "TIE")
        res_f4 = predict_i1(inv, inv, RuntimeState(), RuntimeState(), Contract(4, "fresh", 16, 16), CAL)
        self.assertEqual(res_f4["verdict"], "UNRESOLVABLE_AT_N")

    def test_oos_and_regime_dependent(self):
        ds = _build_c6_datasets()
        inv_a = extract_inventory(ds["f8b_arr2"], name="a")
        inv_b = extract_inventory(ds["f8b_arr8"], name="b")
        preds = predict_all(inv_a, inv_b, RuntimeState(), RuntimeState(), Contract(2, "warm", 16, 16), CAL)
        self.assertEqual(preds["I1"]["verdict"], "OUT_OF_SUPPORT")
        self.assertNotEqual(preds["I0_naive"]["verdict"], "OUT_OF_SUPPORT")
        self.assertNotEqual(preds["I2"]["verdict"], "OUT_OF_SUPPORT")

        # F7b unspecified purge flips GO <-> STOP -> REGIME_DEPENDENT
        fa = extract_inventory(ds["f7b_a"], name="f7b_a")
        fb = extract_inventory(ds["f7b_b"], name="f7b_b")
        su = RuntimeState(purge_policy="unspecified")
        r_unspec = predict_i1(fa, fb, su, su, Contract(1, "warm", 16, 16), CAL)
        self.assertEqual(r_unspec["verdict"], "REGIME_DEPENDENT")

    def test_winkler_score_exact(self):
        self.assertAlmostEqual(winkler_score(-2.0, 4.0, 1.0), 6.0)
        self.assertAlmostEqual(winkler_score(-2.0, 4.0, 5.0), 6.0 + 40.0 * 1.0)
        self.assertAlmostEqual(winkler_score(-2.0, 4.0, -3.5), 6.0 + 40.0 * 1.5)


class TestC6Design(unittest.TestCase):
    def test_quartet_balance(self):
        seq = _quartet_seq([0, 0, 0], [1, 0, 0], 4, 16, flip=False)
        self.assertEqual(len(seq), 40)
        ret = seq[8:]
        self.assertEqual(sum(1 for c in ret if c[0] == 0), 16)
        self.assertEqual(sum(1 for c in ret if c[0] == 1), 16)

    def test_c6_datasets_invariants(self):
        ds = _build_c6_datasets()
        # F3 matched bytes & row count
        self.assertEqual(len(ds["f3_val_esc"]), len(ds["f3_key_esc"]))
        self.assertEqual(
            sum(len(r) for r in ds["f3_val_esc"]),
            sum(len(r) for r in ds["f3_key_esc"]),
        )
        # F6 identical total bytes & row counts across even/skew_mid/skew_hi
        b_even = sum(len(r) for r in ds["f6_even"])
        self.assertEqual(b_even, sum(len(r) for r in ds["f6_skew_mid"]))
        self.assertEqual(b_even, sum(len(r) for r in ds["f6_skew_hi"]))
        # F5b identical total bytes across 4k and 16k
        self.assertEqual(sum(len(r) for r in ds["f5b_4k"]), sum(len(r) for r in ds["f5b_16k"]))
        # Disjoint from dev data hashes
        w1_frz = json.loads((HERE / "records" / "freeze_m1.json").read_text())
        dev_hashes = {v["ordered"] for v in w1_frz["inputs"].values()} | {
            v["sha256"] for v in w1_frz["inputs"].values()
        }
        for name, rows in ds.items():
            inv = extract_inventory(rows, name=name)
            self.assertNotIn(inv["ordered_sha256"], dev_hashes)


if __name__ == "__main__":
    unittest.main()
