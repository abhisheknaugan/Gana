//! Synthetic metadata polling workload for registered assets.
use gana_assets::{AssetRegistry, AssetWatch};
use std::time::{Duration, Instant};

fn run() -> Result<(), String> {
    let count = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "1000".into())
        .parse::<usize>()
        .map_err(|e| e.to_string())?;
    if !(1..=5000).contains(&count) {
        return Err("Count must be 1 to 5000".into());
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("gana-watch-bench-{nonce}"));
    std::fs::create_dir(&root).map_err(|e| e.to_string())?;
    let result = (|| {
        let mut registry = AssetRegistry::default();
        for i in 0..count {
            let name = format!("asset-{i}.bin");
            std::fs::write(root.join(&name), b"data").map_err(|e| e.to_string())?;
            registry.register(&name)?;
        }
        let canonical = root.canonicalize().map_err(|e| e.to_string())?;
        let mut scans = Vec::new();
        for _ in 0..3 {
            let start = Instant::now();
            for asset in registry.assets().values() {
                let path = canonical
                    .join(asset.source())
                    .canonicalize()
                    .map_err(|e| e.to_string())?;
                let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
                std::hint::black_box((meta.len(), meta.modified().map_err(|e| e.to_string())?));
            }
            scans.push(start.elapsed().as_secs_f64() * 1000.);
        }
        scans.sort_by(f64::total_cmp);
        let start = Instant::now();
        let watch = AssetWatch::start(&root, &registry, Duration::from_millis(50))?;
        let deadline = Instant::now() + Duration::from_secs(30);
        while !watch.ready() {
            if !watch.running() || Instant::now() > deadline {
                return Err("Watch startup failed".into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let startup = start.elapsed().as_secs_f64() * 1000.;
        let start = Instant::now();
        std::fs::write(root.join("asset-0.bin"), b"changed").map_err(|e| e.to_string())?;
        loop {
            if !watch.drain().is_empty() {
                break;
            }
            if !watch.running() || Instant::now() > deadline {
                return Err("Watch detection failed".into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let detection = start.elapsed().as_secs_f64() * 1000.;
        drop(watch);
        println!("{count} files, metadata scan median {:.2} ms, watch startup {startup:.2} ms, debounced detection {detection:.2} ms", scans[1]);
        Ok(())
    })();
    let cleanup = std::fs::remove_dir_all(root).map_err(|e| e.to_string());
    result.and(cleanup)
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
