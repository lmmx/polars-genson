"""Look for the four absent inputs in compressed Git history. Never extract files."""
from pathlib import Path
import gzip
import io
import lzma
import re
import subprocess
import tarfile

NAMES = [b"adv_"+word for word in (
    b"shuffled_key_order", b"unique_keys_per_row", b"dup_null_num", b"late_drift")]
SIZES = range(4_363_120, 4_383_121)
EXT = re.compile(r"\.(?:zip|tar|zstd?|tgz|lz4|[glx]z|bz2|7z|br|zlib)$", re.I)


def git(*args):
    return subprocess.check_output(["git", *args])


def inspect(sha, path):
    data = git("cat-file", "blob", sha)
    count, total, hits = 0, 0, []
    if path.endswith((".tar.gz", ".tar.xz", ".tgz")):
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:*") as archive:
            for entry in archive:
                if not entry.isfile():
                    continue
                count += 1
                total += entry.size
                if entry.size in SIZES or any(n in entry.name.encode() for n in NAMES):
                    hits.append(entry.name)
    else:
        if path.endswith(".gz"):
            contents = gzip.decompress(data)
        elif path.endswith(".xz"):
            contents = lzma.decompress(data)
        else:
            raise ValueError(f"inspect separately: {path}")
        count, total = 1, len(contents)
        if total in SIZES or any(n in contents for n in NAMES):
            hits.append(path)
    print(sha, path, len(data), count, total, ",".join(hits) or "-", sep="\t")


if __name__ == "__main__":
    names = git("rev-list", "--objects", "--all").decode().splitlines()
    print("git_blob", "path", "compressed", "files", "uncompressed", "matches", sep="\t")
    for line in sorted(names):
        sha, _, path = line.partition(" ")
        if EXT.search(path) and not path.startswith("docs/journal/2026-12-29-directslot-"):
            inspect(sha, path)
    releases = Path(__file__).with_name("release-assets.tsv").read_bytes().lower()
    assert not any(n in releases for n in NAMES)
