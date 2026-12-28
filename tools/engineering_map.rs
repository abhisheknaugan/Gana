use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;

fn read_rows(path: &str, width: usize) -> Result<Vec<Vec<String>>, String> {
    let data = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let mut lines = data.trim_start_matches('\u{feff}').lines();
    lines
        .next()
        .ok_or_else(|| format!("{path}: missing header"))?;
    lines
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
        .map(|(i, l)| {
            let fields: Vec<String> = l.split('\t').map(str::to_owned).collect();
            if fields.len() != width {
                return Err(format!("{path}:{}: expected {width} columns", i + 2));
            }
            Ok(fields)
        })
        .collect()
}

fn classify<'a>(path: &str, domains: &'a [Vec<String>]) -> &'a str {
    domains
        .iter()
        .find(|d| {
            d[2].split('|')
                .any(|p| !p.is_empty() && format!("/{path}").contains(p))
        })
        .map_or("review", |d| d[0].as_str())
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn evidence(path: &str) -> bool {
    let p = Path::new(path);
    path.starts_with("docs/engineering-evidence/")
        && !path.contains('\\')
        && p.components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
        && fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0)
}

fn tracked_sources() -> Result<Vec<String>, String> {
    let output = Command::new("git")
        .args(["ls-files", "-z", "--", "crates", "tools"])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err("git ls-files failed".into());
    }
    let paths = String::from_utf8(output.stdout).map_err(|e| e.to_string())?;
    let mut selected: Vec<String> = paths
        .split('\0')
        .filter(|p| {
            let path = Path::new(p);
            path.file_name().is_some_and(|n| n == "Cargo.toml")
                || path.extension().is_some_and(|e| {
                    ["rs", "glsl", "vert", "frag", "py", "ps1"]
                        .iter()
                        .any(|x| e == *x)
                })
        })
        .map(str::to_owned)
        .collect();
    selected.sort();
    Ok(selected)
}

