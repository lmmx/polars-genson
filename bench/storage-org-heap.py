"""How the giant mixed-union workload's 4T peak live heap is distributed, per organisation.

The packet samples each heap cell once. At 4T this cell's peak depends on which giant rows are
decoded at the same moment, so one sample can land well below or above the usual value. This
repeats it, in rotated order, for I9-RUN-REGISTRATION.md. It gates nothing.

  python3 bench/storage-org-heap.py BENCH_ALLOC OUT.json [SAMPLES] [CPUS]
"""

import json
import statistics
import subprocess
import sys

WORKLOAD = "p2_ho_giant_mixed_union_16"
ORGS = ["org0a", "org0b", "org3"]


def main():
    bench, out = sys.argv[1:3]
    n = int(sys.argv[3]) if len(sys.argv) > 3 else 60
    pin = ["taskset", "-c", sys.argv[4]] if len(sys.argv) > 4 and sys.argv[4] else []
    peaks = {o: [] for o in ORGS}
    hashes = set()
    for i in range(n):
        for org in ORGS[i % 3 :] + ORGS[: i % 3]:
            cmd = [bench, "--mode", "alloc", "--workload", WORKLOAD, "--org", org, "--threads", "4"]
            r = subprocess.run(pin + cmd, capture_output=True, text=True, check=True)
            row = json.loads(r.stdout.strip().splitlines()[-1])
            peaks[org].append(row["peak_live_bytes"])
            hashes.add(row["hash"])
    if len(hashes) != 1:
        sys.exit(f"HASH MISMATCH in the heap samples: {sorted(hashes)}")
    med = {o: statistics.median(peaks[o]) for o in ORGS}
    ratios = {f"org3_vs_{o}": round(med["org3"] / med[o], 4) for o in ORGS[:2]}
    with open(out, "w") as f:
        json.dump({"workload": WORKLOAD, "threads": 4, "samples": peaks, "median_ratio": ratios}, f)
    for o in ORGS:
        s = sorted(peaks[o])
        print(f"{o}: min {s[0] / 1e6:.2f}  median {med[o] / 1e6:.2f}  max {s[-1] / 1e6:.2f} MB (n={n})")
    print(f"median ratios: {ratios}")


if __name__ == "__main__":
    main()
