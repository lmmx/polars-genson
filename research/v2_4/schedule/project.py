"""Project a barrier-separated sequence of Rayon indexed parallel iterators.

No durations from the projected call. The stage provides a 1T service budget
*inside tasks*, ordered weights and independent stretch, plus primitive prices.
Costs outside these forks and pool installation belong to the caller.
"""

import heapq
import itertools
import math
from collections import deque


def _ns(value, label):
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise TypeError(f"invalid {label}")
    if not math.isfinite(value) or value < 0:
        raise ValueError(f"invalid {label}")
    return value


def _simulate(weights, p, starts, gap):
    """Depth-first binary split and FIFO steals, in input order.

    Rayon 1.11 plumbing::Splitter starts with P splits, halves on each local
    recursion and renews a stolen split. Workers own deques of right children.
    Ties pick the largest available subtree, then the lowest worker number.
    No oracle for which task will take longest. Group tail charged separately.
    """
    n = len(weights)
    if not n:
        return 0.0, 0, 0.0, 0
    own = [deque() for _ in range(p)]
    own[0].append((0, n, p))
    free = [(t, i) for i, t in enumerate(starts)]
    heapq.heapify(free)
    active = set()
    loads = [0.0] * p
    end = 0.0
    count = remote = 0
    while free:
        t, worker = heapq.heappop(free)
        if own[worker]:
            a, b, budget = own[worker].pop()
            stolen = False
        else:
            victim = max(
                range(p), key=lambda i: own[i][0][1] - own[i][0][0] if own[i] else 0
            )
            if not own[victim]:
                continue
            a, b, budget = own[victim].popleft()
            stolen = True
        while b - a > 1 and (budget or stolen):
            budget = p if stolen else budget // 2
            stolen = False
            mid = (a + b) // 2
            own[worker].append((mid, b, budget))
            b = mid
        # Consecutive items in a non-stealable leaf execute on the same worker.
        demand = sum(weights[a:b])
        loads[worker] += demand
        t += demand + (b - a - int(worker not in active)) * gap
        active.add(worker)
        count += b - a
        if worker:
            remote += b - a
        end = max(t, end)
        heapq.heappush(free, (t, worker))
    if count != n:
        raise ValueError("incomplete fork simulation")
    return end, len(active), max(loads), remote


def _primitive(n, p, prices):
    # Closest measured fork size, saturating at the largest probe. Never
    # infer the serial fraction from how many workers happened to run a sample.
    table = prices["fork"][str(p)]
    key = min(map(int, table), key=lambda k: (abs(n - k), k))
    rate = table[str(key)]
    starts = [_ns(x, "arrival") for x in rate["arrivals_ns"]]
    if len(starts) != min(key, p) or sorted(starts) != starts:
        raise ValueError("bad arrival inventory")
    if n and not starts:
        raise ValueError("missing occupied fork probe")
    # For the supported P = 1,2,4, all n < P are measured directly.
    if min(p, n) != len(starts):
        raise ValueError("incorrect launch width")
    return starts, _ns(rate["gap_ns"], "task gap"), _ns(rate["tail_ns"], "tail")


def _bracket(points, value):
    """Positive linear interpolation, clipping to the observed domain."""
    for lo, hi in itertools.pairwise(points):
        if value < hi:
            fraction = max(0.0, (value - lo) / (hi - lo))
            return [(lo, 1 - fraction), (hi, fraction)]
    return [(points[-1], 1.0)]


def _mix(weights):
    """Blend flat and staggered work by the relative coefficient of variation."""
    n = len(weights)
    mean = sum(weights) / n
    if n == 1 or not mean:
        return [(0, 1.0)]
    heavy_fraction = math.ceil(n / 4) / n
    # Synthetic weights 5 and 1, one heavy task per four.
    ref = (
        4 * math.sqrt(heavy_fraction * (1 - heavy_fraction)) / (1 + 4 * heavy_fraction)
    )
    cv = math.sqrt(sum((w / mean - 1) ** 2 for w in weights) / n)
    staggered = min(cv / ref, 1.0)
    moment = sum(w * (n - 1 - 2 * i) for i, w in enumerate(weights))
    return [(0, 1 - staggered), (1 if moment >= 0 else 2, staggered)]


