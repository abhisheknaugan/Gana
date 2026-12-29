//! Export a playable scene beside a copy of the Windows player executable.
use gana_core::{scene_io, Scene};
use std::path::{Path, PathBuf};

/// Locate the independently built player beside the editor executable.
pub fn player_executable(editor: &Path) -> Result<PathBuf, String> {
    let path = editor
        .parent()
        .ok_or("Invalid editor location")?
        .join("gana_player.exe");
    if !path.is_file() {
        return Err(format!(
            "Standalone player missing at {}. Build gana_player alongside the editor.",
            path.display()
        ));
    }
    Ok(path)
}

fn package_smoke_scene() -> Result<Scene, String> {
    use gana_core::{BoxBody, BoxCollider, Material, Mesh, MeshAsset, SceneObject, Transform};
    use gana_runtime::{ExecLink, ExecPort, Graph, GraphNode, NodeKind};

    let graph = Graph {
        nodes: vec![
            GraphNode {
                id: 1,
                kind: NodeKind::Tick,
            },
            GraphNode {
                id: 2,
                kind: NodeKind::Emit(42),
            },
        ],
        exec: vec![ExecLink {
            from: 1,
            port: ExecPort::Next,
            to: 2,
        }],
        data: vec![],
    };
    let mut scene = Scene {
        visual_graph: Some(graph.encode()?),
        ..Scene::default()
    };
    for (id, y) in [(1, -0.5), (2, 2.)] {
        scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: None,
            material: None,
            name: format!("Package smoke {id}"),
            transform: Transform {
                position: [0., y, 0.],
                ..Default::default()
            },
        });
    }
    let mesh = Mesh::new(
        vec![[-1., -1., 0.], [1., -1., 0.], [0., 1., 0.]],
        vec![[0, 1, 2]],
    )?
    .with_materials(vec![Material::default()], vec![0])?;
    let asset = scene.add_asset(MeshAsset::new("Smoke triangle".into(), mesh)?)?;
    scene.objects.push(SceneObject {
        id: 3,
        parent: None,
        mesh: Some(asset),
        material: None,
        name: "Smoke triangle".into(),
        transform: Transform {
            position: [0., 3.6, 5.],
            ..Default::default()
        },
    });
    scene.objects.push(SceneObject {
        id: 4,
        parent: None,
        mesh: None,
        material: None,
        name: "Smoke emitter".into(),
        transform: Transform {
            position: [3., 3.6, 5.],
            ..Default::default()
        },
    });
    scene
        .particle_emitters
        .push(gana_core::SceneParticleEmitter {
            object: 4,
            seed: 42,
            autostart: true,
            settings: gana_core::ParticleSettings {
                rate: 120.,
                sprite: gana_core::ParticleSprite::Soft,
                ..Default::default()
            },
        });
    use gana_runtime::{UiContent, UiDocument, UiLength, UiNode};
    let mut root = UiNode::panel(1, None);
    root.color = [0.; 4];
    let mut button = UiNode::panel(2, Some(1));
    button.content = UiContent::Button(String::new());
    button.offset = [20., 20.];
    button.size = [UiLength::Pixels(80.); 2];
    button.color = [1., 0., 0., 1.];
    scene.visual_ui = Some(
        UiDocument {
            nodes: vec![root, button],
        }
        .encode()?,
    );
    scene.box_colliders = vec![
        BoxCollider {
            object: 1,
            half_extents: [5., 0.5, 5.],
            trigger: false,
            body: None,
        },
        BoxCollider {
            object: 2,
            half_extents: [0.25; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        },
    ];
    Ok(scene)
}

