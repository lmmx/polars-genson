//! Calibrations from the i9 run (claim `model-calibration`, research/explorations/model-calibration).
//! Each is behind an option; without it every projector behaves as before.
//!
//! - **Closed-queue L3** (`--l3-queue L0:S`): the last level's latency as a function of the
//!   load-to-use requests outstanding at it, from every core, by exact mean-value analysis of a
//!   closed network with one delay (`L0` ns, the unloaded path) and one queueing server (`S` ns a
//!   request, the shared ring and slices' service time). The probe's curve measured latency
//!   against busy cores, each loader keeping eight chases in flight; read as a function of the
//!   requests in flight, the same curve applies to code whose demand differs from the probe's.
//!   Each core's requests in flight are found by Little's law from its own replay, iterated to a
//!   fixed point: `q = K * n3 * L / T`, `n3` its records served by L3 or DRAM, `T` its time, and
//!   `K` (`--queue-scale`) the hardware's L3 references per such record, from perf's `llc_ref`.
//! - **Exposed share of a spilled line** (`--dram-exposed F`): a load or store the cache model
//!   serves from DRAM costs `L3 + F * (DRAM - L3)` cycles; `F = 1` is the old price.
//! - **Computed stage** (`--computed STAGE=IPB:IPC`): the stage leaves the memory replay and is
//!   priced from its instructions and bytes, `bytes * IPB / IPC` cycles, in sequence with the rest;
//!   its bytes are the distinct 64-byte lines it touches, so a pass that rereads or expands in place
//!   is priced once a byte.

/// Exact MVA latency (ns) with `n` customers, linear between integer populations.
pub fn mva(n: f64, l0: f64, s: f64) -> f64 {
    let n = n.max(1.0);
    let lo = n.floor() as usize;
    let mut q = 0.0;
    let mut r = s;
    let mut at_lo = l0 + s;
    for k in 1..=lo + 1 {
        r = s * (1.0 + q);
        let x = k as f64 / (l0 + r);
        q = x * r;
        if k == lo {
            at_lo = l0 + r;
        }
    }
    let at_hi = l0 + r;
    at_lo + (at_hi - at_lo) * (n - lo as f64)
}

#[derive(Clone, Copy, Debug)]
pub struct Queue {
    pub l0_ns: f64,
    pub s_ns: f64,
}

impl Queue {
    /// the ratio applied to the machine's own L3 latency: MVA at `n` over MVA alone (one chain)
    pub fn ratio(&self, n: f64) -> f64 {
        mva(n, self.l0_ns, self.s_ns) / mva(1.0, self.l0_ns, self.s_ns)
    }
}

/// one core's share of the fixed point: records served at L3 or beyond, and its time in cycles
/// as a function of the L3 latency (cycles)
pub struct Core {
    pub n3: u64,
    pub insn_cycles: f64,
}

/// Iterate the L3 latency (cycles) to the fixed point of `ratio(sum of q)`, where each core's `q`
/// is `n3 * L / max(t_mem(L), insn_cycles)`. `t_mem(core, L)` replays that core at latency `L`.
/// Returns the latency and the requests in flight.
pub fn fixed_point(q: &Queue, base: f64, cores: &[Core], mut t_mem: impl FnMut(usize, f64) -> f64) -> (f64, f64) {
    let mut l = base;
    let mut n = 1.0;
    for _ in 0..60 {
        n = 0.0;
        for (i, c) in cores.iter().enumerate() {
            let t = t_mem(i, l).max(c.insn_cycles);
            if t > 0.0 {
                n += c.n3 as f64 * l / t;
            }
        }
        let next = base * q.ratio(n);
        let damped = 0.5 * l + 0.5 * next;
        if (damped - l).abs() < 1e-4 * l {
            l = damped;
            break;
        }
        l = damped;
    }
    (l, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mva_limits() {
        // one customer sees the unloaded latency plus one service
        assert!((mva(1.0, 10.0, 0.3) - 10.3).abs() < 1e-9);
        // many customers: throughput approaches 1/S, so latency approaches N*S
        let l = mva(400.0, 10.0, 0.3);
        assert!((l - 400.0 * 0.3).abs() / l < 0.1, "{l}");
        // monotone, and linear between integer points
        assert!(mva(10.0, 10.0, 0.3) < mva(11.0, 10.0, 0.3));
        let mid = mva(10.5, 10.0, 0.3);
        assert!((mid - 0.5 * (mva(10.0, 10.0, 0.3) + mva(11.0, 10.0, 0.3))).abs() < 1e-9);
    }

    #[test]
    fn fixed_point_light_and_heavy() {
        let q = Queue { l0_ns: 10.9, s_ns: 0.299 };
        // a compute-bound core with few L3 requests barely moves the latency
        let light = [Core { n3: 1000, insn_cycles: 1e6 }];
        let (l, _) = fixed_point(&q, 65.0, &light, |_, _| 1e5);
        assert!((l / 65.0 - 1.0).abs() < 0.01);
        // ten latency-bound cores, twelve misses in flight each, are pushed up the curve
        let heavy: Vec<Core> = (0..10).map(|_| Core { n3: 120_000, insn_cycles: 0.0 }).collect();
        let (l, n) = fixed_point(&q, 65.0, &heavy, |_, l| 10_000.0 * l);
        assert!(n > 100.0 && l > 65.0 * 2.0, "{l} {n}");
    }
}
