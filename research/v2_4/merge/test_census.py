"""Counter conservation, route rejection and optional live shipped-code checks."""

import json
import tempfile
import unittest
from pathlib import Path

from .census import DRIVER, HERE, census, validate


def example_data():
    # All rows have the same byte count, with 16 distinct roots. The two
    # branches feed children in different orders, so both actually merge.
    return "".join(
        json.dumps({"x": {f"k{i % 16:02}": 9}, "y": {f"k{(i + 1) % 16:02}": 9}}) + "\n"
        for i in range(64)
    )


def example():
    return json.loads((HERE / "example.json").read_text())


class Integrity(unittest.TestCase):
    def test_nested_coverage(self):
        c = example()
        validate(c)
        self.assertEqual(c["distinct"], 16)
        self.assertEqual(c["merge"]["row_tasks"], 4)
        self.assertEqual(c["merge"]["property_tasks"], 2)
        self.assertEqual(c["property_groups"], [[17, 17]])
        self.assertEqual(c["accumulator"]["aliases"], 30)
        self.assertEqual(c["admitted"], 16)

    def test_inconsistent(self):
        for field in ("admitted", "hashed", "distinct", "chunk_size"):
            c = example()
            c[field] = 0
            with self.assertRaises(ValueError):
                validate(c)
        for field in (
            "row_tasks",
            "property_tasks",
            "property_batches",
            "absorbed",
            "fresh",
            "aliases",
        ):
            c = example()
            c["merge"][field] -= 1
            with self.assertRaises(ValueError):
                validate(c)

    def test_missing(self):
        c = example()
        c["property_groups"] = []
        with self.assertRaisesRegex(ValueError, "property"):
            validate(c)
        c = example()
        c["merge"].pop("skipped")
        with self.assertRaises(ValueError):
            validate(c)
        c = example()
        c["route"] = "fallback"
        with self.assertRaisesRegex(ValueError, "fallback"):
            validate(c)


@unittest.skipUnless(DRIVER.exists(), "build merge_census for shipped-code checks")
class Native(unittest.TestCase):
    def call(self, data, mode="default_ndjson", extra=(), p=1):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "src.ndjson"
            path.write_text(data)
            return census(["infer", "v", mode, *extra], path, p=p)

    def test_replay(self):
        expected = example()
        actual = self.call(example_data())
        actual["driver"] = expected["driver"]
        self.assertEqual(actual, expected)

    def test_hash_and_tasks_across_threads(self):
        first = self.call(example_data())
        for p in [2, 4]:
            c = self.call(example_data(), p=p)
            self.assertEqual(c["merge"]["row_tasks"], 4 * p)
            for key in (
                "accumulator",
                "schema_hash",
                "growth",
                "admitted",
                "parallel",
                "property_groups",
            ):
                self.assertEqual(c[key], first[key])

    def test_forced(self):
        data = "".join(json.dumps({f"k{i}": "s"}) + "\n" for i in range(104))
        c = self.call(data, mode="labels_forced")
        self.assertEqual(list(map(len, c["force_groups"])), [100, 4])
        self.assertEqual(c["merge"]["force_tasks"], 104)
        self.assertEqual(c["admitted"], 1)
        c["force_groups"][0].pop()
        with self.assertRaises(ValueError):
            validate(c)

    def test_no_merge_and_missing_merge(self):
        c = self.call(example_data(), extra=("sequential",))
        self.assertEqual(c["route"], "sequential")
        self.assertEqual(sum(c["merge"].values()), 0)
        # Arrays without wrap_root hit the fallback, not a verified zero.
        with self.assertRaisesRegex(ValueError, "fallback"):
            self.call("[1,2]\n" * 32)


if __name__ == "__main__":
    unittest.main()
