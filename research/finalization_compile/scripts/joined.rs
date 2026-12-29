// The generated prefix contains the campaign's corpus constructors and rusage.
// No edits to the library, pool tracker, custom allocator or timing hooks.
fn main() {
    let mut args = std::env::args().skip(1);
    let case = args.next().unwrap();
    let verify = args.next().as_deref() == Some("verify");
    let mut spec = load_corpus(&case).unwrap();
    spec.config.avro = true;
    let rows = &spec.rows;
    let config = spec.config;
    let ((u, s, _), start, count, output, width) = rayon::ThreadPoolBuilder::new()
        .build_scoped(
            |worker| worker.run(),
            |pool| {
                pool.broadcast(|_| ());
                let usage = rusage();
                let start = std::time::Instant::now();
                let (count, output) = pool.install(move || {
                    let result = infer_json_schema_from_strings(rows, config).unwrap();
                    let count = result.processed_count;
                    let output = verify.then(|| serde_json::to_vec(&result.schema).unwrap());
                    drop(std::hint::black_box(result));
                    (count, output)
                });
                (usage, start, count, output, pool.current_num_threads())
            },
        )
        .unwrap();
    // Scoped workers have exited, including every independently spawned drop.
    let wall = start.elapsed().as_nanos();
    let (u1, s1, rss) = rusage();
    if let Some(bytes) = output {
        use std::io::Write;
        std::io::stdout().write_all(&bytes).unwrap();
    } else {
        println!(
            "{}",
            serde_json::json!({
                "threads":width, "processed":count, "wall_ns":wall,
                "cpu_us":((u1+s1-u-s)*1e6).round() as i64, "rss_kib":rss,
            })
        );
    }
}
