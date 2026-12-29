"""Project a barrier-separated sequence of Rayon indexed parallel iterators.

No durations from the projected call. The stage provides a 1T service budget
*inside tasks*, ordered weights and independent stretch, plus primitive prices.
Costs outside these forks and pool installation belong to the caller.
"""

import heapq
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
        return 0.0, 0, 0.0
    own = [deque() for _ in range(p)]
    own[0].append((0, n, p))
    free = [(t, i) for i, t in enumerate(starts)]
    heapq.heapify(free)
    active = set()
    loads = [0.0] * p
    end = 0.0
    count = 0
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
        end = max(t, end)
        heapq.heappush(free, (t, worker))
    if count != n:
        raise ValueError("incomplete fork simulation")
    return end, len(active), max(loads)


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


def fork(groups, task_ns, p, prices, stretch=1.0):
    """Return fork time in ns including coordination and incomplete overlap.

    [] is structural zero, [[]] a real dispatch of zero items. A missing
    group list or all-zero demand weights for positive service are errors.
    idle_ns is worker capacity, not a component to add to wall time.
    """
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
    slots = 0
    for group in groups:
        weights = [factor * w for w in group]
        starts, gap, tail = _primitive(len(group), p, prices)
        duration, active, peak = _simulate(weights, p, starts, gap)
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
    }
