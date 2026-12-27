//! Minimal `dstl 1` binary log writer (matches `research/projectors/FORMAT.md`).

use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

pub const NONE: u32 = u32::MAX;

#[derive(Clone, Debug)]
pub struct Region {
    pub name: String,
    pub base: u64,
    pub bytes: u64,
}

pub struct Log {
    pub meta: Vec<(String, String)>,
    pub regions: Vec<Region>,
    pub stages: Vec<String>,
    pub recs: Vec<[u8; 16]>,
}

impl Log {
    pub fn new(stages: &[&str]) -> Self {
        Self {
            meta: Vec::new(),
            regions: Vec::new(),
            stages: stages.iter().map(|s| (*s).to_string()).collect(),
            recs: Vec::new(),
        }
    }

    pub fn meta(&mut self, k: &str, v: impl Into<String>) {
        self.meta.push((k.to_string(), v.into()));
    }

    pub fn region(&mut self, name: &str, base: u64, bytes: u64) -> u8 {
        let id = self.regions.len() as u8;
        self.regions.push(Region {
            name: name.to_string(),
            base,
            bytes,
        });
        id
    }

    #[inline(always)]
    pub fn push(&mut self, addr: u64, dep: u32, size: usize, kind: u8, stage: u8) {
        let sz = size.clamp(1, u16::MAX as usize) as u16;
        let mut r = [0u8; 16];
        r[0..8].copy_from_slice(&addr.to_le_bytes());
        r[8..12].copy_from_slice(&dep.to_le_bytes());
        r[12..14].copy_from_slice(&sz.to_le_bytes());
        r[14] = kind;
        r[15] = stage;
        self.recs.push(r);
    }

    #[inline(always)]
    pub fn ld(&mut self, addr: u64, size: usize, stage: u8, dep: u32) -> u32 {
        let idx = self.recs.len() as u32;
        self.push(addr, dep, size, 0, stage);
        idx
    }

    #[inline(always)]
    pub fn st(&mut self, addr: u64, size: usize, stage: u8, dep: u32) {
        self.push(addr, dep, size, 1, stage);
    }

    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        let mut hdr = String::new();
        writeln!(hdr, "dstl 1").unwrap();
        for (k, v) in &self.meta {
            writeln!(hdr, "meta {k} {v}").unwrap();
        }
        for (i, r) in self.regions.iter().enumerate() {
            writeln!(hdr, "region {i} {} {:#x} {}", r.name, r.base, r.bytes).unwrap();
        }
        for (i, s) in self.stages.iter().enumerate() {
            writeln!(hdr, "stage {i} {s}").unwrap();
        }
        writeln!(hdr, "records {}", self.recs.len()).unwrap();
        writeln!(hdr, "end").unwrap();

        let mut w = BufWriter::with_capacity(1 << 20, File::create(path)?);
        w.write_all(hdr.as_bytes())?;
        for r in &self.recs {
            w.write_all(r)?;
        }
        w.flush()
    }
}
