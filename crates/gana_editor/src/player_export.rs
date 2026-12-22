//! Export a playable scene beside a copy of the Windows player executable.
use gana_core::{scene_io, Scene};
use std::path::{Path, PathBuf};

/// Create a new game folder. Existing folders are never overwritten.
pub fn export(
    parent: &Path,
    executable: &Path,
    scene: &Scene,
    hlod: &[gana_runtime::HlodGroup],
) -> Result<PathBuf, String> {
    if let Some(text) = &scene.localization_catalog {
        gana_runtime::LocalizationCatalog::decode(text)?;
    }
    if let Some(text) = &scene.cinematic_timeline {
        gana_runtime::CinematicTimeline::decode(text)?;
    }
    let data = scene_io::encode(scene)?;
    let hlod_data = if hlod.is_empty() {
        None
    } else {
        Some(gana_runtime::HlodTree::encode(scene, hlod)?)
    };
    if !executable.is_file() {
        return Err("Player executable is missing".into());
    }
    let root = parent.join("Gana Game");
    std::fs::create_dir(&root).map_err(|e| format!("Cannot create game folder: {e}"))?;
    let bin = root.join("bin");
    let assets = root.join("assets");
    let player = bin.join("gana_player.exe");
    let level = assets.join("main.gana-scene");
    let hlod_path = assets.join("main.gana-hlod");
    let result = (|| -> Result<(), String> {
        std::fs::create_dir(&bin).map_err(|e| e.to_string())?;
        std::fs::create_dir(&assets).map_err(|e| e.to_string())?;
        std::fs::copy(executable, &player).map_err(|e| e.to_string())?;
        scene_io::save_text(&level, &data)?;
        if let Some(text) = &hlod_data {
            scene_io::save_text(&hlod_path, text)?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&level);
        let _ = std::fs::remove_file(&hlod_path);
        let _ = std::fs::remove_file(&player);
        let _ = std::fs::remove_dir(&assets);
        let _ = std::fs::remove_dir(&bin);
        let _ = std::fs::remove_dir(&root);
        return Err(error);
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_player_and_scene_without_overwriting() {
        let root = std::env::temp_dir().join(format!("gana-export-test-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let exe = root.join("editor.exe");
        std::fs::write(&exe, b"test executable").unwrap();
        let game = export(&root, &exe, &Scene::default(), &[]).unwrap();
        assert!(game.join("bin/gana_player.exe").is_file());
        let data = std::fs::read_to_string(game.join("assets/main.gana-scene")).unwrap();
        assert_eq!(scene_io::decode(&data).unwrap(), Scene::default());
        assert!(export(&root, &exe, &Scene::default(), &[]).is_err());
        std::fs::remove_file(game.join("assets/main.gana-scene")).unwrap();
        std::fs::remove_file(game.join("bin/gana_player.exe")).unwrap();
        std::fs::remove_dir(game.join("assets")).unwrap();
        std::fs::remove_dir(game.join("bin")).unwrap();
        std::fs::remove_dir(game).unwrap();
        std::fs::remove_file(exe).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn exported_scene_localizes_ui_in_play() {
        use gana_runtime::{LocalizationCatalog, PluralForm, UiContent, UiDocument, UiNode};
        let root =
            std::env::temp_dir().join(format!("gana-localization-export-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let exe = root.join("editor.exe");
        std::fs::write(&exe, b"test").unwrap();
        let invalid = Scene {
            localization_catalog: Some("gana-localization 1\n".into()),
            ..Default::default()
        };
        assert!(export(&root, &exe, &invalid, &[]).is_err());
        assert!(!root.join("Gana Game").exists());
        let mut catalog = LocalizationCatalog::new("en").unwrap();
        catalog
            .insert("fr", "start", PluralForm::Other, "Jouer".into())
            .unwrap();
        let mut button = UiNode::panel(2, Some(1));
        button.content = UiContent::Button("Start".into());
        button.localization_key = Some("start".into());
        let ui = UiDocument {
            nodes: vec![UiNode::panel(1, None), button],
        };
        let scene = Scene {
            localization_catalog: Some(catalog.encode().unwrap()),
            visual_ui: Some(ui.encode().unwrap()),
            ..Default::default()
        };
        let game = export(&root, &exe, &scene, &[]).unwrap();
        let text = std::fs::read_to_string(game.join("assets/main.gana-scene")).unwrap();
        let restored = scene_io::decode(&text).unwrap();
        let mut play = gana_runtime::PlaySession::new(&restored, [0.; 3]).unwrap();
        play.set_locale("fr").unwrap();
        assert!(play
            .ui_mut()
            .unwrap()
            .layout(800., 600.)
            .unwrap()
            .iter()
            .any(|d| d.content == UiContent::Button("Jouer".into())));
        std::fs::remove_file(game.join("assets/main.gana-scene")).unwrap();
        std::fs::remove_file(game.join("bin/gana_player.exe")).unwrap();
        std::fs::remove_dir(game.join("assets")).unwrap();
        std::fs::remove_dir(game.join("bin")).unwrap();
        std::fs::remove_dir(game).unwrap();
        std::fs::remove_file(exe).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn exported_scene_cinematic_starts_from_graph() {
        use gana_runtime::{
            CameraInterpolation, CameraKey, CameraSequence, CinematicTimeline, ExecLink, ExecPort,
            Graph, GraphNode, NodeKind, TimelineEvent,
        };
        let root =
            std::env::temp_dir().join(format!("gana-cinematic-export-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let exe = root.join("editor.exe");
        std::fs::write(&exe, b"test").unwrap();
        let invalid = Scene {
            cinematic_timeline: Some("gana-cinematic 1\n".into()),
            ..Default::default()
        };
        assert!(export(&root, &exe, &invalid, &[]).is_err());
        assert!(!root.join("Gana Game").exists());
        let camera = CameraSequence::new(
            vec![CameraKey {
                time: 0.,
                position: [3., 2., 1.],
                rotation: Default::default(),
                vertical_fov: 65.,
            }],
            CameraInterpolation::Linear,
        )
        .unwrap();
        let timeline = CinematicTimeline::new(
            camera,
            vec![TimelineEvent {
                time: 0.,
                name: "opening".into(),
            }],
            1.,
        )
        .unwrap();
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::Start,
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::PlaySceneCinematic,
                },
            ],
            exec: vec![ExecLink {
                from: 1,
                port: ExecPort::Next,
                to: 2,
            }],
            data: vec![],
        };
        let scene = Scene {
            cinematic_timeline: Some(timeline.encode().unwrap()),
            visual_graph: Some(graph.encode().unwrap()),
            ..Default::default()
        };
        let game = export(&root, &exe, &scene, &[]).unwrap();
        let text = std::fs::read_to_string(game.join("assets/main.gana-scene")).unwrap();
        let restored = scene_io::decode(&text).unwrap();
        let mut play = gana_runtime::PlaySession::new(&restored, [0.; 3]).unwrap();
        assert_eq!(
            play.cinematic_pose().unwrap().unwrap().position,
            [3., 2., 1.]
        );
        play.advance(1. / 60.).unwrap();
        assert_eq!(play.drain_cinematic_events()[0].name, "opening");
        std::fs::remove_file(game.join("assets/main.gana-scene")).unwrap();
        std::fs::remove_file(game.join("bin/gana_player.exe")).unwrap();
        std::fs::remove_dir(game.join("assets")).unwrap();
        std::fs::remove_dir(game.join("bin")).unwrap();
        std::fs::remove_dir(game).unwrap();
        std::fs::remove_file(exe).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn exports_validated_hlod_sidecar_with_the_scene() {
        use gana_core::{Mesh, MeshAsset, SceneObject, Transform};
        let root = std::env::temp_dir().join(format!("gana-hlod-export-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let exe = root.join("editor.exe");
        std::fs::write(&exe, b"test").unwrap();
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("Proxy".into(), mesh).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Root".into(),
            transform: Transform::default(),
        });
        let groups = [gana_runtime::HlodGroup {
            id: 1,
            parent: None,
            objects: vec![1],
            proxy_mesh: mesh,
            transform: Transform::default(),
            min_distance: 20.,
        }];
        let game = export(&root, &exe, &scene, &groups).unwrap();
        let text = std::fs::read_to_string(game.join("assets/main.gana-hlod")).unwrap();
        assert_eq!(
            gana_runtime::HlodTree::decode(&scene, &text).unwrap(),
            groups
        );
        std::fs::remove_file(game.join("assets/main.gana-hlod")).unwrap();
        std::fs::remove_file(game.join("assets/main.gana-scene")).unwrap();
        std::fs::remove_file(game.join("bin/gana_player.exe")).unwrap();
        std::fs::remove_dir(game.join("assets")).unwrap();
        std::fs::remove_dir(game.join("bin")).unwrap();
        std::fs::remove_dir(game).unwrap();
        std::fs::remove_file(exe).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
