//! Index named, single-line Rust limits for production review.
//! This syntactic inventory includes private and test declarations. It does not
//! identify inline limits or determine whether a constant constrains a workflow.
use std::fs;
use std::path::{Path, PathBuf};

fn sources(directory: &Path, paths: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).expect("read source directory") {
        let path = entry.expect("read source entry").path();
        if path.is_dir() {
            sources(&path, paths);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            paths.push(path);
        }
    }
}

fn declaration(raw: &str) -> Option<(&str, &str)> {
    let mut line = raw.trim_start();
    if let Some(rest) = line.strip_prefix("pub(") {
        line = rest.split_once(')')?.1.trim_start();
    } else if let Some(rest) = line.strip_prefix("pub ") {
        line = rest.trim_start();
    }
    let (name, rest) = line.strip_prefix("const ")?.split_once(':')?;
    let name = name.trim();
    if !name
        .chars()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        || !(name.starts_with("MAX_") || name.ends_with("_LIMIT") || name.ends_with("_BUDGET"))
    {
        return None;
    }
    let (_, expression) = rest.split_once('=')?;
    let (expression, _) = expression.split_once(';')?;
    let expression = expression.trim();
    if expression.is_empty() || expression.len() > 250 || expression.contains(['"', '\'']) {
        return None;
    }
    Some((name, expression))
}

fn inventory() -> String {
    let mut paths = Vec::new();
    for entry in fs::read_dir("crates").expect("read crates") {
        let src = entry.expect("read crate").path().join("src");
        if src.is_dir() {
            sources(&src, &mut paths);
        }
    }
    let mut rows = Vec::new();
    for path in paths {
        let display = path.to_string_lossy().replace('\\', "/");
        let source = fs::read_to_string(&path).expect("read Rust source");
        for line in source.lines() {
            if let Some((name, expression)) = declaration(line) {
                rows.push(format!("{display}\t{name}\t{expression}\n"));
            }
        }
    }
    rows.sort();
    format!("source\tsymbol\texpression\n{}", rows.concat())
}

fn main() {
    let content = inventory();
    let path = Path::new("docs/engine-limit-inventory.tsv");
    match std::env::args().nth(1).as_deref() {
        Some("write") => fs::write(path, content).expect("write inventory"),
        Some("check") => {
            if fs::read_to_string(path).ok().as_deref() != Some(content.as_str()) {
                eprintln!("Engine limit inventory is stale. Review and regenerate it.");
                std::process::exit(1);
            }
        }
        _ => {
            eprintln!("Expected write or check");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::declaration;

    #[test]
    fn extracts_limits_and_budgets() {
        assert_eq!(
            declaration("pub(crate) const MAX_BYTES: usize = 32 * 1024;"),
            Some(("MAX_BYTES", "32 * 1024"))
        );
        assert_eq!(
            declaration("const CACHE_BUDGET: usize = MAX_BYTES * 2;"),
            Some(("CACHE_BUDGET", "MAX_BYTES * 2"))
        );
    }

    #[test]
    fn ignores_strings_and_multiline_declarations() {
        assert_eq!(declaration("const MAX_TEXT: &str = \"text\";"), None);
        assert_eq!(declaration("const MAX_BYTES: usize ="), None);
        assert_eq!(declaration("const OTHER: usize = 10;"), None);
    }
}