fn verify_package_smoke_scene(game: &Path) -> Result<(), String> {
    let path = game.join("assets/main.gana-scene");
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let scene = scene_io::decode(&text)?;
    if !scene.virtual_texture_bindings.is_empty() {
        gana_assets::resolve_virtual_texture_bindings(&scene, &game.join("assets"))?;
    }
    let report = gana_runtime::run_headless(&scene, 120)?;
    if report.graph_signals != 120 {
        return Err("Exported headless scene did not emit expected signals".into());
    }
    let mut play =
        gana_runtime::PlaySession::new_with_colliders(&scene, [4., 0., 4.], &scene.box_colliders)?;
    for _ in 0..120 {
        play.advance(1. / 60.)?;
    }
    let signals = play.drain_graph_signals();
    let body = play
        .scene()
        .objects
        .iter()
        .find(|object| object.id == 2)
        .ok_or("Exported smoke body is missing")?;
    if signals != vec![42; 120] || (body.transform.position[1] - 0.25).abs() > 0.01 {
        return Err("Exported smoke scene did not run as expected".into());
    }
    Ok(())
}

/// Export and launch the copied player against its packaged scene, then
/// validate that the player window rendered and exited successfully.
pub fn smoke_launch(executable: &Path) -> Result<(), String> {
    use std::{
        process::{Command, Stdio},
        thread,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let scratch = std::env::temp_dir().join(format!(
        "gana-player-package-smoke-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&scratch).map_err(|error| error.to_string())?;
    let result = (|| -> Result<(), String> {
        let mut scene = package_smoke_scene()?;
        let image = gana_core::Texture::new(64, 64, [220, 60, 20, 255].repeat(64 * 64))?;
        let source = scratch.join("source.png");
        std::fs::write(&source, gana_assets::encode_png_texture(&image))
            .map_err(|e| e.to_string())?;
        gana_assets::build_virtual_texture(
            &source,
            &scratch.join("virtual"),
            32,
            gana_core::TextureUsage::Color,
        )?;
        scene.set_virtual_texture_binding(gana_core::VirtualTextureBinding {
            mesh: scene.assets[0].id,
            material: 0,
            channel: gana_core::MaterialTextureChannel::BaseColor,
            manifest: "virtual/pages.gvt".into(),
        })?;
        let game = export_with_resources(&scratch, executable, &scene, &[], None, &[&scratch])?;
        verify_package_smoke_scene(&game)?;
        let player = game.join("bin").join("gana_player.exe");
        let mut child = Command::new(&player)
            .arg("--smoke-test")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("Could not start exported player: {error}"))?;
        let deadline = Instant::now() + Duration::from_secs(45);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(
                        "Exported player did not finish its smoke test within 45 seconds".into(),
                    );
                }
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("Could not monitor exported player: {error}"));
                }
            }
        }
        let output = child
            .wait_with_output()
            .map_err(|error| format!("Could not collect exported player output: {error}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        println!("{stdout}");
        if !output.status.success() {
            return Err(format!(
                "Exported player exited with {}: {}",
                output.status,
                stderr.trim()
            ));
        }
        if !stdout.contains("Player viewport smoke test --") || !stdout.contains("error 0") {
            return Err(format!(
                "Exported player exited without a clean viewport smoke result: {}{}",
                stdout.trim(),
                stderr.trim()
            ));
        }
        if !stdout.contains("Player shadow cache reuse verified") {
            return Err("Exported player did not verify shadow cache reuse".into());
        }
        if !stdout.contains("Player virtual texture streaming verified") {
            return Err("Exported player did not verify virtual texture streaming".into());
        }
        // Capture a second run to files so the profile cannot fill a pipe while
        // the process is being monitored. The package uses the same checked asset.
        let csv_path = scratch.join("virtual-profile.csv");
        let log_path = scratch.join("virtual-profile.log");
        let mut capture = Command::new(&player)
            .args(["--profile-frames", "60"])
            .stdout(std::fs::File::create(&csv_path).map_err(|e| e.to_string())?)
            .stderr(std::fs::File::create(&log_path).map_err(|e| e.to_string())?)
            .spawn()
            .map_err(|e| format!("Could not profile exported player: {e}"))?;
        let deadline = Instant::now() + Duration::from_secs(45);
        let status = loop {
            match capture.try_wait().map_err(|e| e.to_string())? {
                Some(status) => break status,
                None if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
                None => {
                    let _ = capture.kill();
                    let _ = capture.wait();
                    return Err("Exported player profile timed out".into());
                }
            }
        };
        if !status.success() {
            return Err(format!(
                "Exported player profile failed: {}",
                std::fs::read_to_string(&log_path).unwrap_or_default()
            ));
        }
        let csv = std::fs::read_to_string(&csv_path).map_err(|e| e.to_string())?;
        let mut lines = csv.lines();
        let header = lines
            .find(|line| line.starts_with("frame,cpu_render_ns,"))
            .ok_or("Player profile is missing its CSV header")?;
        let columns: Vec<_> = header.split(',').collect();
        let column = |name| {
            columns
                .iter()
                .position(|value| *value == name)
                .ok_or_else(|| format!("Player profile is missing {name}"))
        };
        let cpu = column("virtual_prepare_ns")?;
        let uploaded = column("virtual_uploaded")?;
        let bytes = column("virtual_table_bytes")?;
        let atlas = column("virtual_atlas_payload")?;
        let rows: Vec<Vec<_>> = lines.map(|line| line.split(',').collect()).collect();
        let positive = |index: usize| {
            rows.iter().any(|row| {
                row.get(index)
                    .and_then(|value| value.parse::<u64>().ok())
                    .is_some_and(|value| value > 0)
            })
        };
        if rows.len() != 60
            || !positive(cpu)
            || !positive(uploaded)
            || !positive(bytes)
            || !positive(atlas)
        {
            return Err("Player profile did not report virtual texture work".into());
        }
        println!("Exported player virtual texture profile verified (60 frames)");
        Ok(())
    })();
    let cleanup = std::fs::remove_dir_all(&scratch).map_err(|error| error.to_string());
    result?;
    cleanup.map_err(|error| format!("Could not remove player smoke folder: {error}"))?;
    Ok(())
}