fn output_file(path: &str, content: &str, check: bool) -> Result<(), String> {
    if check {
        let existing = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        if existing.replace("\r\n", "\n") != content {
            return Err(format!("{path} is out of date"));
        }
    } else {
        if let Some(parent) = Path::new(path).parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(path, content).map_err(|e| format!("{path}: {e}"))?;
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a != "--check") {
        return Err("usage: engineering_map [--check]".into());
    }
    let check = !args.is_empty();
    let domains = read_rows("docs/engineering-domains.tsv", 3)?;
    let contracts = read_rows("docs/engineering-contracts.tsv", 2)?;
    let goals = read_rows("docs/engineering-goals.tsv", 8)?;
    let mut ids = BTreeSet::new();
    for d in &domains {
        if !ids.insert(d[0].clone()) || d[2].is_empty() {
            return Err(format!("invalid domain {}", d[0]));
        }
    }
    let mut contract_map = BTreeMap::new();
    for c in contracts {
        if !ids.contains(&c[0])
            || c[1].is_empty()
            || contract_map.insert(c[0].clone(), c[1].clone()).is_some()
        {
            return Err(format!("invalid contract {}", c[0]));
        }
    }
    if contract_map.len() != ids.len() {
        return Err("each domain needs an integration contract".into());
    }
    let mut goal_ids = BTreeSet::new();
    let mut stages = [0usize; 4];
    for g in &goals {
        if !goal_ids.insert(g[0].clone()) || !ids.contains(&g[1]) {
            return Err(format!("invalid goal {}", g[0]));
        }
        let stage = match g[4].as_str() {
            "planned" => 0,
            "building" => 1,
            "integrating" => 2,
            "verified" => 3,
            _ => return Err(format!("{}: invalid status", g[0])),
        };
        stages[stage] += 1;
        for i in 0..3 {
            let value = &g[5 + i];
            if value != "-" && !evidence(value) {
                return Err(format!("{}: missing or invalid evidence {value}", g[0]));
            }
        }
        if stage >= 2 && (g[5] == "-" || g[6] == "-") {
            return Err(format!(
                "{}: integration requires build and integration evidence",
                g[0]
            ));
        }
        if stage == 3 && g[7] == "-" {
            return Err(format!(
                "{}: verification requires qualification evidence",
                g[0]
            ));
        }
        if stage == 0 && g[5..].iter().any(|v| v != "-") {
            return Err(format!("{}: planned goals cannot carry evidence", g[0]));
        }
    }
    let sources = tracked_sources()?;
    let findings = read_rows("docs/engineering-findings.tsv", 7)?;
    let mut finding_ids = BTreeSet::new();
    let mut finding_counts = [0usize; 3];
    for f in &findings {
        if !finding_ids.insert(f[0].clone())
            || !ids.contains(&f[1])
            || !sources.contains(&f[2])
            || !goal_ids.contains(&f[4])
        {
            return Err(format!("invalid finding {}", f[0]));
        }
        let stage = match f[5].as_str() {
            "open" => 0,
            "investigating" => 1,
            "resolved" => 2,
            _ => return Err(format!("{}: invalid finding status", f[0])),
        };
        finding_counts[stage] += 1;
        if (f[6] != "-" && !evidence(&f[6])) || (stage == 2 && f[6] == "-") {
            return Err(format!("{}: invalid finding evidence", f[0]));
        }
    }
    let mut source_map = String::from("path\tdomain\n");
    let mut counts = BTreeMap::<String, usize>::new();
    let mut review = 0;
    for path in &sources {
        let domain = classify(path, &domains);
        if domain == "review" {
            review += 1;
        }
        *counts.entry(domain.to_owned()).or_default() += 1;
        source_map.push_str(&format!("{path}\t{domain}\n"));
    }
    let limits = read_rows("docs/engine-limit-inventory.tsv", 3)?;
    let mut limit_map = String::from("source\tsymbol\texpression\tdomain\n");
    for row in &limits {
        limit_map.push_str(&format!(
            "{}\t{}\t{}\t{}\n",
            row[0],
            row[1],
            row[2],
            classify(&row[0], &domains)
        ));
    }
    let integration_count = goals.iter().filter(|g| g[6] != "-").count();
    let total = goals.len();
    let pct = if total == 0 {
        0.0
    } else {
        stages[3] as f64 * 100.0 / total as f64
    };
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="840" height="54" viewBox="0 0 840 54"><rect width="840" height="54" rx="7" fill="#20262e"/><text x="12" y="19" fill="#e6edf3" font-family="Arial,sans-serif" font-size="13">Engineering goals qualified</text><text x="828" y="19" text-anchor="end" fill="#e6edf3" font-family="Arial,sans-serif" font-size="13">{}/{} ({pct:.1}%)</text><rect x="12" y="30" width="816" height="12" rx="6" fill="#39424d"/><rect x="12" y="30" width="{:.1}" height="12" rx="6" fill="#35b77b"/></svg>
"##,
        stages[3],
        total,
        816.0 * pct / 100.0
    );
    let mut html = String::from(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Gana engineering goals</title>
<style>body{background:#11151b;color:#e6edf3;font:15px/1.5 system-ui,sans-serif;max-width:1120px;margin:auto;padding:24px}a{color:#83b9ff}h1,h2,h3{line-height:1.2}section{border-top:1px solid #303944;padding:16px 0}.muted{color:#a5afbb}.bar{height:10px;background:#303944;border-radius:6px;overflow:hidden}.fill{height:100%;background:#35b77b}.goal{display:grid;grid-template-columns:56px 1fr 90px;gap:10px;padding:10px 0;border-bottom:1px solid #242c35}.goal small{display:block;color:#a5afbb}.status{font-size:12px;color:#b9c4cf}code{color:#9dc9ff}@media(max-width:560px){body{padding:12px}.goal{grid-template-columns:44px 1fr}.status{grid-column:2}}</style></head><body>
<h1>Engineering goals</h1><p class="muted">Active engineering program. Qualification requires build, integration and acceptance evidence.</p>
"#,
    );
    html.push_str(&format!("<p><strong>{}/{total} qualified ({pct:.1}%)</strong></p><div class=\"bar\"><div class=\"fill\" style=\"width:{pct:.1}%\"></div></div><p class=\"muted\">{} planned · {} building · {} integrating · {} verified</p>", stages[3], stages[0], stages[1], stages[2], stages[3]));
    html.push_str(&format!("<p class=\"muted\">{integration_count}/{total} goals have integration evidence. Integration begins during construction.</p>"));
    html.push_str(&format!("<p class=\"muted\">{} tracked source files · {} inventoried constants · {review} source files awaiting classification. Classification is a navigation aid.</p>", sources.len(), limits.len()));
    html.push_str(&format!(
        "<section><h2>Finding review</h2><p>{} open · {} investigating · {} resolved</p>",
        finding_counts[0], finding_counts[1], finding_counts[2]
    ));
    for f in &findings {
        html.push_str(&format!(
            "<p><code>{}</code> <strong>{}</strong><br>{}<br><small>{} · {}</small></p>",
            escape(&f[0]),
            escape(&f[5]),
            escape(&f[3]),
            escape(&f[2]),
            escape(&f[4])
        ));
    }
    html.push_str("</section>");
    for d in &domains {
        html.push_str(&format!(
            "<section><h2>{}</h2><p class=\"muted\">{}</p><p class=\"muted\">{} source files</p>",
            escape(&d[1]),
            escape(&contract_map[&d[0]]),
            counts.get(&d[0]).copied().unwrap_or(0)
        ));
        for g in goals.iter().filter(|g| g[1] == d[0]) {
            html.push_str(&format!("<div class=\"goal\"><code>{}</code><div><strong>{}</strong><small>{}</small></div><span class=\"status\">{}</span></div>", escape(&g[0]), escape(&g[2]), escape(&g[3]), escape(&g[4])));
        }
        html.push_str("</section>");
    }
    html.push_str("<p class=\"muted\">Generated from the engineering registers in the repository. Historical V1 progress remains available separately. See the engineering reform and integration contracts in the repository.</p></body></html>\n");
    output_file("docs/engineering-source-map.tsv", &source_map, check)?;
    output_file("docs/engineering-limit-map.tsv", &limit_map, check)?;
    output_file("docs/engineering-status.svg", &svg, check)?;
    output_file("site/engineering.html", &html, check)?;
    println!(
        "{total} goals, {} verified, {} sources, {review} unclassified, {} constants",
        stages[3],
        sources.len(),
        limits.len()
    );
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
    fn first_matching_domain_wins() {
        let domains = vec![
            vec!["first".into(), "First".into(), "/mesh".into()],
            vec!["second".into(), "Second".into(), "/mesh_io".into()],
        ];
        assert_eq!(classify("src/mesh_io.rs", &domains), "first");
        assert_eq!(classify("src/other.rs", &domains), "review");
    }
    #[test]
    fn html_is_escaped() {
        assert_eq!(escape("<a & \"b\">"), "&lt;a &amp; &quot;b&quot;&gt;");
    }
    #[test]
    fn evidence_cannot_escape_register() {
        assert!(!evidence("docs/engineering-evidence/../architecture.md"));
        assert!(!evidence("C:/outside"));
    }
}