def _rates(weights, p, prices, pause):
    n = len(weights)
    if not n or prices["version"] == "2.4.0-schedule":
        return _primitive(n, p, prices)
    activation = prices["activation"]
    mean = sum(weights) / n
    starts = [0.0] * min(n, p)
    tail = gap = 0.0
    shapes = _mix(weights)
    # Every count below the largest P is measured directly. Larger counts
    # retain P launch slots independent of the worker ranks seen on one run.
    for count, fn in _bracket(activation["counts"], n):
        for body, fb in _bracket(activation["means"], mean):
            for orient, fo in shapes:
                for gap_ns, fg in _bracket([0, 64_000], pause):
                    f = fn * fb * fo * fg
                    if not f:
                        continue
                    key = f"{count}-{body}-{orient if body else 0}-{gap_ns}"
                    arr, g, t = activation["table"][str(p)][key]
                    if len(arr) != len(starts) or sorted(arr) != arr:
                        raise ValueError("missing worker arrivals")
                    for i, a in enumerate(arr):
                        starts[i] += f * _ns(a, "worker arrival")
                    gap += f * _ns(g, "gap")
                    tail += f * _ns(t, "tail")
    return starts, gap, tail


def fork(groups, task_ns, p, prices, stretch=1.0, *, ordered_ns=0, prior_ns=64_000):
    """Return fork time in ns including coordination and incomplete overlap.

    [] is structural zero, [[]] a real dispatch of zero items. A missing
    group list or all-zero demand weights for positive service are errors.
    idle_ns is lost worker capacity. prior_ns is the initial opportunity
    for worker parking (default, the idle control). ordered_ns is elapsed
    outside the forks, spread equally over groups for readiness only.
    Neither interval is charged as wall time here.
    """
    if prices.get("version") not in ("2.4.0-schedule", "2.4.1-schedule"):
        raise ValueError("unknown scheduling prices")
    if type(p) is not int or p not in (1, 2, 4):
        raise ValueError("unsupported pool")
    if not isinstance(groups, (tuple, list)) or any(
        not isinstance(g, (tuple, list)) for g in groups
    ):
        raise ValueError("missing fork inventory")
    if not _ns(stretch, "stretch"):
        raise ValueError("zero stretch")
    service = _ns(task_ns, "task service") * stretch
    total = math.fsum(_ns(w, "task weight") for group in groups for w in group)
    if service and not total:
        raise ValueError("positive demand without task weights")
    factor = service / total if total else 0.0
    ns = critical = lower = 0.0
    slots = remote = 0
    pause = _ns(prior_ns, "preceding interval")
    serial = _ns(ordered_ns, "serial service") / max(1, len(groups))
    for group in groups:
        weights = [factor * w for w in group]
        starts, gap, tail = _rates(weights, p, prices, pause)
        duration, active, peak, other_items = _simulate(weights, p, starts, gap)
        remote += other_items
        # Idle opportunity before the next fork, excluding the charged body.
        # Empty or singleton forks do not reactivate idle workers.
        if active < 2:
            pause += duration + tail + serial
        else:
            pause = serial + tail + max(0, peak - sum(weights) / p)
        bound = max(sum(weights) / p, max(weights, default=0.0))
        if duration + 1e-6 < bound:
            raise ValueError("capacity violation")
        ns += duration + tail
        critical += peak
        lower += bound
        slots += active
    return {
        "ns": ns,
        "task_ns": critical,
        "overhead_ns": ns - critical,
        "service_ns": service,
        "ideal_ns": service / p,
        "lower_ns": lower,
        "idle_ns": max(0.0, ns * p - service),
        "groups": len(groups),
        "tasks": sum(map(len, groups)),
        "worker_groups": slots,
        "off_worker_items": remote,
    }


def remote_drop(duplicates, topology_result, p, prices):
    """Extra ns after local retirement of duplicate forced-map builders.

    The private identities of discarded items are unknown. Use their
    expected number under the projected item ownership proportions.
    """
    n = topology_result["tasks"]
    remote = topology_result["off_worker_items"]
    if not all(type(k) is int for k in (duplicates, n, remote, p)) or not (
        0 <= duplicates <= n and 0 <= remote <= n and p in (1, 2, 4)
    ):
        raise ValueError("bad duplicate inventory")
    price = _ns(prices["remote_drop_ns"][str(p)], "remote drop price")
    return price * duplicates * remote / n if n else 0.0
