use genson_core::{phase, schema, SchemaInferenceConfig};
fn main() {
    let a: Vec<_> = std::env::args().collect();
    let t: usize = a[2].parse().unwrap();
    let rows: Vec<String> = std::fs::read_to_string(&a[1])
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(t)
        .build()
        .unwrap();
    pool.install(|| {
        let cfg = SchemaInferenceConfig {
            delimiter: Some(b'\n'),
            avro: true,
            ..Default::default()
        };
        schema::drain();
        let (na, nb, _) = phase::lifetime(true);
        let start = std::time::Instant::now();
        let result = CALL;
        let ret = start.elapsed().as_secs_f64() * 1000.;
        let (fast, work, drain) = schema::drain();
        let full = start.elapsed().as_secs_f64() * 1000.;
        let (ma, mb, peak) = phase::lifetime(false);
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let hwm = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
        let kb: f64 = hwm.split_whitespace().nth(1).unwrap().parse().unwrap();
        let hash = xxhash_rust::xxh64::xxh64(result.to_string().as_bytes(), 0);
        println!(
            "{fast}\t{ret:.4}\t{full:.4}\t{work:.4}\t{drain:.4}\t{}\t{:.4}\t{:.4}\t{:.4}\t{hash:016x}",
            ma - na, (mb - nb) as f64 / 1048576., peak as f64 / 1048576., kb / 1024.
        );
    });
}
