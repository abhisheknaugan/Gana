//! Exercise the exported fixture and its route checks as external commands.
use std::{
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("gana-reference-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn exported_reference_routes_enforce_budgets_and_protect_existing_output() {
    let scratch = Scratch::new();
    let world = scratch.0.join("world");
    let generate = || {
        Command::new(env!("CARGO_BIN_EXE_gana_reference_world"))
            .arg(&world)
            .args(["--tiles", "2", "--seed", "42"])
            .output()
            .unwrap()
    };
    let output = generate();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!generate().status.success());
    let verify = |route: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_gana_world_traverse"))
            .arg(&world)
            .arg(route)
            .output()
            .unwrap()
    };
    for profile in ["walk", "vehicle"] {
        let output = verify(&world.join(format!("route-{profile}.json")));
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report = json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
        assert_eq!(report["valid"].as_bool(), Some(true));
        assert_eq!(report["memory_budget_passed"].as_bool(), Some(true));
    }
    let text = std::fs::read_to_string(world.join("route-vehicle.json")).unwrap();
    let mut route = json::parse(&text).unwrap();
    route["max_peak_estimated_bytes"] = 1.into();
    let invalid = scratch.0.join("too-small.json");
    std::fs::write(&invalid, route.dump()).unwrap();
    let output = verify(&invalid);
    assert!(!output.status.success());
    let report = json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
    assert_eq!(report["memory_budget_passed"].as_bool(), Some(false));
}
