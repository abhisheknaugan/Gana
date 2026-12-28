use gana_assets::AssetRegistry;
use std::process::Command;

#[test]
fn dependency_snapshot_cli_builds_and_queries() {
    let dir = std::env::temp_dir().join(format!("gana-dependency-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let registry_path = dir.join("registry.gana-registry");
    let index = dir.join("snapshot.gana-dependencies");
    let mut registry = AssetRegistry::default();
    let texture = registry.register("textures/rock.png").unwrap();
    let model = registry.register("models/rock.gltf").unwrap();
    registry.set_dependencies(model, &[texture]).unwrap();
    registry.save(&registry_path).unwrap();
    let run = |args: &[&std::ffi::OsStr]| {
        Command::new(env!("CARGO_BIN_EXE_gana_dependency_index"))
            .args(args)
            .output()
            .unwrap()
    };
    assert!(run(&[
        "build".as_ref(),
        registry_path.as_os_str(),
        index.as_os_str()
    ])
    .status
    .success());
    let found = run(&[
        "find".as_ref(),
        index.as_os_str(),
        "TEXTURES/ROCK.PNG".as_ref(),
    ]);
    assert!(found.status.success());
    assert_eq!(
        String::from_utf8(found.stdout).unwrap().trim(),
        texture.value().to_string()
    );
    let affected = run(&[
        "affected".as_ref(),
        index.as_os_str(),
        texture.value().to_string().as_ref(),
    ]);
    assert!(affected.status.success());
    let output = String::from_utf8(affected.stdout).unwrap();
    assert!(output.contains("textures/rock.png") && output.contains("models/rock.gltf"));
    assert!(!run(&["source".as_ref(), index.as_os_str(), "0".as_ref()])
        .status
        .success());
    std::fs::remove_dir_all(dir).unwrap();
}
