use gana_core::{scene_io, Brush, BrushMode, Scene, TiledHeightmap};
use std::{
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn terrain_seams_cli_repairs_and_sculpts_without_overwriting_inputs() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("gana-seams-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let mut bytes = b"P5\n5 5\n255\n".to_vec();
    bytes.extend([0; 25]);
    let map = TiledHeightmap::decode(&bytes).unwrap();
    let mut scene = Scene::default();
    let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
    let brush = Brush {
        mode: BrushMode::Raise,
        radius: 1.,
        strength: 2.,
    };
    scene
        .sculpt_terrain_tiles(&ids[..1], [0., 0.], brush)
        .unwrap();
    let original = scene_io::encode(&scene).unwrap();
    let input = root.join("input.gana-scene");
    let repaired = root.join("repaired");
    let sculpted = root.join("sculpted");
    std::fs::write(&input, &original).unwrap();
    let run = || Command::new(env!("CARGO_BIN_EXE_gana_terrain_seams"));
    let groups = run().arg("groups").arg(&input).output().unwrap();
    assert!(groups.status.success());
    let groups = String::from_utf8(groups.stdout).unwrap();
    assert!(groups.contains("Connected groups: 1"));
    assert!(groups.contains("mismatched samples:"));
    assert!(!run()
        .arg("check")
        .arg(&input)
        .output()
        .unwrap()
        .status
        .success());
    let result = run()
        .arg("stitch")
        .arg(&input)
        .arg(&repaired)
        .arg("average")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(run()
        .arg("check")
        .arg(&repaired)
        .output()
        .unwrap()
        .status
        .success());
    let normals = root.join("normals.csv");
    let result = run()
        .arg("normals")
        .arg(&repaired)
        .arg(&normals)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let csv = std::fs::read_to_string(&normals).unwrap();
    assert_eq!(csv.lines().next(), Some("object_id,x,z,nx,ny,nz"));
    assert!(csv.lines().count() > 1);
    assert!(!run()
        .arg("normals")
        .arg(&repaired)
        .arg(&normals)
        .output()
        .unwrap()
        .status
        .success());
    assert_eq!(std::fs::read_to_string(&normals).unwrap(), csv);
    let rejected = root.join("invalid-normals.csv");
    assert!(!run()
        .arg("normals")
        .arg(&input)
        .arg(&rejected)
        .output()
        .unwrap()
        .status
        .success());
    assert!(!rejected.exists());
    let result = run()
        .arg("sculpt")
        .arg(&repaired)
        .arg(&sculpted)
        .args(["smooth", "0", "0", "2", "0.5"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let restored = scene_io::load_bundle(&sculpted).unwrap();
    assert_eq!(
        restored
            .inspect_terrain_seams(&ids)
            .unwrap()
            .mismatched_samples,
        0
    );
    let painted = root.join("painted");
    let result = run()
        .arg("paint")
        .arg(&sculpted)
        .arg(&painted)
        .args(["0", "0", "2", "1", "2"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(run()
        .arg("paint-check")
        .arg(&painted)
        .output()
        .unwrap()
        .status
        .success());
    assert_eq!(
        scene_io::load_bundle(&painted)
            .unwrap()
            .inspect_terrain_paint_seams(&ids)
            .unwrap()
            .mismatched_samples,
        0
    );
    let saved = scene_io::encode(&restored).unwrap();
    assert!(!run()
        .arg("stitch")
        .arg(&input)
        .arg(&sculpted)
        .arg("lowest")
        .output()
        .unwrap()
        .status
        .success());
    assert_eq!(
        scene_io::encode(&scene_io::load_bundle(&sculpted).unwrap()).unwrap(),
        saved
    );
    assert_eq!(std::fs::read_to_string(&input).unwrap(), original);
    std::fs::remove_dir_all(root).unwrap();
}
