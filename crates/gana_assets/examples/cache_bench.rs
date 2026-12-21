use std::{hint::black_box, path::PathBuf, time::Instant};
fn main() {
    let mut args = std::env::args_os().skip(1);
    let (Some(source), Some(cache)) = (
        args.next().map(PathBuf::from),
        args.next().map(PathBuf::from),
    ) else {
        eprintln!(
            "usage: cache_bench <model.gltf|model.glb|model.obj> <cache-directory> [iterations]"
        );
        std::process::exit(2);
    };
    let count = args
        .next()
        .and_then(|v| v.to_str().and_then(|s| s.parse::<usize>().ok()))
        .unwrap_or(10)
        .clamp(1, 100);
    let import_cached = if source
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("obj"))
    {
        gana_assets::import_obj_cached
    } else {
        gana_assets::import_gltf_cached
    };
    let initial = import_cached(&source, &cache).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    println!("Initial cache state -- {:?}", initial.state);
    for cached in [false, true] {
        let mut times = Vec::new();
        for _ in 0..count {
            let start = Instant::now();
            if cached {
                let result = import_cached(&source, &cache).unwrap_or_else(|e| {
                    eprintln!("{e}");
                    std::process::exit(1)
                });
                if result.state != gana_assets::CacheState::Hit {
                    eprintln!("Cache was not available: {:?}", result.state);
                    std::process::exit(1);
                }
                black_box(result);
            } else {
                black_box(gana_assets::import_model(&source).unwrap_or_else(|e| {
                    eprintln!("{e}");
                    std::process::exit(1)
                }));
            }
            times.push(start.elapsed().as_secs_f64() * 1000.);
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{} -- {count} runs, median {:.3} ms, max {:.3} ms",
            if cached { "Cached" } else { "Direct" },
            times[count / 2],
            times[count - 1]
        );
    }
}
