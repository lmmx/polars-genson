// This adapter is appended to the historical bare harness. No change to the library.
fn run_matched(args: &[String]) {
    let paths = [&args[2], &args[3], &args[4]];
    let inputs = paths.map(|p| load_rows(p, "item", usize::MAX));
    let sizes: Vec<_> = inputs
        .iter()
        .map(|v| (v.len(), v.iter().map(String::len).sum::<usize>()))
        .collect();
    let cfg = config_for("default_ndjson");
    let n = pool().current_num_threads();
    let mut output = Vec::new();
    for item in args[5].bytes() {
        let j = (item - b'0') as usize;
        let rows = &inputs[j];
        let (u0, s0, f0, _) = rusage();
        let start = Instant::now();
        let result = pool().install(|| {
            on_the_pool(|| infer_json_schema_from_strings(rows, cfg.clone()).expect("matched"))
        });
        let wall = start.elapsed().as_nanos() as u64;
        let (u1, s1, f1, _) = rusage();
        let cpu = ((u1 - u0 + s1 - s0) * 1e6).round() as i64;
        let hash = xxhash_rust::xxh64::xxh64(result.schema.to_string().as_bytes(), 0);
        output.push((j, wall, cpu, f1 - f0, format!("{hash:016x}")));
    }
    println!(
        "{}",
        serde_json::json!({"sizes":sizes,"threads":n,"events":output})
    );
}
