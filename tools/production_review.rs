//! Repository review inventory and conservative source marker checks.
//! Run from the repository root. The markers are review prompts, not proof of defects.
use std::collections::BTreeMap;
use std::fs;
use std::process::Command;

const BASELINE: &str = "docs/production-risk-baseline.tsv";
const SNAPSHOT: &str = "docs/production-review-snapshot.tsv";

fn tracked_files() -> Result<Vec<String>, String> {
    let output = Command::new("git")
        .args(["ls-files", "-z"])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err("git ls-files failed".into());
    }
    let paths = std::str::from_utf8(&output.stdout).map_err(|e| e.to_string())?;
    Ok(paths
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect())
}

fn text_kind(path: &str) -> Option<&'static str> {
    let extension = path.rsplit('.').next().unwrap_or("");
    if path.starts_with("vendor/") {
        return Some("upstream");
    }
    if path.starts_with("site/") {
        return Some("generated");
    }
    if path.starts_with("examples/") || path.starts_with("benchmarks/") {
        return Some("fixture");
    }
    match extension {
        "rs" if path.starts_with("crates/") => Some("engine"),
        "rs" | "py" | "ps1" | "sh" => Some("tool"),
        "md" | "txt" => Some("documentation"),
        "toml" | "json" | "yml" | "yaml" | "lock" | "tsv" | "svg" => Some("data"),
        "html" | "css" | "js" | "glsl" => Some("presentation"),
        _ if !path.contains('.') || path.starts_with('.') => Some("configuration"),
        _ => Some("other text"),
    }
}

// Stable noncryptographic fingerprint for comparing review snapshots.
fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    })
}

fn markers(line: &str) -> Vec<&'static str> {
    let mut found = Vec::new();
    for (category, patterns) in [
        (
            "unfinished",
            &["todo!", "unimplemented!", "TODO", "FIXME"][..],
        ),
        ("unsafe", &["unsafe {", "unsafe fn", "unsafe extern"][..]),
        ("ignored", &["#[ignore"][..]),
        (
            "panic",
            &["panic!", "unreachable!", ".unwrap(", ".expect("][..],
        ),
        (
            "blocking",
            &[
                "read_to_string(",
                "read_to_end(",
                "fs::read(",
                ".recv(",
                ".join(",
                ".wait(",
            ][..],
        ),
        ("copy", &[".clone(", ".to_vec("][..]),
        (
            "capacity",
            &["MAX_", "budget exceeded", "Budget exceeded"][..],
        ),
        (
            "platform",
            &["cfg(windows)", "cfg(target_os", "cfg(unix)"][..],
        ),
        (
            "unsupported",
            &["unsupported", "not supported", "not yet"][..],
        ),
    ] {
        if patterns.iter().any(|pattern| line.contains(pattern)) {
            found.push(category);
        }
    }
    found
}

type Counts = BTreeMap<(String, String), usize>;

fn scan(
    paths: &[String],
    filter: Option<&str>,
    emit: bool,
    engine_only: bool,
) -> Result<Counts, String> {
    let mut counts = Counts::new();
    for path in paths {
        if text_kind(path).is_none()
            || (engine_only && !(path.starts_with("crates/") && path.ends_with(".rs")))
        {
            continue;
        }
        if filter.is_some_and(|prefix| !path.starts_with(prefix)) {
            continue;
        }
        let bytes = fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        let Ok(source) = std::str::from_utf8(&bytes) else {
            continue;
        };
        if source.contains('\0') {
            continue;
        }
        for (index, line) in source.lines().enumerate() {
            for marker in markers(line) {
                if emit {
                    println!("{path}:{}\t{marker}\t{}", index + 1, line.trim());
                }
                *counts.entry((path.clone(), marker.into())).or_default() += 1;
            }
        }
    }
    Ok(counts)
}

fn guarded(category: &str) -> bool {
    matches!(
        category,
        "unfinished" | "unsafe" | "ignored" | "unsupported" | "platform"
    )
}

fn baseline_text(counts: &Counts) -> String {
    let mut text = String::from("source\tcategory\tcount\n");
    for ((path, category), count) in counts {
        if !guarded(category) {
            continue;
        }
        if guarded(category) {
            text.push_str(&format!("{path}\t{category}\t{count}\n"));
        }
    }
    text
}

