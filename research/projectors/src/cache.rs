//! The cache projector: replays one or more logs through a model of a machine's data caches and
//! reports, per stage, where each access was served (L1, L2, L3 or DRAM), with DRAM traffic.
//!
//! The model: private L1d and L2 per core, a shared last-level cache, 64-byte lines, true LRU in
//! every set, write-back and write-allocate, and an optionally inclusive L3 (an L3 eviction
//! removes the line from every core's L1 and L2). Several logs run on several cores at once,
//! one record each in turn, sharing the L3. A core given more logs than one runs them one after
//! another in the same address space (a worker reusing its buffers block after block).
//!
//! Physical addresses: a log's addresses are virtual. L1 is indexed by bits a page offset holds,
//! so it sees them as they are; L2 and L3 index physical bits above the page offset, which a
//! 4 KiB page maps to an arbitrary frame. Each virtual page is given a pseudo-random frame
//! (a fixed hash, seedable), and each core's address space is kept apart.
//!
//! Optional stream prefetcher (`Prefetch::Stream`): per core, when a demand access misses L2 on
//! line `x` and line `x - 1` of the same 4 KiB page was accessed among the core's last few L2
//! accesses, lines `x + 1 ..= x + DEGREE` of that page are fetched into L2 (and the L3). It is
//! a simplification of the L2 streamer, stated so its effect can be switched off.
use crate::log::Log;

#[derive(Clone, Copy, Debug)]
pub struct Level {
    pub bytes: u64,
    pub ways: usize,
    /// load-to-use latency in core cycles, unloaded
    pub latency: f64,
}

#[derive(Clone, Debug)]
pub struct Machine {
    pub name: &'static str,
    pub l1: Level,
    pub l2: Level,
    pub l3: Level,
    pub inclusive_l3: bool,
    /// a dirty line evicted from L1 (L2) is written into L2 (L3), allocating it if absent;
    /// false: write-backs are not simulated (Cachegrind's simulator)
    pub writeback_alloc: bool,
    /// DRAM load-to-use latency, cycles
    pub dram_latency: f64,
    /// core clock, GHz
    pub ghz: f64,
    /// L1d misses that can be outstanding at once (line fill buffers)
    pub fill_buffers: usize,
    /// loads and stores that can be in flight in the core's window
    pub load_buffer: usize,
    pub store_buffer: usize,
    /// the share of a DRAM-served access's extra latency over L3 that waits (`--dram-exposed`);
    /// 1 prices a spilled line as a demand load that waits in full
    pub dram_exposed: f64,
}

