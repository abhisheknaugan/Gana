use gana_core::{scene_io, CellCoord, HeightField, Scene, SceneObject, TerrainAsset, Transform};
use gana_runtime::WorldBundle;
use std::{
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn world_export_accepts_scene_bundles_and_terrain_cell_storage() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("gana-world-export-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let field = HeightField::flat(9, 9, 1., 0.).unwrap();
    let mesh = field.to_mesh().unwrap().content_id();
    let mut scene = Scene::default();
    scene
        .add_terrain_asset("Ground".into(), TerrainAsset { mesh, field })
        .unwrap();
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: Some(mesh),
        material: None,
        name: "Ground".into(),
        transform: Transform {
            position: [1., 0., 1.],
            ..Default::default()
        },
    });
    let input = root.join("scene-bundle");
    scene_io::save_bundle(&input, &scene).unwrap();
    let output = root.join("world");
    let run = || Command::new(env!("CARGO_BIN_EXE_gana_world_export"));
    let plan = run()
        .arg("plan")
        .arg(&input)
        .args(["10", "--terrain-bundles", "--json"])
        .output()
        .unwrap();
    assert!(
        plan.status.success(),
        "{}",
        String::from_utf8_lossy(&plan.stderr)
    );
    assert!(!output.exists());
    let report = json::parse(std::str::from_utf8(&plan.stdout).unwrap()).unwrap();
    assert_eq!(report["version"], 1);
    assert_eq!(report["cells"][0]["bundled"].as_bool(), Some(true));
    let over_budget = run()
        .arg("plan")
        .arg(&input)
        .args(["10", "--terrain-bundles", "--json", "--max-cell-bytes", "1"])
        .output()
        .unwrap();
    assert!(!over_budget.status.success());
    let budget_report = json::parse(std::str::from_utf8(&over_budget.stdout).unwrap()).unwrap();
    assert_eq!(
        budget_report["cells"][0]["within_budget"].as_bool(),
        Some(false)
    );
    assert!(!output.exists());
    let rejected = run()
        .arg(&input)
        .arg(&output)
        .args(["10", "--terrain-bundles", "--max-cell-bytes", "1"])
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(!output.exists());
    let result = run()
        .arg(&input)
        .arg(&output)
        .args([
            "10",
            "--terrain-bundles",
            "--max-cell-bytes",
            &report["cells"][0]["bytes"].as_u64().unwrap().to_string(),
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let world = WorldBundle::open(&output).unwrap();
    let cell = CellCoord { x: 0, z: 0 };
    assert_eq!(world.store.load(cell).unwrap().objects, scene.objects);
    assert!(output.join("cell_0_0.bundle").is_dir());
    let cell_bytes: u64 = std::fs::read_dir(output.join("cell_0_0.bundle"))
        .unwrap()
        .map(|entry| entry.unwrap().metadata().unwrap().len())
        .sum();
    assert_eq!(report["cells"][0]["bytes"].as_u64(), Some(cell_bytes));
    let total = cell_bytes
        + std::fs::metadata(output.join("global.gana")).unwrap().len()
        + std::fs::metadata(output.join("world.gana-catalog"))
            .unwrap()
            .len();
    assert_eq!(report["total_bytes"].as_u64(), Some(total));
    let inline_plan = run()
        .arg("plan")
        .arg(&input)
        .args(["10", "--json"])
        .output()
        .unwrap();
    assert!(inline_plan.status.success());
    let inline = json::parse(std::str::from_utf8(&inline_plan.stdout).unwrap()).unwrap();
    assert_eq!(inline["cells"][0]["bundled"].as_bool(), Some(false));
    assert_eq!(
        inline["cells"][0]["bytes"].as_usize(),
        Some(scene_io::encode(&scene).unwrap().len())
    );
    assert!(!run()
        .arg(&input)
        .arg(&output)
        .args(["10", "--terrain-bundles"])
        .output()
        .unwrap()
        .status
        .success());
    assert!(!run()
        .arg(&input)
        .arg(root.join("invalid"))
        .arg("NaN")
        .output()
        .unwrap()
        .status
        .success());
    assert!(!root.join("invalid").exists());
    let audit = || Command::new(env!("CARGO_BIN_EXE_gana_world_audit"));
    let checked = audit()
        .arg(&output)
        .args(["--json", "--shared-resources"])
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    let checked = json::parse(std::str::from_utf8(&checked.stdout).unwrap()).unwrap();
    assert_eq!(checked["cell_count"], 1);
    assert_eq!(checked["failures"], 0);
    let limited = audit()
        .arg(&output)
        .args(["--json", "--max-cell-bytes", "1"])
        .output()
        .unwrap();
    assert_eq!(limited.status.code(), Some(1));
    let limited = json::parse(std::str::from_utf8(&limited.stdout).unwrap()).unwrap();
    assert_eq!(limited["failures"], 1);
    let route = root.join("route.json");
    let route_text = r#"{"load_distance":5,"unload_distance":10,"max_resident":2,"max_in_flight":1,"timeout_ms":5000,"check_snapshot":true,"stops":[{"observer":[1,1],"required_cells":[[0,0]],"required_objects":["1"]},{"observer":[1000,1000]}]}"#;
    std::fs::write(&route, route_text).unwrap();
    let traverse = || Command::new(env!("CARGO_BIN_EXE_gana_world_traverse"));
    let traversal = traverse().arg(&output).arg(&route).output().unwrap();
    assert!(
        traversal.status.success(),
        "{}",
        String::from_utf8_lossy(&traversal.stderr)
    );
    let traversal = json::parse(std::str::from_utf8(&traversal.stdout).unwrap()).unwrap();
    assert_eq!(traversal["valid"].as_bool(), Some(true));
    assert_eq!(traversal["loaded"], 1);
    assert_eq!(traversal["unloaded"], 1);
    assert_eq!(traversal["stops"][0]["load_samples"], 1);
    assert_eq!(traversal["stops"][0]["slowest_load"]["cell"][0], 0);
    assert_eq!(traversal["cell_load_budget_passed"].as_bool(), Some(true));
    assert_eq!(traversal["cell_reloads"], 0);
    let revisit = route_text
        .replace(
            "{\"observer\":[1000,1000]}",
            "{\"observer\":[1000,1000]},{\"observer\":[1,1]}",
        )
        .replace(
            "\"timeout_ms\":5000",
            "\"timeout_ms\":5000,\"max_cell_reloads\":0",
        );
    std::fs::write(&route, revisit).unwrap();
    let reloaded = traverse().arg(&output).arg(&route).output().unwrap();
    assert_eq!(reloaded.status.code(), Some(1));
    let reloaded = json::parse(std::str::from_utf8(&reloaded.stdout).unwrap()).unwrap();
    assert_eq!(reloaded["cell_reloads"], 1);
    assert_eq!(reloaded["stops"][2]["reloaded_cells"], 1);
    assert_eq!(reloaded["stops"][2]["reload_counts"][0]["count"], 1);
    assert_eq!(reloaded["stops"][2]["reload_counts"][0]["cell"][0], 0);
    assert_eq!(reloaded["reload_budget_passed"].as_bool(), Some(false));
    assert_eq!(
        traversal["stops"][0]["snapshot_checked"].as_bool(),
        Some(true)
    );
    let memory_route = route_text.replace(
        "\"timeout_ms\":5000",
        "\"timeout_ms\":5000,\"max_peak_serialized_bytes\":1,\"max_peak_estimated_bytes\":1",
    );
    std::fs::write(&route, memory_route).unwrap();
    let over_memory = traverse().arg(&output).arg(&route).output().unwrap();
    assert_eq!(over_memory.status.code(), Some(1));
    let over_memory = json::parse(std::str::from_utf8(&over_memory.stdout).unwrap()).unwrap();
    assert_eq!(over_memory["memory_budget_passed"].as_bool(), Some(false));
    assert!(over_memory["memory_violations"].len() >= 2);
    assert_eq!(over_memory["memory_violations"][0]["kind"], "serialized");
    assert_eq!(over_memory["memory_violations"][0]["stop_index"], 0);
    let invalid_memory = route_text.replace(
        "\"timeout_ms\":5000",
        "\"timeout_ms\":5000,\"max_peak_estimated_bytes\":0",
    );
    let load_route = route_text.replace(
        "\"timeout_ms\":5000",
        "\"timeout_ms\":5000,\"max_cell_load_ms\":0.001",
    );
    std::fs::write(&route, load_route).unwrap();
    let over_load = traverse().arg(&output).arg(&route).output().unwrap();
    let load_status = over_load.status.code();
    let over_load = json::parse(std::str::from_utf8(&over_load.stdout).unwrap()).unwrap();
    let latency = over_load["stops"][0]["slowest_load"]["latency_ms"]
        .as_f64()
        .unwrap();
    assert!(latency > 0.);
    assert_eq!(
        over_load["cell_load_budget_passed"].as_bool(),
        Some(latency <= 0.001)
    );
    assert_eq!(load_status, Some(if latency > 0.001 { 1 } else { 0 }));
    std::fs::write(
        &route,
        route_text.replace(
            "\"timeout_ms\":5000",
            "\"timeout_ms\":5000,\"max_cell_load_ms\":0",
        ),
    )
    .unwrap();
    assert_eq!(
        traverse()
            .arg(&output)
            .arg(&route)
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
    std::fs::write(&route, invalid_memory).unwrap();
    assert_eq!(
        traverse()
            .arg(&output)
            .arg(&route)
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
    let moving_route = route_text.replace(
        "\"timeout_ms\":5000",
        "\"timeout_ms\":5000,\"motion_samples\":2,\"motion_interval_ms\":1",
    );
    std::fs::write(&route, &moving_route).unwrap();
    let moving = traverse().arg(&output).arg(&route).output().unwrap();
    assert!(
        moving.status.success(),
        "{}",
        String::from_utf8_lossy(&moving.stderr)
    );
    let moving = json::parse(std::str::from_utf8(&moving.stdout).unwrap()).unwrap();
    assert_eq!(moving["unloaded"], 1);
    let time_route = moving_route.replace(
        "\"motion_interval_ms\":1",
        "\"motion_interval_ms\":10,\"max_stop_elapsed_ms\":0.001",
    );
    std::fs::write(&route, time_route).unwrap();
    let over_time = traverse().arg(&output).arg(&route).output().unwrap();
    assert_eq!(over_time.status.code(), Some(1));
    let over_time = json::parse(std::str::from_utf8(&over_time.stdout).unwrap()).unwrap();
    assert_eq!(over_time["time_budget_passed"].as_bool(), Some(false));
    assert!(over_time["time_violations"]
        .members()
        .any(|v| v["stop_index"].as_usize() == Some(1)));
    std::fs::write(
        &route,
        moving_route.replace("\"motion_samples\":2", "\"motion_samples\":1001"),
    )
    .unwrap();
    let invalid_motion = traverse().arg(&output).arg(&route).output().unwrap();
    assert_eq!(invalid_motion.status.code(), Some(2));
    let strict_route = route_text.replace(
        "\"timeout_ms\":5000",
        "\"timeout_ms\":5000,\"max_load_p95_ms\":0.000000001",
    );
    std::fs::write(&route, strict_route).unwrap();
    let strict = traverse().arg(&output).arg(&route).output().unwrap();
    assert_eq!(strict.status.code(), Some(1));
    let strict = json::parse(std::str::from_utf8(&strict.stdout).unwrap()).unwrap();
    assert_eq!(strict["latency_budget_passed"].as_bool(), Some(false));
    std::fs::write(&route, route_text.replace("[1,1]", "[1000,1000]")).unwrap();
    let missing = traverse().arg(&output).arg(&route).output().unwrap();
    assert_eq!(missing.status.code(), Some(1));
    let missing = json::parse(std::str::from_utf8(&missing.stdout).unwrap()).unwrap();
    assert_eq!(missing["stops"][0]["missing_cells"].len(), 1);
    assert_eq!(missing["stops"][0]["missing_objects"][0], "1");
    std::fs::write(&route, route_text.replace("[[0,0]]", "[[99,99]]")).unwrap();
    let unknown = traverse().arg(&output).arg(&route).output().unwrap();
    assert_eq!(unknown.status.code(), Some(2));
    std::fs::write(&route, route_text.replace("5000", "60001")).unwrap();
    let invalid_timeout = traverse().arg(&output).arg(&route).output().unwrap();
    assert_eq!(invalid_timeout.status.code(), Some(2));
    std::fs::write(output.join("cell_0_0.bundle/scene.gana-scene"), "invalid").unwrap();
    let broken = audit().arg(&output).arg("--json").output().unwrap();
    assert_eq!(broken.status.code(), Some(1));
    let broken = json::parse(std::str::from_utf8(&broken.stdout).unwrap()).unwrap();
    assert_eq!(broken["cells"][0]["errors"].len(), 1);
    assert_eq!(
        std::fs::read_to_string(output.join("cell_0_0.bundle/scene.gana-scene")).unwrap(),
        "invalid"
    );
    std::fs::remove_dir_all(root).unwrap();
}
