//! Synthetic comparison of registry indexing with and without whole-index snapshots.
use gana_assets::AssetRegistry;
use std::time::Instant;

fn run() -> Result<(), String> {
    let count = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "1000".into())
        .parse::<usize>()
        .map_err(|e| e.to_string())?;
    if !(1..=5000).contains(&count) {
        return Err("Model count must be between 1 and 5000".into());
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("gana-index-bench-{nonce}"));
    std::fs::create_dir(&root).map_err(|e| e.to_string())?;
    let result = (|| {
        std::fs::write(root.join("shared.bin"), b"data").map_err(|e| e.to_string())?;
        for i in 0..count {
            std::fs::write(
                root.join(format!("model-{i}.gltf")),
                r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"shared.bin","byteLength":4}]}"#,
            )
            .map_err(|e| e.to_string())?;
        }
        let mut snapshot_times = Vec::new();
        let mut journal_times = Vec::new();
        for round in 0..4 {
            let mut results = Vec::new();
            for snapshot in [round % 2 == 0, round % 2 != 0] {
                let mut registry = AssetRegistry::default();
                let start = Instant::now();
                for i in 0..count {
                    if snapshot {
                        let mut staged = registry.clone();
                        staged.index_gltf(&root, &format!("model-{i}.gltf"))?;
                        registry = staged;
                    } else {
                        registry.index_gltf(&root, &format!("model-{i}.gltf"))?;
                    }
                }
                let ms = start.elapsed().as_secs_f64() * 1000.;
                if snapshot {
                    snapshot_times.push(ms);
                } else {
                    journal_times.push(ms);
                }
                results.push(registry);
            }
            if results[0] != results[1] {
                return Err("Registry results differ".into());
            }
        }
        snapshot_times.sort_by(f64::total_cmp);
        journal_times.sort_by(f64::total_cmp);
        let snapshot_ms = (snapshot_times[1] + snapshot_times[2]) / 2.;
        let journal_ms = (journal_times[1] + journal_times[2]) / 2.;
        println!("{count} models, median of 4 runs, snapshot {snapshot_ms:.2} ms, journal {journal_ms:.2} ms");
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
