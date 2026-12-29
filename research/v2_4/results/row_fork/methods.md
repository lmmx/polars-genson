# Charging one single-fork row stage

CFAR 2.7.0 starts with a [2.5.0 record](../transfer/methods.md).
The [2.6.0 trial](../key_service/REPORT.md) did not qualify the
replacement key price. Its timings motivate a [diagnostic](../noise/README.md)
only. All demand prices here are still 2.5.0. The only additional
prices come from the [independent scans](../dispersion/README.md).

## Distillation

Store the original record and a versioned row-fork inventory. When
the route uses the flat-path witness, record each block's first row,
row count and UTF-8 input bytes at each pool. Require contiguous
coverage under ceil(N/4P) and exact agreement with the stage
inventory, arenas and byte partitions. A route with no applicable
witness has an explicit null. Missing witnesses where required,
stale version, unsupported fields or an inconsistent partition fail
before projection. A visited stage with zero tasks is still present
in the primary trace. The trace contains no target clock or worker
placement. The projector accepts trusted instrumentation. It cannot
prove the authenticity of arbitrary user-supplied data.

## Eligibility and wall budget

Reconstruct the ordered 4T worker demand from the frozen 2.5.0
per-block charges, high anchor and population counts. Check the exact
weight fingerprint, work, task count, one group, zero serial and
remote costs and the work and longest-item bound. Require the
original flat interned row service to have qualified. Only a 16-task
4T fork with every nonfinal weight within 10% of their own mean can
use a new price. Other routes and ineligible cases retain their
previous times and bounds with a recorded reason. The calibration
table and the prior price identity are pinned.

On the independent numeric scans, divide total marked worker elapsed
time by four for ideal elapsed time. The difference between fork
wall and ideal time pays for all unused capacity, including launch,
nonuniform execution, work stealing and final return. It excludes
pool creation, caller installation and task work. Take the median
of the 12 observations at each calibration size. Use mean *task*
service as the horizontal axis, represented by the median over the
same 12 fork means. Interpolate linearly, independently for a full
and quarter-sized last task. Blend using the final task's predicted
weight divided by the nonfinal mean, clipped to [0.25, 1]. If an
axis with positive weight does not cover the forecast mean, fall
back to 2.5. Use the identical procedure on the elapsed-duration
table for the ablation. Do not specialize on the shorter controls
that regressed. No task weight or service is estimated from a
target timing.

If the fork qualifies, **replace** the original scheduler charge.
With total worker demand W and interpolated loss L, row wall is
max(W/4 + L, longest task). The new output labels task_ns as W/4.
The difference from wall is the complete overhead. Four times
overhead is lost worker capacity. This is already charged. The
simulated peak worker load and ownership no longer have an observed
counterpart. Worker-group count and off-worker count are null.
Store the previous loss separately for inspection. Every stage
outside rows, all Ir, every 1T and 2T time and all dispatch charges
remain fixed. The projector verifies both worker and call budgets.

## Uncertainty

The previous heuristic allowed half the coordination charge as a
log sensitivity, divided by total call time. Keep this floor on
the new loss and the original call noise. Interpolate 1.4826 times
the median absolute deviation of the observed losses at each
calibration point, take the larger of this dispersion and half the
new loss, then divide by forecast wall. Use one independent residual
per arm even for equal task shapes. Replace the original coordination
term once. Stretch on this fork uses ideal task time. All other
loadings and the propagation of common price errors are unchanged.
No distributional coverage guarantee or correction for different
process counts is assumed. Report empirical hits and widths.

## Disjointness, blinding and endpoints

Use the [D protocol](protocol.md). A public record is decoded with
the B type rules. Include the exact first object order on every
arm. All padding and key escapes occur inside the same ordered JSON
records. Public files are bound to Git tree and blob IDs and generated
records use independent seeds and field namespaces. Require each
variant to reconstruct every ordered logical object. Retain physical
and logical membership digests. Check raw and sorted-object hashes
against the earlier exclusion chain, all C records and all separate
parser controls. Repeated rows within a source are allowed. Earlier
opened validation sources can serve as fixtures only. The timed
test driver and semantic parity sweep are inherited verbatim from
C using the new roster and paths. Score each model on the same
measurements with the preserved A and B calculators. Results across
arms or thread counts sharing a source are dependent.
