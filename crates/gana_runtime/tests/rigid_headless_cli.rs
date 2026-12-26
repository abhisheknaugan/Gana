use gana_core::{scene_io, BoxBody, BoxCollider, Scene, SceneObject, Transform};
use std::{
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0.join("scene.gana"));
        let _ = std::fs::remove_file(self.0.join("bundle").join("scene.gana-scene"));
        let _ = std::fs::remove_dir(self.0.join("bundle"));
        let _ = std::fs::remove_dir(&self.0);
    }
}

#[test]
fn rigid_cli_loads_scene_and_verifies_repeat() {
    let mut scene = Scene::default();
    for (id, y, half, body) in [
        (1, 2., [0.5; 3], Some(BoxBody::default())),
        (2, -0.5, [5., 0.5, 5.], None),
    ] {
        scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: None,
            material: None,
            name: id.to_string(),
            transform: Transform {
                position: [0., y, 0.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: id,
            half_extents: half,
            trigger: false,
            body,
        });
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("rigid-cli-test-{}-{nonce}", std::process::id()));
    std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
    std::fs::create_dir(&dir).unwrap();
    let fixture = Fixture(dir);
    let path = fixture.0.join("scene.gana");
    std::fs::write(&path, scene_io::encode(&scene).unwrap()).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_gana_rigid_headless"))
        .arg(&path)
        .args([
            "120",
            "--sweeps",
            "--contact-events",
            "--verify-repeat",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report = json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
    assert!(report["peak_kinetic_energy"]["total"].as_f64().unwrap() > 0.);
    assert_eq!(
        report["peak_kinetic_energy"]["highest_body"]["id"].as_u64(),
        Some(1)
    );
    assert_eq!(report["kinetic_energy_budget_passed"].as_bool(), Some(true));
    let over_budget = Command::new(env!("CARGO_BIN_EXE_gana_rigid_headless"))
        .arg(&path)
        .args(["120", "--max-kinetic-energy", "0", "--json"])
        .output()
        .unwrap();
    assert!(!over_budget.status.success());
    let failed_report = json::parse(std::str::from_utf8(&over_budget.stdout).unwrap()).unwrap();
    assert_eq!(
        failed_report["kinetic_energy_budget_passed"].as_bool(),
        Some(false)
    );
    let invalid_energy = Command::new(env!("CARGO_BIN_EXE_gana_rigid_headless"))
        .arg(&path)
        .args(["--max-kinetic-energy", "NaN"])
        .output()
        .unwrap();
    assert!(!invalid_energy.status.success());
    let debug = Command::new(env!("CARGO_BIN_EXE_gana_rigid_headless"))
        .arg(&path)
        .args(["120", "--debug-contacts", "1", "--verify-repeat", "--json"])
        .output()
        .unwrap();
    assert!(
        debug.status.success(),
        "{}",
        String::from_utf8_lossy(&debug.stderr)
    );
    let debug = json::parse(std::str::from_utf8(&debug.stdout).unwrap()).unwrap();
    assert!(debug["debug_snapshot"]["contacts"].len() <= 1);
    assert!(debug["debug_snapshot"]["linear_energy"].is_number());
    let invalid_limit = Command::new(env!("CARGO_BIN_EXE_gana_rigid_headless"))
        .arg(&path)
        .args(["--debug-contacts", "0"])
        .output()
        .unwrap();
    assert!(!invalid_limit.status.success());
    assert_eq!(report["ticks"].as_u64(), Some(120));
    assert_eq!(report["repeat_verified"].as_bool(), Some(true));
    assert_eq!(report["dynamic_bodies"].as_u64(), Some(1));
    assert_eq!(report["contact_events"].as_bool(), Some(true));
    assert!(report["contacts_began"].as_u64().unwrap() > 0);
    assert!(report["changed_pose_updates"].as_u64().unwrap() > 0);
    let bundle = fixture.0.join("bundle");
    scene_io::save_bundle(&bundle, &scene).unwrap();
    let bundled = Command::new(env!("CARGO_BIN_EXE_gana_rigid_headless"))
        .arg(&bundle)
        .args([
            "120",
            "--sweeps",
            "--contact-events",
            "--verify-repeat",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        bundled.status.success(),
        "{}",
        String::from_utf8_lossy(&bundled.stderr)
    );
    let bundled_report = json::parse(std::str::from_utf8(&bundled.stdout).unwrap()).unwrap();
    assert_eq!(report, bundled_report);
    let fingerprint = report["fingerprint"].as_str().unwrap();
    let verified = Command::new(env!("CARGO_BIN_EXE_gana_rigid_headless"))
        .arg(&path)
        .args([
            "120",
            "--sweeps",
            "--contact-events",
            "--expect-fingerprint",
            fingerprint,
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        verified.status.success(),
        "{}",
        String::from_utf8_lossy(&verified.stderr)
    );
    let verified_report = json::parse(std::str::from_utf8(&verified.stdout).unwrap()).unwrap();
    assert_eq!(
        verified_report["fingerprint_verified"].as_bool(),
        Some(true)
    );
    let mismatch = Command::new(env!("CARGO_BIN_EXE_gana_rigid_headless"))
        .arg(&path)
        .args([
            "120",
            "--sweeps",
            "--contact-events",
            "--expect-fingerprint",
            "0000000000000000",
        ])
        .output()
        .unwrap();
    assert!(!mismatch.status.success());
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("fingerprint mismatch"));
    let invalid = Command::new(env!("CARGO_BIN_EXE_gana_rigid_headless"))
        .arg(&path)
        .args(["--sweeps", "--sweeps"])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
}
