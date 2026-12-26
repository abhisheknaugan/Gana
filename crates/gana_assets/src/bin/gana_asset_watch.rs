//! Observe indexed project files without modifying the project or registry.
use gana_assets::{AssetRegistry, AssetWatch, AssetWatchMode, WatchIssue};
use std::{
    collections::BTreeSet,
    io::Read,
    path::Path,
    time::{Duration, Instant},
};

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_asset_watch PROJECT_ROOT REGISTRY DURATION_MS [--interval-ms 50..60000] [--content-bytes 1..67108864]";
    let mut args = std::env::args().skip(1);
    let root = args.next().ok_or(USAGE)?;
    let registry_path = args.next().ok_or(USAGE)?;
    let duration: u64 = args.next().ok_or(USAGE)?.parse().map_err(|_| USAGE)?;
    if !(100..=60_000).contains(&duration) {
        return Err(USAGE.into());
    }
    let mut interval = None;
    let mut mode = AssetWatchMode::Metadata;
    while let Some(flag) = args.next() {
        let value: usize = args.next().ok_or(USAGE)?.parse().map_err(|_| USAGE)?;
        match flag.as_str() {
            "--interval-ms" if interval.is_none() && (50..=60_000).contains(&value) => {
                interval = Some(value as u64)
            }
            "--content-bytes" if mode == AssetWatchMode::Metadata => {
                mode = AssetWatchMode::Content {
                    max_file_bytes: value,
                }
            }
            _ => return Err(USAGE.into()),
        }
    }
    let mut text = String::new();
    std::fs::File::open(Path::new(&registry_path))
        .map_err(|e| e.to_string())?
        .take(16 * 1024 * 1024 + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() > 16 * 1024 * 1024 {
        return Err("Registry exceeds size limit".into());
    }
    let registry = AssetRegistry::decode(&text)?;
    let watch = AssetWatch::start_with_mode(
        Path::new(&root),
        &registry,
        Duration::from_millis(interval.unwrap_or(3000)),
        mode,
    )?;
    let ready_deadline = Instant::now() + Duration::from_secs(60);
    while !watch.ready() {
        if !watch.running() || Instant::now() >= ready_deadline {
            return Err("Asset watch did not become ready".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let deadline = Instant::now() + Duration::from_millis(duration);
    let mut changed = BTreeSet::new();
    while Instant::now() < deadline {
        if !watch.running() {
            return Err("Asset watch stopped unexpectedly".into());
        }
        changed.extend(watch.drain());
        std::thread::sleep(Duration::from_millis(10));
    }
    changed.extend(watch.drain());
    let affected = registry.affected_by_many(changed.iter().copied())?;
    let paths = |ids: &BTreeSet<_>| -> Vec<&str> {
        ids.iter()
            .map(|id| registry.assets()[id].source())
            .collect()
    };
    let issues: Vec<_> = watch.issues().into_iter().map(|(id, issue)| {
        let path = registry.assets()[&id].source();
        match issue {
            WatchIssue::OutsideProject => json::object! { path: path, kind: "outside_project" },
            WatchIssue::NotAFile => json::object! { path: path, kind: "not_a_file" },
            WatchIssue::TooLarge { bytes, limit } => json::object! { path: path, kind: "too_large", bytes: bytes.to_string(), limit: limit.to_string() },
            WatchIssue::Io(error) => json::object! { path: path, kind: "io", error: error },
        }
    }).collect();
    let mut report =
        json::object! { version: 1, changed: paths(&changed), affected: paths(&affected) };
    let mut issue_array = json::JsonValue::new_array();
    for issue in issues {
        issue_array.push(issue).map_err(|e| e.to_string())?;
    }
    report["issues"] = issue_array;
    println!("{}", report.dump());
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana asset watch: {error}");
        std::process::exit(1);
    }
}
