use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static REPORT_ID: AtomicU64 = AtomicU64::new(0);
static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);

/// Install a process-wide panic hook that writes local reports and preserves
/// the previous hook. Call once during startup, outside a panic.
pub fn install_crash_report_hook(
    root: PathBuf,
    build: String,
    include_backtrace: bool,
) -> Result<(), String> {
    if root.as_os_str().is_empty() {
        return Err("Crash report directory is empty".into());
    }
    if std::thread::panicking() {
        return Err("Cannot install a crash hook while panicking".into());
    }
    if HOOK_INSTALLED.swap(true, Ordering::AcqRel) {
        return Err("Crash report hook is already installed".into());
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info.location().map_or_else(
            || "unknown location".to_owned(),
            |loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()),
        );
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("Non-string panic");
        let trace =
            include_backtrace.then(|| std::backtrace::Backtrace::force_capture().to_string());
        let _ = write_crash_report(
            &root,
            &build,
            &format!("{message} at {location}"),
            trace.as_deref(),
        );
        previous(info);
    }));
    Ok(())
}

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
    fn opt_in_hook_writes_report_in_child_process() {
        const CHILD: &str = "GANA_TEST_CRASH_HOOK_ROOT";
        if let Some(root) = std::env::var_os(CHILD) {
            install_crash_report_hook(PathBuf::from(root), "child-test".into(), false).unwrap();
            assert!(
                install_crash_report_hook(PathBuf::from("unused"), "test".into(), false).is_err()
            );
            let _ = std::panic::catch_unwind(|| panic!("test panic"));
            return;
        }
        let root = std::env::temp_dir().join(format!("gana-hook-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "crash_report::tests::opt_in_hook_writes_report_in_child_process",
            ])
            .env(CHILD, &root)
            .status()
            .unwrap();
        assert!(status.success());
        let reports: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(reports.len(), 1);
        let report = fs::read_to_string(&reports[0]).unwrap();
        assert!(report.contains("child-test") && report.contains("test panic"));
        fs::remove_file(&reports[0]).unwrap();
        fs::remove_dir(root).unwrap();
    }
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
