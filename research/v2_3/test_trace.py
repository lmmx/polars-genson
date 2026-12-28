import struct
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from trace_work import (
    DRIVER,
    STAGES,
    capture,
    partitions,
    schedule,
    slices,
    verify_route,
)

SPEC = ["infer", "claims", "claims_infer"]


class Trace(unittest.TestCase):
    def test_sizes(self):
        for n in [1, 2, 4, 9, 10, 11, 12, 15, 16, 17, 20, 32, 120, 10000]:
            for row in ["{}", "x" * 200001 if n <= 120 else "abc"]:
                for m in slices([row] * n, SPEC):
                    self.assertEqual(n >= 10, m >= 10)
                    self.assertTrue(0 < m <= n)
        self.assertEqual(slices(["x" * 210000] * 120, SPEC), [16, 32])
        with self.assertRaises(ValueError):
            slices([], SPEC)

    def test_calls(self):
        def part(name):
            return f"\npart: 1\ndesc: Trigger: Client Request: cfar.{name}\nevents: Ir Dr Dw\ntotals: 12 2\n"

        raw = (
            (part("glue") + part("merge")) * 2
            + part("end")
            + part("tail").replace("Client Request: cfar.tail", "Program termination")
        )
        counts, visits = partitions(raw)
        self.assertEqual(counts["merge"], {"Ir": 24, "Dr": 4, "Dw": 0})
        self.assertEqual(visits["merge"], 2)
        self.assertEqual(counts["glue"]["Ir"], 48)
        for bad in [raw[:-25], raw.replace("merge", "other"), part("glue") + raw]:
            with self.assertRaises((KeyError, ValueError)):
                partitions(bad)

    def test_parallel_task_union_and_repeated_spans(self):
        # Parallel work = 20, occupied time = 15, gaps = 15, unmarked = 10.
        events = [
            (1, 0, 0, 0, 0, 20, 0),
            (1, 3, 0, 0, 2, 12, 1),
            (1, 3, 1, 1, 7, 17, 1),
            (1, 0, 0, 0, 25, 35, 0),
        ]
        header = "sched 1\nmeta enter_ns 0\nmeta exit_ns 40\nthreads 2\nevents 4\n"
        header += "".join(f"stage {i} {s}\n" for i, s in enumerate(STAGES)) + "end\n"
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "sample"
            path.write_bytes(
                header.encode() + b"".join(struct.pack("<BBHIQQQ", *e) for e in events)
            )
            w = schedule(path)
            self.assertEqual(w["glue"], 10)
            self.assertEqual(w["stages"]["merge"]["gap"], 15)
            self.assertEqual(w["stages"]["merge"]["work"], 20)
            events[2] = (1, 3, 0, 1, 4, 8, 1)
            path.write_bytes(
                header.encode() + b"".join(struct.pack("<BBHIQQQ", *e) for e in events)
            )
            m = schedule(path)["stages"]["merge"]
            self.assertEqual((m["work"], m["nested"], m["gap"]), (10, 4, 20))
            path.write_bytes(path.read_bytes()[:-1])
            with self.assertRaises(ValueError):
                schedule(path)

    def test_missing_merge_fails_closed(self):
        with self.assertRaises(ValueError):
            verify_route(
                SPEC,
                12,
                {"rows": {}, "glue": {}},
                {"rows": 1},
                {"1": {"stages": {"rows": {"tasks": 4, "visits": 1}}}},
            )

    @unittest.skipUnless(DRIVER.is_file(), "build recorder first")
    def test_live_boundary(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "rows.ndjson"
            spec = ["infer", "row", "default_ndjson"]
            for n in [1, 4, 9, 10, 12, 16, 17, 101]:
                path.write_text('{"x":42}\n' * n)
                for p in [1, 2, 4]:
                    _, s = capture(spec, path, p)
                    self.assertEqual("merge" in s["stages"], n >= 10)
                    self.assertEqual(bool(s["stages"]["rows"]["tasks"]), n >= 10)
