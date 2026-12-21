use std::{path::PathBuf, time::Instant};

fn main() {
    let mut args = std::env::args_os().skip(1);
    let Some(path) = args.next().map(PathBuf::from) else {
        eprintln!("usage: import_bench <model.gltf|model.glb|model.obj> [iterations]");
        std::process::exit(2);
    };
    let count = args
        .next()
        .and_then(|v| v.to_str().and_then(|s| s.parse::<usize>().ok()))
        .unwrap_or(10)
        .clamp(1, 1000);
    let mut samples = Vec::with_capacity(count);
    for _ in 0..count {
        let start = Instant::now();
        let asset = gana_assets::import_model(&path).unwrap_or_else(|e| {
            eprintln!("{e}");
            std::process::exit(1);
        });
        samples.push(start.elapsed());
        std::hint::black_box(asset);
    }
    samples.sort_unstable();
    println!(
        "{count} imports -- median {:.3} ms, max {:.3} ms",
        samples[count / 2].as_secs_f64() * 1000.,
        samples[count - 1].as_secs_f64() * 1000.
    );
}
