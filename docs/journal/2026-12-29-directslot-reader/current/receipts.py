"""Audit saved contract logs without compiling or loading the Python extension."""
from pathlib import Path
import re
import tarfile

HERE = Path(__file__).resolve().parent / "contracts"


def check(path):
    arm = path.name.split(".")[0]
    root = "contracts-" + arm
    rust = ["default", "replay", "extra"]
    python = [f"python-{p}-{s}" for p in (0, 1) for s in (0, 1)]
    expect = {stage + ".log" for stage in [*rust, "extension", "loaded", *python]}
    logs = {}
    with tarfile.open(path, mode="r:xz") as archive:
        for member in archive:
            assert member.isfile()
            expect.remove(member.name)
            logs[Path(member.name).stem] = archive.extractfile(member).read().decode()
    assert not expect
    result = []
    for stage in [*rust, "extension"]:
        log = logs[stage]
        assert "Compiling genson-core " in log and root + "/src/genson-core)" in log
        assert "Finished " in log and "error:" not in log
        if stage == "extension":
            assert "Compiling polars-genson-py " in log and root + "/src/polars-genson-py)" in log
            continue
        outcomes = re.findall(r"test result: ok\. (\d+) passed; 0 failed; (\d+) ignored;", log)
        assert outcomes and len(outcomes) == log.count("test result:")
        if stage == "replay":
            assert outcomes == [("6", "0")]
            for name in ("parity_pr336_style_fuzz_2000_cases", "parity_randomized_fuzz_600_corpora",
                         "parity_all_live_lean_layer2_vectors"):
                assert f"test {name} ... ok" in log
        if stage == "extra":
            for name in ("wide_keys_change_type_and_order", "malformed_value_after_repeated_keys_refuses_the_block"):
                assert name + " ... ok" in log
        passed = sum(int(r[0]) for r in outcomes)
        ignored = sum(int(r[1]) for r in outcomes)
        assert passed >= {"default": 99, "extra": 99, "replay": 6}[stage]
        result.append(f"{root} {stage} {passed} passed {ignored} ignored")
    digest, loaded = logs["loaded"].strip().split(maxsplit=1)
    assert re.fullmatch("[0-9a-f]{64}", digest)
    assert loaded.endswith(root + "/src/polars-genson-py/python/polars_genson/_polars_genson.abi3.so")
    result.append(f"{root} extension {digest}")
    for stage in python:
        end = logs[stage].splitlines()[-1]
        assert end.startswith("722 passed, 3 skipped, 2 xfailed in ")
        result.append(f"{root} {stage} {end}")
    assert result == (HERE / (arm + ".txt")).read_text().splitlines()
    return digest


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    seen = set()
    for path in sorted(HERE.glob("*.tar.xz")):
        digest = check(path)
        assert digest not in seen
        seen.add(digest)
        print(path.name, "nine logs agree with the receipt", digest)
    assert seen
