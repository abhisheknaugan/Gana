use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static REPORT_ID: AtomicU64 = AtomicU64::new(0);

/// Write an explicitly requested local crash report. Nothing is uploaded.
pub fn write_crash_report(
    root: &Path,
    build: &str,
    message: &str,
    backtrace: Option<&str>,
) -> Result<PathBuf, String> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs();
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let clean = |s: &str, limit: usize| {
        s.chars()
            .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
            .take(limit)
            .collect::<String>()
    };
    let mut report = format!(
        "Gana crash report\nTime: {timestamp}\nBuild: {}\nOS: {}\nArchitecture: {}\nMessage: {}\n",
        clean(build, 256),
        std::env::consts::OS,
        std::env::consts::ARCH,
        clean(message, 8192)
    );
    if let Some(trace) = backtrace {
        report.push_str("Backtrace:\n");
        report.push_str(&clean(trace, 65536));
    }
    for _ in 0..16 {
        let id = REPORT_ID.fetch_add(1, Ordering::Relaxed);
        let path = root.join(format!("crash-{timestamp}-{}-{id}.txt", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(report.as_bytes())
                    .map_err(|e| e.to_string())?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("Could not create a unique crash report".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn writes_local_report_without_control_characters() {
        let id = REPORT_ID.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("gana-crash-test-{}-{id}", std::process::id()));
        let path = write_crash_report(&root, "test", "failure\0text", None).unwrap();
        let data = fs::read_to_string(&path).unwrap();
        assert!(data.contains("failuretext") && !data.contains('\0'));
        fs::remove_file(path).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
