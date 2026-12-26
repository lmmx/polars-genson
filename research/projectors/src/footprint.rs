//! The footprint projector: machine-independent. For each stage and in all, the working set
//! (distinct 64-byte lines and 4 KiB pages touched, and by region) and the reuse distance of
//! every line access: the number of *distinct* other lines touched since the line's last use
//! (Mattson's LRU stack distance). A fully associative LRU cache of `C` lines hits exactly the
//! accesses whose distance is below `C`, so the distance distribution is the miss-ratio curve
//! of every such cache at once.
use crate::log::{Log, LINE};
use std::collections::HashMap;

/// Fenwick tree over access times, marking each line's most recent access
struct Fenwick(Vec<u32>);
impl Fenwick {
    fn add(&mut self, mut i: usize, v: i32) {
        i += 1;
        while i < self.0.len() {
            self.0[i] = (self.0[i] as i32 + v) as u32;
            i += i & i.wrapping_neg();
        }
    }
    fn prefix(&self, mut i: usize) -> u32 {
        let mut s = 0;
        while i > 0 {
            s += self.0[i];
            i -= i & i.wrapping_neg();
        }
        s
    }
}

/// Reuse distances of every line access, in order: `None` for a first touch
pub struct Distances {
    /// (record index, line, distance)
    pub acc: Vec<(u32, u64, Option<u32>)>,
}

pub fn distances(log: &Log) -> Distances {
    let mut acc = Vec::with_capacity(log.recs.len() * 5 / 4);
    for (i, r) in log.recs.iter().enumerate() {
        let (a, b) = r.lines();
        for l in a..=b {
            acc.push((i as u32, l, None));
        }
    }
    let mut fw = Fenwick(vec![0; acc.len() + 1]);
    let mut last: HashMap<u64, usize> = HashMap::with_capacity(1 << 16);
    for t in 0..acc.len() {
        let l = acc[t].1;
        if let Some(t0) = last.insert(l, t) {
            // distinct lines whose latest access lies strictly between t0 and t
            let d = fw.prefix(t) - fw.prefix(t0 + 1);
            acc[t].2 = Some(d);
            fw.add(t0, -1);
        }
        fw.add(t, 1);
    }
    Distances { acc }
}

/// Capacities reported, in lines, with their names
pub const CAPS: &[(u64, &str)] = &[
    (512, "32KiB"),
    (2048, "128KiB"),
    (4096, "256KiB"),
    (5600, "350KiB"),
    (8192, "512KiB"),
    (16384, "1MiB"),
    (32768, "2MiB"),
    (327_680, "20MiB"),
];

#[derive(Default, Clone)]
pub struct StageFoot {
    pub records: u64,
    pub loads: u64,
    pub stores: u64,
    pub bytes: u64,
    pub line_accesses: u64,
    pub lines: u64,
    pub pages: u64,
    pub cold: u64,
    /// line accesses with distance >= each of CAPS (misses of that fully associative LRU),
    /// cold included
    pub beyond: Vec<u64>,
    pub median_reuse: Option<u32>,
    pub p90_reuse: Option<u32>,
}

pub struct Footprint {
    /// by stage id; the last entry is the whole log
    pub stages: Vec<(String, StageFoot)>,
    /// distinct lines by region name, whole log
    pub regions: Vec<(String, u64, u64)>,
}

pub fn project(log: &Log) -> Footprint {
    let ds = distances(log);
    let ns = log.stages.len();
    let mut out: Vec<StageFoot> = vec![StageFoot { beyond: vec![0; CAPS.len()], ..Default::default() }; ns + 1];
    let mut lines: Vec<std::collections::HashSet<u64>> = vec![Default::default(); ns + 1];
    let mut pages: Vec<std::collections::HashSet<u64>> = vec![Default::default(); ns + 1];
    let mut reuse: Vec<Vec<u32>> = vec![vec![]; ns + 1];
    for r in &log.recs {
        for s in [usize::from(r.stage), ns] {
            let f = &mut out[s];
            f.records += 1;
            if r.is_load() { f.loads += 1 } else { f.stores += 1 }
            f.bytes += u64::from(r.size);
        }
    }
    for &(i, l, d) in &ds.acc {
        let st = usize::from(log.recs[i as usize].stage);
        for s in [st, ns] {
            let f = &mut out[s];
            f.line_accesses += 1;
            lines[s].insert(l);
            pages[s].insert(l * LINE / 4096);
            match d {
                None => {
                    f.cold += 1;
                    for b in f.beyond.iter_mut() {
                        *b += 1;
                    }
                }
                Some(d) => {
                    reuse[s].push(d);
                    for (k, &(c, _)) in CAPS.iter().enumerate() {
                        if u64::from(d) >= c {
                            f.beyond[k] += 1;
                        }
                    }
                }
            }
        }
    }
    for s in 0..=ns {
        out[s].lines = lines[s].len() as u64;
        out[s].pages = pages[s].len() as u64;
        let v = &mut reuse[s];
        if !v.is_empty() {
            v.sort_unstable();
            out[s].median_reuse = Some(v[v.len() / 2]);
            out[s].p90_reuse = Some(v[v.len() * 9 / 10]);
        }
    }
    let mut by_region: HashMap<String, (std::collections::HashSet<u64>, u64)> = HashMap::new();
    for &(i, l, _) in &ds.acc {
        let r = &log.recs[i as usize];
        let name = log.region_of(r.addr).map_or("(none)".to_string(), |g| g.name.clone());
        let e = by_region.entry(name).or_default();
        e.0.insert(l);
        e.1 += 1;
    }
    let mut regions: Vec<(String, u64, u64)> =
        by_region.into_iter().map(|(k, (s, n))| (k, s.len() as u64, n)).collect();
    regions.sort();
    let mut stages: Vec<(String, StageFoot)> =
        (0..ns).map(|s| (log.stage_name(s as u8).to_string(), out[s].clone())).collect();
    stages.push(("ALL".into(), out[ns].clone()));
    Footprint { stages, regions }
}

pub fn report(log: &Log, f: &Footprint) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let _ = writeln!(s, "# footprint: {} records", log.recs.len());
    let _ = write!(s, "stage\trecords\tloads\tstores\tbytes\tline_acc\tlines\tKiB\tpages\tcold");
    for (_, n) in CAPS {
        let _ = write!(s, "\tmiss@{n}");
    }
    let _ = writeln!(s, "\tmedian_reuse\tp90_reuse");
    for (name, x) in &f.stages {
        if x.records == 0 {
            continue;
        }
        let _ = write!(
            s,
            "{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.1}\t{}\t{}",
            x.records, x.loads, x.stores, x.bytes, x.line_accesses, x.lines, x.lines as f64 * 64.0 / 1024.0, x.pages, x.cold
        );
        for b in &x.beyond {
            let _ = write!(s, "\t{:.4}", *b as f64 / x.line_accesses.max(1) as f64);
        }
        let o = |v: Option<u32>| v.map_or("-".into(), |x| x.to_string());
        let _ = writeln!(s, "\t{}\t{}", o(x.median_reuse), o(x.p90_reuse));
    }
    let _ = writeln!(s, "\nregion\tlines\tKiB\tline_accesses");
    for (name, l, n) in &f.regions {
        let _ = writeln!(s, "{name}\t{l}\t{:.1}\t{n}", *l as f64 * 64.0 / 1024.0);
    }
    s
}
