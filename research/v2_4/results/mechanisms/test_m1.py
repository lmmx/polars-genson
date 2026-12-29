"""Unit tests for M1 Wave 1 schedule invariants, data hygiene, and forensics."""

import json
import unittest
from pathlib import Path

from m1_design import (
    DEV_SOURCES,
    FORBIDDEN_SOURCES,
    PLUMBING_SOURCE,
    canary_checksum,
    compute_canary_table,
    inventory,
    plan_hash,
    schedule,
)

HERE = Path(__file__).resolve().parent


class TestM1Design(unittest.TestCase):
    def setUp(self):
        self.inv = inventory()
        self.cal = compute_canary_table(500_000.0, 2_000_000.0, self.inv)

    def test_no_forbidden_sources(self):
        self.assertEqual(set(self.inv), {*DEV_SOURCES, PLUMBING_SOURCE})
        for bad in FORBIDDEN_SOURCES:
            self.assertNotIn(bad, self.inv)
        for ctrl in ("C1", "C2", "C3", "C4", "C5"):
            for ep in schedule(ctrl, self.cal):
                for job in ep:
                    self.assertIn(job["src"], DEV_SOURCES)
                    self.assertNotIn(job["src"], FORBIDDEN_SOURCES)

    def test_determinism(self):
        for ctrl in ("C1", "C2", "C3", "C4", "C5"):
            self.assertEqual(plan_hash(ctrl, self.cal), plan_hash(ctrl, self.cal))

    def test_c1_structure_and_direct_1t_safety(self):
        eps = schedule("C1", self.cal)
        self.assertEqual(len(eps), 4)
        jobs = [j for ep in eps for j in ep]
        # C1d genson direct_1t MUST use m1_sync_bare (never m1_bare) to prevent 1T spawn pileup
        for j in jobs:
            if j["direct_1t"] and j["copies"] > 0:
                self.assertEqual(j["bin"], "m1_sync_bare")
            if j["sub"] == "C1s":
                self.assertEqual(j["copies"], 0)
            if j["sub"] == "C1a":
                self.assertEqual(len(j["pools"]), 3)
                for pool in j["pools"]:
                    self.assertEqual(len(pool), 40)
                    # Retained calls balanced 16 genson / 16 canary
                    ret = pool[8:]
                    self.assertEqual(sum(1 for c in ret if c[0] == 0), 16)
                    self.assertEqual(sum(1 for c in ret if c[0] == 2), 16)

    def test_c2_latin_square_and_transition_warmups(self):
        jobs = [j for ep in schedule("C2") for j in ep]
        c2b_bare = [j for j in jobs if j["sub"] == "C2b_bare"]
        self.assertEqual(len(c2b_bare), 3 * 3 * 16)
        for j in c2b_bare:
            self.assertEqual(len(j["pools"][0]), 80)  # 4 blocks x (4 warm + 16 ret)
        c2b_tr = [j for j in jobs if j["sub"] == "C2b_traced"]
        self.assertEqual(len(c2b_tr), 3 * 3 * 8)
        for j in c2b_tr:
            self.assertEqual(len(j["pools"][0]), 48)  # 4 blocks x (4 warm + 8 ret)

    def test_c3_fixed_slot_and_matched_barrier(self):
        jobs = [j for ep in schedule("C3") for j in ep]
        # C3b has balanced triplets of DROP_MODE 0, 1, 2
        c3b = [j for j in jobs if j["sub"] == "C3b"]
        self.assertEqual(len(c3b), 48)
        for j in c3b:
            ret = j["pools"][0][12:]
            for dm in (0, 1, 2):
                self.assertEqual(sum(1 for c in ret if c[5] == dm), 12)
        # C3c holds a_slot fixed across all 3 pools of one process
        c3c = [j for ep in schedule("C3") for j in ep if j["sub"] == "C3c"]
        self.assertEqual(len(c3c), 3 * 3 * 2 * 16)
        for j in c3c:
            self.assertEqual(len(j["pools"]), 3)
            self.assertIn(j["a_slot"], (0, 1))

    def test_c4_pin_modes_and_aslr(self):
        jobs = [j for ep in schedule("C4") for j in ep]
        c4a = [j for j in jobs if j["sub"] == "C4a"]
        self.assertEqual(len(c4a), 2 * 10 * 12)
        c4b = [j for j in jobs if j["sub"] == "C4b"]
        self.assertEqual(len(c4b), 2 * 3 * 2 * 24)
        for j in c4b:
            self.assertEqual(len(j["pools"][0]), 36)  # 4 warm + 32 retained

    def test_c5_capture_triplets(self):
        jobs = [j for ep in schedule("C5") for j in ep]
        c5t = [j for j in jobs if j["sub"] == "C5_traced"]
        self.assertEqual(len(c5t), 3 * 3 * 16)
        for j in c5t:
            ret = j["pools"][0][12:]
            for cap in (0, 1, 2):
                self.assertEqual(sum(1 for c in ret if c[3] == cap), 12)

    def test_canary_checksum(self):
        self.assertEqual(canary_checksum(1, 1), f"{4 * 210729:016x}")

    def test_forensics_json_matches_repeatability(self):
        fj = json.loads((HERE / "forensics.json").read_text())
        self.assertEqual(
            fj["sizing_temporal"]["cross_source_pairs"], 579
        )
        self.assertEqual(len(fj["zero_alloc_scans"]["four_thread_lockstep_states"]), 12)


if __name__ == "__main__":
    unittest.main()