/// Create a new game folder. Existing folders are never overwritten.
pub fn export(
    parent: &Path,
    executable: &Path,
    scene: &Scene,
    hlod: &[gana_runtime::HlodGroup],
) -> Result<PathBuf, String> {
    export_with_behaviors(parent, executable, scene, hlod, None)
}

/// Export an optional validated behavior bundle beside the scene.
pub fn export_with_behaviors(
    parent: &Path,
    executable: &Path,
    scene: &Scene,
    hlod: &[gana_runtime::HlodGroup],
    behaviors: Option<&gana_runtime::SceneBehaviorBundle>,
) -> Result<PathBuf, String> {
    export_with_resources(parent, executable, scene, hlod, behaviors, &[])
}

/// Export checked virtual products alongside the standalone scene.
pub fn export_with_resources(
    parent: &Path,
    executable: &Path,
    scene: &Scene,
    hlod: &[gana_runtime::HlodGroup],
    behaviors: Option<&gana_runtime::SceneBehaviorBundle>,
    source_roots: &[&Path],
) -> Result<PathBuf, String> {
    let behavior_data = behaviors
        .map(|bundle| {
            bundle.validate(scene)?;
            bundle.encode()
        })
        .transpose()?;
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
    let behavior_path = assets.join("main.gana-ai");
    let result = (|| -> Result<(), String> {
        std::fs::create_dir(&bin).map_err(|e| e.to_string())?;
        std::fs::create_dir(&assets).map_err(|e| e.to_string())?;
        gana_assets::copy_scene_virtual_textures(scene, source_roots, &assets)?;
        gana_assets::copy_scene_audio_streams(scene, source_roots, &assets)?;
        std::fs::copy(executable, &player).map_err(|e| e.to_string())?;
        scene_io::save_text(&level, &data)?;
        if let Some(text) = &hlod_data {
            scene_io::save_text(&hlod_path, text)?;
        }
        if let Some(text) = &behavior_data {
            scene_io::save_text(&behavior_path, text)?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        if let (Ok(root), Ok(parent)) = (root.canonicalize(), parent.canonicalize()) {
            if root.parent() == Some(parent.as_path())
                && root.file_name().is_some_and(|n| n == "Gana Game")
            {
                let _ = std::fs::remove_dir_all(root);
            }
        }
        return Err(error);
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exported_vorbis_stream_survives_project_removal() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-export-vorbis-{}-{nonce}", std::process::id()));
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/audio-stream-test.ogg");
        let reference = gana_assets::stage_scene_audio_stream(&source, &project).unwrap();
        let mut scene = package_smoke_scene().unwrap();
        scene.audio_clips.push(gana_core::SceneAudioClip {
            id: 10,
            clip: gana_core::AudioClip::from_stream(reference.clone()).unwrap(),
        });
        scene.audio_emitters.push(gana_core::AudioEmitter {
            object: 1,
            clip: 10,
            ..Default::default()
        });
        let exe = root.join("player.exe");
        std::fs::write(&exe, b"test").unwrap();
        let game = export_with_resources(&root, &exe, &scene, &[], None, &[&project]).unwrap();
        std::fs::remove_dir_all(&project).unwrap();
        let restored = scene_io::load_scene(&game.join("assets/main.gana-scene")).unwrap();
        assert_eq!(restored.audio_clips, scene.audio_clips);
        let mut stream =
            gana_assets::open_scene_audio_stream(&reference, &[&game.join("assets")]).unwrap();
        use gana_core::PcmSource;
        let mut samples = [0.; 256];
        assert_eq!(stream.read_frames(400_000, &mut samples).unwrap(), 128);
        assert!(samples.iter().any(|v| v.abs() > 0.01));
        drop(stream);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn exported_stream_is_independent_of_project_source() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-export-stream-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let project = root.join("project");
        std::fs::create_dir(&project).unwrap();
        let source = root.join("input.wav");
        let mut wav = b"RIFF".to_vec();
        wav.extend(40u32.to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(8000u32.to_le_bytes());
        wav.extend(16000u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(4u32.to_le_bytes());
        wav.extend([0, 0, 0, 64]);
        std::fs::write(&source, wav).unwrap();
        let reference = gana_assets::stage_scene_audio_stream(&source, &project).unwrap();
        let mut scene = package_smoke_scene().unwrap();
        scene.audio_clips.push(gana_core::SceneAudioClip {
            id: 10,
            clip: gana_core::AudioClip::from_stream(reference.clone()).unwrap(),
        });
        scene.audio_emitters.push(gana_core::AudioEmitter {
            object: 1,
            clip: 10,
            ..Default::default()
        });
        let exe = root.join("player.exe");
        std::fs::write(&exe, b"test").unwrap();
        let game = export_with_resources(&root, &exe, &scene, &[], None, &[&project]);
        let game = game.unwrap();
        std::fs::remove_dir_all(&project).unwrap();
        std::fs::remove_file(&source).unwrap();
        let restored = scene_io::load_scene(&game.join("assets/main.gana-scene")).unwrap();
        assert_eq!(restored.audio_clips, scene.audio_clips);
        let mut stream =
            gana_assets::open_scene_audio_stream(&reference, &[&game.join("assets")]).unwrap();
        use gana_core::PcmSource;
        let mut samples = [0.; 2];
        stream.read_frames(0, &mut samples).unwrap();
        assert_eq!(samples, [0., 0.5]);
        drop(stream);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn export_copies_virtual_products_and_cleans_up_failed_exports() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "gana-export-virtual-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&root).unwrap();
        let exe = root.join("player.exe");
        std::fs::write(&exe, b"test").unwrap();
        let input = root.join("source.png");
        let image = gana_core::Texture::new(64, 64, [80, 40, 20, 255].repeat(64 * 64)).unwrap();
        std::fs::write(&input, gana_assets::encode_png_texture(&image)).unwrap();
        gana_assets::build_virtual_texture(
            &input,
            &root.join("product"),
            32,
            gana_core::TextureUsage::Color,
        )
        .unwrap();
        let mut scene = package_smoke_scene().unwrap();
        scene
            .set_virtual_texture_binding(gana_core::VirtualTextureBinding {
                mesh: scene.assets[0].id,
                material: 0,
                channel: gana_core::MaterialTextureChannel::BaseColor,
                manifest: "product/pages.gvt".into(),
            })
            .unwrap();
        assert!(export_with_resources(&root, &exe, &scene, &[], None, &[]).is_err());
        assert!(!root.join("Gana Game").exists());
        let game = export_with_resources(&root, &exe, &scene, &[], None, &[&root]).unwrap();
        std::fs::rename(root.join("product"), root.join("source-moved")).unwrap();
        verify_package_smoke_scene(&game).unwrap();
        let restored = scene_io::decode(
            &std::fs::read_to_string(game.join("assets/main.gana-scene")).unwrap(),
        )
        .unwrap();
        let products =
            gana_assets::resolve_virtual_texture_bindings(&restored, &game.join("assets")).unwrap();
        use gana_core::VirtualTextureSource;
        assert_eq!(
            products[0].source.read_page(0, 0, 0).unwrap().pixels()[..4],
            [80, 40, 20, 255]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn exported_smoke_fixture_runs_authored_gameplay() {
        let root =
            std::env::temp_dir().join(format!("gana-export-gameplay-test-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let exe = root.join("editor.exe");
        std::fs::write(&exe, b"test executable").unwrap();
        let game = export(&root, &exe, &package_smoke_scene().unwrap(), &[]).unwrap();
        verify_package_smoke_scene(&game).unwrap();
        let level = game.join("assets/main.gana-scene");
        std::fs::write(&level, b"invalid scene").unwrap();
        assert!(verify_package_smoke_scene(&game).is_err());
        for path in [&level, &game.join("bin/gana_player.exe"), &exe] {
            std::fs::remove_file(path).unwrap();
        }
        for path in [game.join("assets"), game.join("bin"), game, root] {
            std::fs::remove_dir(path).unwrap();
        }
    }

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

#[cfg(test)]
mod behavior_export_tests {
    use super::*;
    use gana_core::{SceneObject, Transform};
    use gana_runtime::{
        BehaviorDocument, BehaviorMachineDocument, BehaviorNode, MachineDocumentState,
        SceneBehaviorBundle,
    };

    #[test]
    fn behavior_export_validates_and_restores_sidecar() {
        let root =
            std::env::temp_dir().join(format!("gana-behavior-export-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let exe = root.join("editor.exe");
        std::fs::write(&exe, b"test").unwrap();
        let mut scene = Scene::default();
        let mut bundle = SceneBehaviorBundle::default();
        let machine = BehaviorMachineDocument::new(
            vec![MachineDocumentState {
                name: "idle".into(),
                behavior: BehaviorDocument::new(vec![BehaviorNode::Action("wait".into())]).unwrap(),
            }],
            vec![],
            0,
        )
        .unwrap();
        bundle.behaviors.set(7, machine).unwrap();
        assert!(export_with_behaviors(&root, &exe, &scene, &[], Some(&bundle)).is_err());
        assert!(!root.join("Gana Game").exists());
        scene.objects.push(SceneObject {
            id: 7,
            parent: None,
            mesh: None,
            material: None,
            name: "Actor".into(),
            transform: Transform::default(),
        });
        let game = export_with_behaviors(&root, &exe, &scene, &[], Some(&bundle)).unwrap();
        let assets = game.join("assets");
        let level = assets.join("main.gana-scene");
        let ai = assets.join("main.gana-ai");
        let player = game.join("bin/gana_player.exe");
        let restored = scene_io::decode(&std::fs::read_to_string(&level).unwrap()).unwrap();
        let loaded = SceneBehaviorBundle::load(&ai, &restored).unwrap();
        let mut play = gana_runtime::PlaySession::new(&restored, [0.; 3]).unwrap();
        play.attach_scene_behavior_bundle(&loaded, Default::default(), 16)
            .unwrap();
        play.advance(1. / 60.).unwrap();
        assert_eq!(
            play.scene_behaviors()
                .unwrap()
                .mailbox()
                .active_actions()
                .count(),
            1
        );
        for path in [&level, &ai, &player, &exe] {
            std::fs::remove_file(path).unwrap();
        }
        for path in [assets, game.join("bin"), game, root] {
            std::fs::remove_dir(path).unwrap();
        }
    }
}