fn read_baseline() -> Result<Counts, String> {
    let content = fs::read_to_string(BASELINE).map_err(|e| e.to_string())?;
    let mut counts = Counts::new();
    for line in content.lines().skip(1) {
        let fields: Vec<_> = line.split('\t').collect();
        if fields.len() != 3 || !guarded(fields[1]) {
            return Err(format!("Invalid baseline row: {line}"));
        }
        let count = fields[2].parse::<usize>().map_err(|e| e.to_string())?;
        if counts
            .insert((fields[0].into(), fields[1].into()), count)
            .is_some()
        {
            return Err(format!("Duplicate baseline row: {line}"));
        }
    }
    Ok(counts)
}

fn check_counts(current: &Counts, baseline: &Counts) -> Vec<String> {
    current
        .iter()
        .filter_map(|((path, category), count)| {
            let previous = baseline
                .get(&(path.clone(), category.clone()))
                .copied()
                .unwrap_or(0);
            (guarded(category) && *count > previous)
                .then(|| format!("{path}: {category} increased from {previous} to {count}"))
        })
        .collect()
}

fn snapshot(paths: &[String]) -> Result<String, String> {
    let mut output = String::from("path\tkind\tlines\tfingerprint\n");
    for path in paths {
        let Some(kind) = text_kind(path) else {
            continue;
        };
        let bytes = fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        let Ok(source) = std::str::from_utf8(&bytes) else {
            continue;
        };
        if source.contains('\0') {
            continue;
        }
        let normalized = source.replace("\r\n", "\n");
        output.push_str(&format!(
            "{path}\t{kind}\t{}\t{:016x}\n",
            source.lines().count(),
            fingerprint(normalized.as_bytes())
        ));
    }
    Ok(output)
}

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let paths = tracked_files()?;
    match args.first().map(String::as_str) {
        Some("scan") => {
            scan(&paths, args.get(1).map(String::as_str), true, false)?;
        }
        Some("summary") => {
            let counts = scan(&paths, None, false, true)?;
            let mut totals = BTreeMap::<String, usize>::new();
            for ((_, category), count) in counts {
                *totals.entry(category).or_default() += count;
            }
            for (category, count) in totals {
                println!("{category}\t{count}");
            }
        }
        Some("baseline") => {
            fs::write(BASELINE, baseline_text(&scan(&paths, None, false, true)?))
                .map_err(|e| e.to_string())?;
        }
        Some("snapshot") => {
            fs::write(SNAPSHOT, snapshot(&paths)?).map_err(|e| e.to_string())?;
        }
        Some("check") => {
            let failures = check_counts(&scan(&paths, None, false, true)?, &read_baseline()?);
            if !failures.is_empty() {
                return Err(format!(
                    "Review new source markers before updating the baseline:\n{}",
                    failures.join("\n")
                ));
            }
        }
        _ => return Err("Expected scan, summary, baseline, snapshot or check".into()),
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_review_markers_without_claiming_semantics() {
        assert!(markers("unsafe { call() }").contains(&"unsafe"));
        assert!(markers("#[ignore]").contains(&"ignored"));
        assert!(markers("todo!()").contains(&"unfinished"));
    }

    #[test]
    fn only_increases_in_guarded_categories_require_review() {
        let mut baseline = Counts::new();
        baseline.insert(("a.rs".into(), "unsafe".into()), 2);
        let mut current = Counts::new();
        current.insert(("a.rs".into(), "unsafe".into()), 3);
        current.insert(("a.rs".into(), "copy".into()), 90);
        assert_eq!(check_counts(&current, &baseline).len(), 1);
        current.insert(("a.rs".into(), "unsafe".into()), 1);
        assert!(check_counts(&current, &baseline).is_empty());
    }

    #[test]
    fn baseline_contains_only_guarded_markers() {
        let mut counts = Counts::new();
        counts.insert(("a.rs".into(), "unsafe".into()), 2);
        counts.insert(("a.rs".into(), "copy".into()), 7);
        assert_eq!(baseline_text(&counts), "source\tcategory\tcount\na.rs\tunsafe\t2\n");
    }

    #[test]
    fn fingerprints_and_file_kinds_are_stable() {
        assert_eq!(fingerprint(b"abc"), 0xe71fa2190541574b);
        assert_eq!(text_kind("crates/a/src/lib.rs"), Some("engine"));
        assert_eq!(text_kind("site/index.html"), Some("generated"));
    }
}
