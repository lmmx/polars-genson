"""Audit raw contract logs and the copied Python module in an existing scratch tree."""
from hashlib import file_digest
from pathlib import Path
import re
import sys


def results(folder, label):
    path = folder / (label + ".log")
    return path.read_text(errors="strict")


def run(root):
    total = 0
    for stage in ("default", "replay", "extra", "extension"):
        log = results(root, stage)
        assert "Compiling genson-core " in log and f"({root}/src/genson-core)" in log
        assert "Finished " in log and "error:" not in log
        if stage == "extension":
            assert "Compiling polars-genson-py " in log and f"({root}/src/polars-genson-py)" in log
            continue
        assert "test result: FAILED" not in log
        passes = re.findall(r"test result: ok\. (\d+) passed; 0 failed; (\d+) ignored;", log)
        assert passes and len(passes) == log.count("test result:")
        if stage == "replay":
            assert passes == [("6", "0")]
            assert "parity_pr336_style_fuzz_2000_cases ... ok" in log
            assert "parity_randomized_fuzz_600_corpora ... ok" in log
        if stage == "extra":
            assert "wide_keys_change_type_and_order ... ok" in log
            assert "malformed_value_after_repeated_keys_refuses_the_block ... ok" in log
        n, ignored = map(sum, zip(*[(int(n), int(k)) for n, k in passes]))
        print(root.name, stage, n, "passed", ignored, "ignored")
        total += n
    assert total > 0
    signature, module = results(root, "loaded").strip().split(maxsplit=1)
    assert Path(module).resolve().parent == root / "src/polars-genson-py/python/polars_genson"
    with open(module, "rb") as f:
        assert file_digest(f, "sha256").hexdigest() == signature
    print(root.name, "extension", signature)
    for place in (0, 1):
        for stream in (0, 1):
            label = f"python-{place}-{stream}"
            summary = results(root, label).splitlines()[-1]
            assert re.match(r"^722 passed, 3 skipped, 2 xfailed in ", summary), summary
            print(root.name, label, summary)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    for folder in sys.argv[1:]:
        run(Path(folder).resolve())
