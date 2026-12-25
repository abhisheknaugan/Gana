use gana_runtime::{NavBuildSettings, NavMesh};
use std::{
    collections::BTreeSet,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn navigation_area_cli_validates_before_writing_and_never_overwrites() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("gana-nav-areas-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let input = root.join("input.nav");
    let output = root.join("tagged.nav");
    let rejected = root.join("rejected.nav");
    let field = gana_core::HeightField::flat(4, 4, 1., 0.).unwrap();
    let mesh =
        NavMesh::from_heightfield(&field, NavBuildSettings::default(), &BTreeSet::new()).unwrap();
    mesh.save(&input).unwrap();
    let original = std::fs::read(&input).unwrap();
    let run = || Command::new(env!("CARGO_BIN_EXE_gana_nav_areas"));
    assert!(run()
        .arg("assign")
        .arg(&input)
        .arg(&output)
        .args(["2", "7", "3", "1"])
        .output()
        .unwrap()
        .status
        .success());
    let tagged = NavMesh::load(&output).unwrap();
    assert_eq!(tagged.polygon_area(2), Some(7));
    assert_eq!(tagged.polygon_area(3), Some(1));
    assert_eq!(std::fs::read(&input).unwrap(), original);
    let inspection = run().arg("inspect").arg(&output).output().unwrap();
    assert!(inspection.status.success());
    assert!(String::from_utf8(inspection.stdout)
        .unwrap()
        .contains("Polygon 2: area 7"));
    let saved = std::fs::read(&output).unwrap();
    assert!(!run()
        .arg("assign")
        .arg(&input)
        .arg(&output)
        .args(["1", "2"])
        .output()
        .unwrap()
        .status
        .success());
    assert_eq!(std::fs::read(&output).unwrap(), saved);
    assert!(!run()
        .arg("assign")
        .arg(&input)
        .arg(&rejected)
        .args(["1", "2", "1", "3"])
        .output()
        .unwrap()
        .status
        .success());
    assert!(!rejected.exists());
    std::fs::remove_dir_all(root).unwrap();
}