impl Machine {
    /// Intel Core i9-10900K (Comet Lake-S, 10 cores): 32 KiB 8-way L1d and 256 KiB 4-way L2 per
    /// core, a 20 MiB 16-way shared inclusive L3 (Intel's specifications). Latencies: L1 5 and
    /// L2 14 cycles (Skylake-family figures); L3 65 cycles under load (measured on the i9,
    /// research/performance-model/README.md); DRAM 80 ns (assumed, DDR4). 12 fill buffers,
    /// 72-entry load and 56-entry store buffers (Skylake-family). 4.9 GHz, the clock the
    /// measured 65 cycles = 13.3 ns implies.
    pub fn i9_10900k() -> Machine {
        Machine {
            name: "i9-10900K",
            l1: Level { bytes: 32 << 10, ways: 8, latency: 5.0 },
            l2: Level { bytes: 256 << 10, ways: 4, latency: 14.0 },
            l3: Level { bytes: 20 << 20, ways: 16, latency: 65.0 },
            inclusive_l3: true,
            writeback_alloc: true,
            dram_latency: 80.0 * 4.9,
            ghz: 4.9,
            fill_buffers: 12,
            load_buffer: 72,
            store_buffer: 56,
            dram_exposed: 1.0,
        }
    }
    /// The research VM's core: a Golden Cove-class Xeon guest with 48 KiB 12-way L1d and 2 MiB
    /// 16-way L2 per core and 260 MiB of shared 20-way L3, as its kernel reports them,
    /// non-inclusive. Latencies measured on the VM by `distillate probe` (random pointer chase,
    /// 4 KiB pages; research/distillate/results/probe-vm.tsv): L1 1.55 ns, L2 5.0 ns (its flat
    /// part, 64 KiB to 384 KiB; past 1 MiB the TLB adds up to 5 ns, which this model leaves
    /// out), L3 50 ns, DRAM 170 ns; clock 3.5 GHz (dependent adds measured 3.4 to 3.7). 16 fill
    /// buffers, 192-entry load and 114-entry store buffers (Golden Cove).
    pub fn xeon_vm() -> Machine {
        let ghz = 3.5;
        Machine {
            name: "research VM (Xeon)",
            l1: Level { bytes: 48 << 10, ways: 12, latency: 1.55 * ghz },
            l2: Level { bytes: 2 << 20, ways: 16, latency: 5.0 * ghz },
            l3: Level { bytes: 260 << 20, ways: 20, latency: 50.0 * ghz },
            inclusive_l3: false,
            writeback_alloc: true,
            dram_latency: 170.0 * ghz,
            ghz,
            fill_buffers: 16,
            load_buffer: 192,
            store_buffer: 114,
            dram_exposed: 1.0,
        }
    }
    /// The polars-genson research VM: Intel Xeon @ 2.30 GHz nominal (Haswell KVM guest, 4 logical
    /// vCPU, AVX2). `lscpu -e` reports shared private-cache pairs (CPUs 0+1 share L1d/L1i/L2
    /// instance 0; CPUs 2+3 share instance 1; all 4 share L3 instance 0), while `distillate
    /// smt-alloc-probe` shows pure ALU compute scales 3.91x at 4T (`smt_eff_4t = 0.9781`, so
    /// contention is in the cache/memory hierarchy). Sizes/associativity from sysfs: 32 KiB 8-way
    /// L1d, 256 KiB 8-way L2, 45 MiB 20-way shared inclusive L3 (64B lines). Quiet-CPU latencies
    /// from `distillate probe` (`research/distillate/results/probe-vm.tsv`): clock 2.459 GHz
    /// (serial add chain); L1d 1.95 ns (4.8 cyc, 4–32 KiB), L2 5.60 ns (13.8 cyc, 64–256 KiB),
    /// L3 7.60 ns (18.7 cyc, 512 KiB), 64 MiB random chase 116.6 ns (286.6 cyc).
    pub fn genson_vm() -> Machine {
        let ghz = 2.4587;
        Machine {
            name: "genson-vm (Haswell Xeon)",
            l1: Level { bytes: 32 << 10, ways: 8, latency: 4.8 },
            l2: Level { bytes: 256 << 10, ways: 8, latency: 13.8 },
            l3: Level { bytes: 45 << 20, ways: 20, latency: 18.7 },
            inclusive_l3: true,
            writeback_alloc: true,
            dram_latency: 116.6 * ghz,
            ghz,
            fill_buffers: 10,
            load_buffer: 72,
            store_buffer: 42,
            dram_exposed: 1.0,
        }
    }
    /// v2.2 physically isolated Haswell KVM VM model (`research/v2_2/probes/mem_alloc_probe.json`):
    /// 2 MiB THP pointer chase separates true L1/L2/L3/DRAM from 4 KiB STLB/EPT walks and exposes
    /// the VM's effective L3 capacity cliff (~10 MiB vs host socket's 45 MiB reported by sysfs).
    pub fn genson_vm_v2_2() -> Machine {
        let ghz = 2.505;
        Machine {
            name: "genson-vm-v2.2 (Haswell Xeon, THP-isolated)",
            l1: Level { bytes: 32 << 10, ways: 8, latency: 4.85 },
            l2: Level { bytes: 256 << 10, ways: 8, latency: 13.65 },
            l3: Level { bytes: 10 << 20, ways: 20, latency: 67.8 },
            inclusive_l3: true,
            writeback_alloc: true,
            dram_latency: 315.0,
            ghz,
            fill_buffers: 10,
            load_buffer: 72,
            store_buffer: 42,
            dram_exposed: 1.0,
        }
    }
    /// The same caches as Valgrind's Cachegrind configured `--D1=32768,8,64 --LL=262144,4,64`
    /// (two levels, no L3): a check of this simulator against Cachegrind's on the same trace
    pub fn cachegrind_like(d1: Level, ll: Level) -> Machine {
        Machine {
            name: "cachegrind-like",
            l1: d1,
            l2: ll,
            l3: Level { bytes: 0, ways: 1, latency: 0.0 },
            inclusive_l3: false,
            writeback_alloc: false,
            dram_latency: 0.0,
            ghz: 1.0,
            fill_buffers: 12,
            load_buffer: 72,
            store_buffer: 56,
            dram_exposed: 1.0,
        }
    }
    pub fn latency(&self, level: u8) -> f64 {
        match level {
            1 => self.l1.latency,
            2 => self.l2.latency,
            3 => self.l3.latency,
            _ if self.dram_exposed == 1.0 => self.dram_latency,
            _ => self.l3.latency + self.dram_exposed * (self.dram_latency - self.l3.latency),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Prefetch {
    None,
    Stream,
}
const DEGREE: u64 = 4;
const HISTORY: usize = 16;

#[derive(Clone, Copy, PartialEq)]
pub enum Index {
    /// set = line mod sets (L1, and Cachegrind's simulator)
    Modulo,
    /// set = a hash of the line (Intel's L3 slice and set hash is not public)
    Hash,
}

/// Replacement on insertion. `Lru`: a new line enters at the most recently used position.
/// `Dip`: dynamic insertion (Qureshi et al., ISCA 2007): 32 leader sets insert by LRU, 32 by
/// bimodal insertion (at the least recently used position, but at the most recently used one
/// time in 32), and the others follow whichever leaders miss less, so a working set larger
/// than the cache keeps part of itself instead of thrashing. Intel has used adaptive insertion
/// of this kind in its L3 since Ivy Bridge; the exact policy is not public.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Policy {
    Lru,
    Dip,
}

struct Cache {
    policy: Policy,
    psel: i32,
    bip: u64,
    sets: usize,
    ways: usize,
    index: Index,
    tags: Vec<u64>,
    stamp: Vec<u64>,
    dirty: Vec<bool>,
    clock: u64,
}

const EMPTY: u64 = u64::MAX;

fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

impl Cache {
    fn new(l: Level, index: Index, policy: Policy) -> Cache {
        let lines = (l.bytes / 64) as usize;
        let sets = (lines / l.ways).max(1);
        Cache { policy, psel: 512, bip: 0, sets, ways: l.ways, index, tags: vec![EMPTY; sets * l.ways], stamp: vec![0; sets * l.ways], dirty: vec![false; sets * l.ways], clock: 0 }
    }
    fn set_in(&self, line: u64, slice: Option<(usize, usize)>) -> usize {
        let h = match self.index {
            Index::Modulo => line,
            Index::Hash => mix(line),
        };
        let s = match slice {
            Some((part, parts)) if parts > 1 && self.sets >= parts => {
                let per = self.sets / parts;
                part * per + (h % per as u64) as usize
            }
            _ => (h % self.sets as u64) as usize,
        };
        s * self.ways
    }
    fn find(&self, line: u64) -> Option<usize> {
        self.find_in(line, None)
    }
    fn find_in(&self, line: u64, slice: Option<(usize, usize)>) -> Option<usize> {
        let s = self.set_in(line, slice);
        (s..s + self.ways).find(|&i| self.tags[i] == line)
    }
    /// a hit refreshes the line (and dirties it on a store)
    fn hit(&mut self, line: u64, store: bool) -> bool {
        self.hit_in(line, store, None)
    }
    fn hit_in(&mut self, line: u64, store: bool, slice: Option<(usize, usize)>) -> bool {
        if let Some(i) = self.find_in(line, slice) {
            self.clock += 1;
            self.stamp[i] = self.clock;
            self.dirty[i] |= store;
            true
        } else {
            false
        }
    }
    /// insert a line not present; the victim, if one was evicted, with its dirty bit
    fn insert(&mut self, line: u64, dirty: bool) -> Option<(u64, bool)> {
        self.insert_in(line, dirty, None)
    }
    fn insert_in(&mut self, line: u64, dirty: bool, slice: Option<(usize, usize)>) -> Option<(u64, bool)> {
        let s = self.set_in(line, slice);
        let i = (s..s + self.ways).min_by_key(|&i| if self.tags[i] == EMPTY { 0 } else { self.stamp[i] }).unwrap();
        let victim = (self.tags[i] != EMPTY).then_some((self.tags[i], self.dirty[i]));
        self.clock += 1;
        self.tags[i] = line;
        self.stamp[i] = self.clock;
        if self.policy == Policy::Dip {
            // this insertion is a miss in set s / ways
            let leader = (s / self.ways) % 64;
            match leader {
                0 => self.psel = (self.psel + 1).min(1023),
                1 => self.psel = (self.psel - 1).max(0),
                _ => {}
            }
            let bimodal = leader == 1 || (leader != 0 && self.psel > 512);
            if bimodal {
                self.bip += 1;
                if self.bip % 32 != 0 {
                    self.stamp[i] = 1; // least recently used: the next victim unless reused
                }
            }
        }
        self.dirty[i] = dirty;
        victim
    }
    fn remove(&mut self, line: u64) -> Option<bool> {
        let i = self.find(line)?;
        self.tags[i] = EMPTY;
        Some(std::mem::take(&mut self.dirty[i]))
    }
    fn set_dirty(&mut self, line: u64) -> bool {
        self.set_dirty_in(line, None)
    }
    fn set_dirty_in(&mut self, line: u64, slice: Option<(usize, usize)>) -> bool {
        match self.find_in(line, slice) {
            Some(i) => {
                self.dirty[i] = true;
                true
            }
            None => false,
        }
    }
}

struct Core {
    l1: Cache,
    l2: Cache,
    recent: Vec<u64>,
}

pub struct Hierarchy {
    pub m: Machine,
    cores: Vec<Core>,
    l3: Option<Cache>,
    prefetch: Prefetch,
    seed: u64,
    partition_l3: bool,
    /// lines written back to DRAM, and fetched from it (demand and prefetch)
    pub dram_writebacks: u64,
    pub dram_fills: u64,
    pub prefetches: u64,
    pub nt_stores: u64,
}

impl Hierarchy {
    pub fn new(m: Machine, cores: usize, prefetch: Prefetch, seed: u64, l3_policy: Policy) -> Hierarchy {
        let cores = (0..cores)
            .map(|_| Core { l1: Cache::new(m.l1, Index::Modulo, Policy::Lru), l2: Cache::new(m.l2, Index::Modulo, Policy::Lru), recent: vec![] })
            .collect();
        let l3 = (m.l3.bytes > 0).then(|| Cache::new(m.l3, Index::Hash, l3_policy));
        Hierarchy { m, cores, l3, prefetch, seed, partition_l3: false, dram_writebacks: 0, dram_fills: 0, prefetches: 0, nt_stores: 0 }
    }

    fn l3_slice(&self, c: usize) -> Option<(usize, usize)> {
        self.partition_l3.then_some((c, self.cores.len()))
    }

    /// virtual address on `space` (core id or shared group id) to a physical line
    pub fn phys_line(&self, space: usize, addr: u64, physical: bool) -> u64 {
        if !physical {
            return addr / 64;
        }
        let vpage = (addr >> 12) ^ ((space as u64) << 44);
        let frame = mix(vpage ^ self.seed) & ((1 << 30) - 1);
        (frame << 6) | ((addr >> 6) & 63)
    }

    fn l2_victim(&mut self, c: usize, v: Option<(u64, bool)>) {
        if let Some((line, true)) = v {
            let sl = self.l3_slice(c);
            match &mut self.l3 {
                Some(l3) => {
                    if !l3.set_dirty_in(line, sl) {
                        if let Some((_, d)) = l3.insert_in(line, true, sl) {
                            self.dram_writebacks += d as u64;
                        }
                    }
                }
                None => self.dram_writebacks += 1,
            }
        }
    }

    fn l1_victim(&mut self, c: usize, v: Option<(u64, bool)>) {
        if !self.m.writeback_alloc {
            return;
        }
        if let Some((line, true)) = v {
            if !self.cores[c].l2.set_dirty(line) {
                let v2 = self.cores[c].l2.insert(line, true);
                self.l2_victim(c, v2);
            }
        }
    }

    /// fill the L3 with a line from DRAM, back-invalidating an inclusive L3's victim
    fn l3_fill(&mut self, c: usize, line: u64) {
        self.dram_fills += 1;
        let sl = self.l3_slice(c);
        let Some(l3) = &mut self.l3 else { return };
        if let Some((victim, mut dirty)) = l3.insert_in(line, false, sl) {
            if self.m.inclusive_l3 {
                for core in &mut self.cores {
                    dirty |= core.l1.remove(victim).unwrap_or(false);
                    dirty |= core.l2.remove(victim).unwrap_or(false);
                }
            }
            self.dram_writebacks += dirty as u64;
        }
    }

    fn l2_fill(&mut self, c: usize, line: u64) {
        let v = self.cores[c].l2.insert(line, false);
        if self.m.writeback_alloc {
            self.l2_victim(c, v);
        }
    }

    /// Non-temporal (cache-bypassing) store to `line`: does not allocate in L1/L2/L3.
    /// If already resident, drops/flushes it without polluting; otherwise streams straight to DRAM.
    pub fn access_nt_store(&mut self, c: usize, line: u64) -> u8 {
        self.nt_stores += 1;
        self.cores[c].l1.remove(line);
        self.cores[c].l2.remove(line);
        let sl = self.l3_slice(c);
        if let Some(l3) = &mut self.l3 {
            if let Some(i) = l3.find_in(line, sl) {
                l3.tags[i] = EMPTY;
                l3.dirty[i] = false;
            }
        }
        1
    }

    /// one line access on `core`: the level that served it (1 L1, 2 L2, 3 L3, 4 DRAM)
    pub fn access(&mut self, c: usize, line: u64, store: bool) -> u8 {
        if self.cores[c].l1.hit(line, store) {
            return 1;
        }
        let level = if self.cores[c].l2.hit(line, false) {
            2
        } else {
            let sl = self.l3_slice(c);
            let in_l3 = self.l3.as_mut().is_some_and(|l3| l3.hit_in(line, false, sl));
            let level = if in_l3 {
                3
            } else {
                self.l3_fill(c, line);
                4
            };
            self.l2_fill(c, line);
            if self.prefetch == Prefetch::Stream {
                let page = line >> 6;
                let seq = self.cores[c].recent.contains(&(line.wrapping_sub(1)));
                if seq {
                    for k in 1..=DEGREE {
                        let p = line + k;
                        if p >> 6 != page {
                            break;
                        }
                        if self.cores[c].l2.find(p).is_none() {
                            self.prefetches += 1;
                            let in_l3 = self.l3.as_mut().is_some_and(|l3| l3.hit_in(p, false, sl));
                            if !in_l3 {
                                self.l3_fill(c, p);
                            }
                            self.l2_fill(c, p);
                        }
                    }
                }
            }
            level
        };
        if self.prefetch == Prefetch::Stream {
            let r = &mut self.cores[c].recent;
            if r.len() == HISTORY {
                r.remove(0);
            }
            r.push(line);
        }
        let v = self.cores[c].l1.insert(line, store);
        self.l1_victim(c, v);
        level
    }
}

#[derive(Default, Clone, Debug)]
pub struct StageCache {
    /// records, and those any of whose lines missed L1, and missed L2 (Cachegrind counts a
    /// reference once, as a miss if any of its lines missed)
    pub records: [u64; 2],
    pub rec_l1_miss: [u64; 2],
    pub rec_l2_miss: [u64; 2],
    pub line_accesses: u64,
    pub load_lines: u64,
    pub served: [u64; 5],
    pub load_served: [u64; 5],
}

pub struct Run {
    /// per log: the level that served each record (the worst of its lines)
    pub levels: Vec<Vec<u8>>,
    /// per log, per stage
    pub stages: Vec<Vec<StageCache>>,
    pub dram_fills: u64,
    pub dram_writebacks: u64,
    pub prefetches: u64,
    pub nt_stores: u64,
}

pub struct Options {
    pub cores: usize,
    pub prefetch: Prefetch,
    pub physical: bool,
    pub seed: u64,
    /// replay each core's logs this many times, keeping only the last pass (warm caches)
    pub passes: usize,
    /// the last level's insertion policy
    pub l3_policy: Policy,
    /// region names whose stores bypass caches (non-temporal write-combining stores)
    pub bypass_store_regions: Vec<String>,
    /// stagger starting offsets across cores (phase de-correlation)
    pub stagger: bool,
    /// region names mapped to shared physical frames within groups of `share_group` cores
    pub shared_regions: Vec<String>,
    pub share_group: usize,
    /// rotate a region across `W` distinct physical buffer slots across blocks/passes on a core
    pub rotate_region: Option<(String, usize)>,
    /// partition L3 sets evenly across physical cores
    pub partition_l3: bool,
    /// hardware threads per physical core sharing L1+L2 (default 1; 2 models 2-way SMT)
    pub smt: usize,
    /// if >0 and multiple logs map to the same logical core, interleave them in chunks of Q records
    pub interleave_quantum: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            cores: 1,
            prefetch: Prefetch::None,
            physical: true,
            seed: 1,
            passes: 1,
            l3_policy: Policy::Lru,
            bypass_store_regions: Vec::new(),
            stagger: false,
            shared_regions: Vec::new(),
            share_group: 2,
            rotate_region: None,
            partition_l3: false,
            smt: 1,
            interleave_quantum: 0,
        }
    }
}

