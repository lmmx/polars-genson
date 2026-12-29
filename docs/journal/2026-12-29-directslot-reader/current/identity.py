"""Verify the current arms against the exact parent and the measured reader sources."""
import hashlib
import subprocess

BASE = "b07d875aee9b0842447b80aa8f43aae10f0b5da8"
PARENT = "43610e9329c902dcc310bcc578c5e960a3cf8623"
HOLD = "28400ee2314474b82be7bc607ce72c06212f94ac"
ARMS = [
    ("f82d65e053e94ffee76d51880a5404d132c8f967", HOLD),
    ("0ddd1893008047847045bb1e7e5a2a2a6eeff24d", "73c8f0f063fa00882f21f0a3101da4d608ceef17"),
    ("26cdb83ca93ef64324902fafbf6265d8c1119546", "93fd6b14cf0c461c84c611a853f5fd87986015fe"),
]
SCHEMA = "genson-core/src/schema.rs"
SUMMARY = "genson-core/src/genson_rs/summary.rs"
TAPE = "genson-core/src/tape.rs"
TESTS = "genson-core/src/tests/in_place.rs"


def git(*args):
    return subprocess.check_output(["git", *args])


def source(rev, path):
    return git("show", rev + ":" + path)


def check():
    # Compute the only permissible edit to the updated parent schema from
    # the old single-worker drop diff, independently of patch line offsets.
    before = b"        rayon::spawn(move || drop(summary));\n"
    old = source(PARENT, SCHEMA)
    old_held = source(HOLD, SCHEMA)
    left, right = old.split(before)
    assert old_held.startswith(left) and old_held.endswith(right)
    replacement = old_held[len(left):-len(right)]
    base = source(BASE, SCHEMA)
    assert base.count(before) == 1
    expected = base.replace(before, replacement)
    print("current", "first series", "core tree", "core diff SHA-256", sep="\t")
    for candidate, previous in ARMS:
        git("merge-base", "--is-ancestor", BASE, candidate)
        files = set(git("diff", "--name-only", BASE, candidate).decode().splitlines())
        assert files == {SCHEMA, SUMMARY, TESTS} | ({TAPE} if previous != HOLD else set())
        assert source(candidate, SCHEMA) == expected
        for path in (SUMMARY, TAPE, TESTS):
            assert source(candidate, path) == source(previous, path)
        patch = git("diff", "--binary", "--full-index", BASE, candidate, "--", "genson-core")
        tree = git("rev-parse", candidate + ":genson-core").decode().strip()
        print(candidate, previous, tree, hashlib.sha256(patch).hexdigest(), sep="\t")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    check()