fn region_ranges(log: &Log, names: &[String]) -> Vec<(u64, u64)> {
    names
        .iter()
        .filter_map(|n| log.regions.iter().find(|r| r.name == *n).map(|r| (r.base, r.base + r.bytes)))
        .collect()
}

fn in_ranges(addr: u64, ranges: &[(u64, u64)]) -> bool {
    ranges.iter().any(|&(a, b)| addr >= a && addr < b)
}

/// Replays `logs` on `opts.cores` logical cores: log `i` on core `i % cores`, cores interleaved
/// one record at a time, each core's logs one after another (or interleaved in quanta).
pub fn run(m: &Machine, logs: &[&Log], opts: &Options) -> Run {
    let smt = opts.smt.max(1);
    let phys_cores = opts.cores.div_ceil(smt).max(1);
    let mut h = Hierarchy::new(m.clone(), phys_cores, opts.prefetch, opts.seed, opts.l3_policy);
    h.partition_l3 = opts.partition_l3;
    let per_core: Vec<Vec<usize>> = (0..opts.cores).map(|c| (c..logs.len()).step_by(opts.cores).collect()).collect();
    let bypass_ranges: Vec<Vec<(u64, u64)>> = logs.iter().map(|l| region_ranges(l, &opts.bypass_store_regions)).collect();
    let shared_ranges: Vec<Vec<(u64, u64)>> = logs.iter().map(|l| region_ranges(l, &opts.shared_regions)).collect();
    let rotate_ranges: Vec<Option<(u64, u64)>> = logs
        .iter()
        .map(|l| {
            opts.rotate_region
                .as_ref()
                .and_then(|(n, _)| l.regions.iter().find(|r| r.name == *n).map(|r| (r.base, r.base + r.bytes)))
        })
        .collect();
    let mut levels: Vec<Vec<u8>> = logs.iter().map(|l| vec![0; l.recs.len()]).collect();
    let mut stages: Vec<Vec<StageCache>> = logs.iter().map(|l| vec![StageCache::default(); l.stages.len()]).collect();
    let (mut f0, mut w0, mut p0, mut nt0) = (0, 0, 0, 0);
    let passes = opts.passes.max(1);
    for pass in 0..passes {
        let last = pass + 1 == passes;
        if last {
            (f0, w0, p0, nt0) = (h.dram_fills, h.dram_writebacks, h.prefetches, h.nt_stores);
        }
        // Per logical core: track record progress for each assigned log
        // When interleave_quantum == 0: sequential over per_core[c] (original behavior).
        // When interleave_quantum > 0: round-robin over per_core[c] in chunks of Q records.
        let mut cursors: Vec<Vec<usize>> = per_core
            .iter()
            .enumerate()
            .map(|(c, v)| {
                v.iter()
                    .map(|&li| {
                        let len = logs[li].recs.len();
                        if opts.stagger && opts.cores > 1 && len > 0 {
                            (c * len) / opts.cores
                        } else {
                            0
                        }
                    })
                    .collect()
            })
            .collect();
        let mut done_cnt: Vec<Vec<usize>> = per_core.iter().map(|v| vec![0; v.len()]).collect();
        let mut active_slot: Vec<(usize, usize)> = vec![(0, 0); opts.cores]; // (k in per_core[c], q_used)
        loop {
            let mut any = false;
            for c in 0..opts.cores {
                let nlogs = per_core[c].len();
                if nlogs == 0 {
                    continue;
                }
                let (mut k, mut q_used) = active_slot[c];
                // find next unfinished log on core c
                let mut found = false;
                for _ in 0..nlogs {
                    if k >= nlogs {
                        k = 0;
                    }
                    let li = per_core[c][k];
                    if done_cnt[c][k] < logs[li].recs.len() {
                        found = true;
                        break;
                    }
                    k += 1;
                    q_used = 0;
                }
                if !found {
                    continue;
                }
                any = true;
                let li = per_core[c][k];
                let len = logs[li].recs.len();
                let i = cursors[c][k] % len;
                let r = logs[li].recs[i];
                let pc = c / smt;
                let (a, b) = r.lines();
                let is_nt = !r.is_load() && in_ranges(r.addr, &bypass_ranges[li]);
                let is_shared = in_ranges(r.addr, &shared_ranges[li]);
                let space = if is_shared {
                    let g = opts.share_group;
                    if g == 0 {
                        0x10_0000
                    } else {
                        0x10_0000 + (c / g)
                    }
                } else {
                    c
                };
                let rot_off: u64 = if let (Some((_, w)), Some((rb, re))) = (&opts.rotate_region, rotate_ranges[li]) {
                    if *w > 1 && r.addr >= rb && r.addr < re {
                        let slot = (pass * nlogs + k) % *w;
                        let span = ((re - rb).div_ceil(4096)) * 4096;
                        (slot as u64) * span
                    } else {
                        0
                    }
                } else {
                    0
                };
                let mut worst = 1u8;
                for l in a..=b {
                    let pl = h.phys_line(space, l * 64 + rot_off, opts.physical);
                    let lv = if is_nt { h.access_nt_store(pc, pl) } else { h.access(pc, pl, !r.is_load()) };
                    worst = worst.max(lv);
                    if last {
                        let s = &mut stages[li][usize::from(r.stage)];
                        s.line_accesses += 1;
                        s.served[usize::from(lv)] += 1;
                        if r.is_load() {
                            s.load_lines += 1;
                            s.load_served[usize::from(lv)] += 1;
                        }
                    }
                }
                if last {
                    levels[li][i] = worst;
                    let s = &mut stages[li][usize::from(r.stage)];
                    let kind_i = usize::from(r.kind);
                    s.records[kind_i] += 1;
                    s.rec_l1_miss[kind_i] += (worst > 1) as u64;
                    s.rec_l2_miss[kind_i] += (worst > 2) as u64;
                }
                cursors[c][k] = (cursors[c][k] + 1) % len;
                done_cnt[c][k] += 1;
                if opts.interleave_quantum > 0 {
                    q_used += 1;
                    if q_used >= opts.interleave_quantum || done_cnt[c][k] >= len {
                        k = (k + 1) % nlogs;
                        q_used = 0;
                    }
                } else if done_cnt[c][k] >= len {
                    k += 1;
                    q_used = 0;
                }
                active_slot[c] = (k, q_used);
            }
            if !any {
                break;
            }
        }
    }
    Run {
        levels,
        stages,
        dram_fills: h.dram_fills - f0,
        dram_writebacks: h.dram_writebacks - w0,
        prefetches: h.prefetches - p0,
        nt_stores: h.nt_stores - nt0,
    }
}

pub fn report(m: &Machine, logs: &[&Log], r: &Run) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let _ = writeln!(s, "# cache: {} on {} log(s); DRAM fills {} lines ({:.1} KiB), writebacks {} lines, prefetches {}, nt_stores {}",
        m.name, logs.len(), r.dram_fills, r.dram_fills as f64 / 16.0, r.dram_writebacks, r.prefetches, r.nt_stores);
    let _ = writeln!(s, "log\tstage\tline_acc\tL1\tL2\tL3\tDRAM\tload_lines\tload_L1miss\tload_L2miss\tload_L3miss\tloads\tstores\tload_rec_L1miss\tstore_rec_L1miss\tload_rec_L2miss\tstore_rec_L2miss");
    for (li, st) in r.stages.iter().enumerate() {
        let mut tot = StageCache::default();
        for (si, x) in st.iter().enumerate() {
            if x.line_accesses == 0 {
                continue;
            }
            let _ = writeln!(s, "{li}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}", logs[li].stage_name(si as u8), x.line_accesses,
                x.served[1], x.served[2], x.served[3], x.served[4], x.load_lines,
                x.load_served[2] + x.load_served[3] + x.load_served[4], x.load_served[3] + x.load_served[4], x.load_served[4],
                x.records[0], x.records[1], x.rec_l1_miss[0], x.rec_l1_miss[1], x.rec_l2_miss[0], x.rec_l2_miss[1]);
            tot.line_accesses += x.line_accesses;
            tot.load_lines += x.load_lines;
            for k in 0..2 {
                tot.records[k] += x.records[k];
                tot.rec_l1_miss[k] += x.rec_l1_miss[k];
                tot.rec_l2_miss[k] += x.rec_l2_miss[k];
            }
            for k in 0..5 {
                tot.served[k] += x.served[k];
                tot.load_served[k] += x.load_served[k];
            }
        }
        let x = tot;
        let _ = writeln!(s, "{li}\tALL\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}", x.line_accesses, x.served[1], x.served[2], x.served[3], x.served[4],
            x.load_lines, x.load_served[2] + x.load_served[3] + x.load_served[4], x.load_served[3] + x.load_served[4], x.load_served[4],
            x.records[0], x.records[1], x.rec_l1_miss[0], x.rec_l1_miss[1], x.rec_l2_miss[0], x.rec_l2_miss[1]);
    }
    s
}
