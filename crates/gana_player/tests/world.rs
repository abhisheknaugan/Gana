//! Standalone world loading, eviction and command-line validation.
use gana_core::{BoxCollider, Mesh, MeshAsset, PlayerStart, Scene, SceneObject, Transform};
use gana_player::world::{check_route, StreamedGame, WorldPreview};
use gana_runtime::WorldBundle;
use std::{
    path::PathBuf,
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

static SCRATCH_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[test]
fn reflection_probe_tracks_only_resident_cells_in_capture_range() {
    let probe = gana_core::SceneReflectionProbe {
        center: [0., 2., 100.],
        clip: [0.1, 50.],
        ..Default::default()
    };
    let mut scene = hlod_world_scene();
    scene.reflection_probe = Some(probe);
    let scratch = Scratch::scene(&scene, 100.);
    let mut preview = WorldPreview::open(&scratch.0).unwrap();
    let (required, resident) = preview.reflection_probe_residency(probe).unwrap();
    assert_eq!(required, 1);
    assert!(resident.is_empty());
    let initial = preview.residency_generation();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        preview.update([0., 100.]).unwrap();
        if !preview
            .reflection_probe_residency(probe)
            .unwrap()
            .1
            .is_empty()
        {
            break;
        }
        assert!(Instant::now() < deadline, "probe cell did not load");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(preview.residency_generation() > initial);
    loop {
        preview.update([600., 0.]).unwrap();
        if preview
            .reflection_probe_residency(probe)
            .unwrap()
            .1
            .is_empty()
        {
            break;
        }
        assert!(Instant::now() < deadline, "probe cell did not unload");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn hlod_world_scene() -> Scene {
    let mut scene = Scene {
        player_start: Some(PlayerStart {
            position: [0., 2., 0.],
            yaw: 0.,
            pitch: 0.,
        }),
        ..Default::default()
    };
    let mesh = Mesh::new(
        vec![[-2., -2., 0.], [2., -2., 0.], [0., 2., 0.]],
        vec![[0, 1, 2]],
    )
    .unwrap();
    let mesh = scene
        .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
        .unwrap();
    for (id, x) in [(1, 0.), (2, 3.)] {
        scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: format!("Static {id}"),
            transform: Transform {
                position: [x, 2., 100.],
                ..Default::default()
            },
        });
    }
    scene
}

fn hlod_hierarchy_scene() -> Scene {
    let mut scene = hlod_world_scene();
    let template = scene.objects[0].clone();
    for id in 3..=6 {
        let mut object = template.clone();
        object.id = id;
        object.name = format!("Static {id}");
        object.transform.position[0] = (id as f32 - 1.) * 4.;
        scene.objects.push(object);
    }
    scene
}

fn hlod_distant_scene() -> Scene {
    let mut scene = hlod_hierarchy_scene();
    for object in &mut scene.objects[2..] {
        object.transform.position[0] = if object.id % 2 == 0 { 3. } else { 0. };
        object.transform.position[2] = if object.id <= 4 { 700. } else { 1100. };
    }
    scene
}

fn hlod_cross_scene() -> Scene {
    let mut scene = hlod_distant_scene();
    for object in &mut scene.objects[2..] {
        object.transform.position[2] = if object.id <= 4 { 820. } else { 920. };
    }
    scene
}

#[test]
fn cross_cell_hlod_replaces_only_complete_validated_regions() {
    let scene = hlod_cross_scene();
    let scratch = Scratch::scene(&scene, 100.);
    let output = scratch.0.join("hlod");
    let world = WorldBundle::open(&scratch.0).unwrap();
    gana_runtime::WorldHlodBundle::bake(&world, &output, 30.).unwrap();
    let report = gana_runtime::WorldHlodCrossBundle::bake(&world, &output, 30., None).unwrap();
    assert_eq!((report.groups, report.cells), (1, 2));
    let (mut game, _, session) = StreamedGame::start(&scratch.0).unwrap();
    let worker = gana_player::streamed_hlod::StreamedHlodWorker::open(&output).unwrap();
    let wait = || {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(prepared) = worker.poll().unwrap() {
                break prepared;
            }
            assert!(Instant::now() < deadline, "cross-cell HLOD timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    worker
        .request_distant(&game, &session, [0., 2., 0.])
        .unwrap();
    let prepared = wait();
    assert_eq!(prepared.distant_objects.len(), 1);
    assert!(prepared.distant_objects[0]
        .name
        .starts_with("Distant region"));
    assert!(prepared.distant_errors.is_empty());
    assert!(session.scene().objects.iter().all(|o| o.id <= 2));
    let mut moved = scene.objects[2].transform.clone();
    moved.position[0] += 1.;
    let mut history = gana_runtime::WorldChangeHistory::new(8).unwrap();
    game.edit_world_transforms(
        &mut history,
        &[(gana_core::CellCoord { x: 0, z: 8 }, 3, moved)],
    )
    .unwrap();
    worker
        .request_distant(&game, &session, [0., 2., 0.])
        .unwrap();
    let prepared = wait();
    assert_eq!(prepared.distant_objects.len(), 1);
    assert!(prepared.distant_objects[0].name.starts_with("Distant cell"));
    assert!(game.undo_world_edit(&mut history).unwrap());
    worker
        .request_distant(&game, &session, [0., 2., 0.])
        .unwrap();
    assert!(wait().distant_objects[0].name.starts_with("Distant region"));
}

#[test]
fn cross_cell_hlod_falls_back_when_region_is_damaged_or_near() {
    let scratch = Scratch::scene(&hlod_cross_scene(), 100.);
    let output = scratch.0.join("hlod");
    let world = WorldBundle::open(&scratch.0).unwrap();
    gana_runtime::WorldHlodBundle::bake(&world, &output, 30.).unwrap();
    gana_runtime::WorldHlodCrossBundle::bake(&world, &output, 30., None).unwrap();
    let mut base = gana_runtime::WorldHlodBundle::open(&output).unwrap();
    let origin = gana_core::WorldOrigin::new(1., 1.).unwrap();
    let mut verified = std::collections::BTreeMap::new();
    for cell in [
        gana_core::CellCoord { x: 0, z: 8 },
        gana_core::CellCoord { x: 0, z: 9 },
    ] {
        let source = world.store.load(cell).unwrap();
        let (asset, group) = base.load_cell(cell, &source, origin).unwrap().unwrap();
        verified.insert(cell, (asset.id, group.transform));
    }
    let mut cross = gana_runtime::WorldHlodCrossBundle::open_optional(&output)
        .unwrap()
        .unwrap();
    assert!(cross
        .select(&verified, origin, [0., 2., 870.])
        .unwrap()
        .proxies
        .is_empty());
    assert_eq!(
        cross
            .select(&verified, origin, [0., 2., 0.])
            .unwrap()
            .proxies
            .len(),
        1
    );
    std::fs::write(output.join("cross/group_0_4.gana"), "invalid\n").unwrap();
    let (game, _, session) = StreamedGame::start(&scratch.0).unwrap();
    let worker = gana_player::streamed_hlod::StreamedHlodWorker::open(&output).unwrap();
    worker
        .request_distant(&game, &session, [0., 2., 0.])
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let prepared = loop {
        if let Some(prepared) = worker.poll().unwrap() {
            break prepared;
        }
        assert!(Instant::now() < deadline, "cross-cell HLOD timed out");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(prepared.distant_objects.len(), 2);
    assert_eq!(prepared.distant_errors.len(), 1);
}

#[test]
fn cross_cell_hlod_handles_negative_cells_and_rebased_origins() {
    let mut scene = hlod_cross_scene();
    for object in &mut scene.objects[2..] {
        object.transform.position[2] = if object.id <= 4 { -980. } else { -880. };
    }
    let scratch = Scratch::scene(&scene, 100.);
    let output = scratch.0.join("hlod");
    let world = WorldBundle::open(&scratch.0).unwrap();
    gana_runtime::WorldHlodBundle::bake(&world, &output, 30.).unwrap();
    let report = gana_runtime::WorldHlodCrossBundle::bake(&world, &output, 30., None).unwrap();
    assert_eq!((report.groups, report.cells), (1, 2));
    let mut base = gana_runtime::WorldHlodBundle::open(&output).unwrap();
    let mut origin = gana_core::WorldOrigin::new(1024., 2048.).unwrap();
    origin.rebase_exact([0., 0., -1024.]).unwrap();
    let mut verified = std::collections::BTreeMap::new();
    for z in [-10, -9] {
        let cell = gana_core::CellCoord { x: 0, z };
        let source = world.store.load(cell).unwrap();
        let (asset, group) = base.load_cell(cell, &source, origin).unwrap().unwrap();
        verified.insert(cell, (asset.id, group.transform));
    }
    let mut cross = gana_runtime::WorldHlodCrossBundle::open_optional(&output)
        .unwrap()
        .unwrap();
    let selected = cross
        .select(&verified, origin, [0., 2., 1024.])
        .unwrap()
        .proxies;
    assert_eq!(selected.len(), 1);
    let global = origin.to_world(selected[0].transform.position).unwrap();
    assert_eq!(global[2], -900.);
    verified.values_mut().next().unwrap().1.position[0] += 1.;
    assert!(cross
        .select(&verified, origin, [0., 2., 1024.])
        .unwrap()
        .proxies
        .is_empty());
    std::fs::write(output.join("cross/index.gana-hlod"), "invalid\n").unwrap();
    assert!(gana_runtime::WorldHlodCrossBundle::open_optional(&output).is_err());
    assert!(gana_player::streamed_hlod::StreamedHlodWorker::open(&output).is_ok());
}

#[test]
fn streamed_hlod_selects_proxies_and_falls_back_after_edits() {
    let scene = hlod_world_scene();
    let scratch = Scratch::scene(&scene, 1000.);
    let output = scratch.0.join("hlod");
    let world = WorldBundle::open(&scratch.0).unwrap();
    let report = gana_runtime::WorldHlodBundle::bake(&world, &output, 10.).unwrap();
    assert_eq!(report.baked_cells, 1);
    assert_eq!(report.objects, 2);
    assert!(gana_runtime::WorldHlodBundle::bake(&world, &output, 10.).is_err());
    let mut bundle = gana_runtime::WorldHlodBundle::open(&output).unwrap();
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    let (_, mut tree) = game.prepare_hlod(&session, &mut bundle).unwrap();
    assert!(tree.select([0., 2., 100.]).unwrap().proxies.is_empty());
    let far = tree.select([0., 2., 0.]).unwrap();
    assert_eq!(far.proxies.len(), 1);
    assert_eq!(far.hidden.len(), 2);
    let mut moved = scene.objects[0].transform.clone();
    moved.position[0] += 1.;
    let mut history = gana_runtime::WorldChangeHistory::new(8).unwrap();
    game.edit_world_transforms(
        &mut history,
        &[(gana_core::CellCoord { x: 0, z: 0 }, 1, moved)],
    )
    .unwrap();
    game.advance_ticks(&mut session, 1).unwrap();
    let (_, mut tree) = game.prepare_hlod(&session, &mut bundle).unwrap();
    assert!(tree.select([0., 2., 0.]).unwrap().proxies.is_empty());
    assert!(game.undo_world_edit(&mut history).unwrap());
    game.advance_ticks(&mut session, 1).unwrap();
    let (_, mut tree) = game.prepare_hlod(&session, &mut bundle).unwrap();
    assert_eq!(tree.select([0., 2., 0.]).unwrap().proxies.len(), 1);
}

#[test]
fn streamed_hlod_worker_discards_cancelled_and_superseded_snapshots() {
    use gana_player::streamed_hlod::StreamedHlodWorker;
    let scene = hlod_world_scene();
    let scratch = Scratch::scene(&scene, 1000.);
    let output = scratch.0.join("hlod");
    let world = WorldBundle::open(&scratch.0).unwrap();
    gana_runtime::WorldHlodBundle::bake(&world, &output, 10.).unwrap();
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    let worker = StreamedHlodWorker::open(&output).unwrap();
    worker.request(&game, &session).unwrap();
    worker.cancel().unwrap();
    worker.request(&game, &session).unwrap();
    let mut moved = scene.objects[0].transform.clone();
    moved.position[0] += 1.;
    let mut history = gana_runtime::WorldChangeHistory::new(8).unwrap();
    game.edit_world_transforms(
        &mut history,
        &[(gana_core::CellCoord { x: 0, z: 0 }, 1, moved)],
    )
    .unwrap();
    game.advance_ticks(&mut session, 1).unwrap();
    worker.request(&game, &session).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut prepared = loop {
        if let Some(prepared) = worker.poll().unwrap() {
            break prepared;
        }
        assert!(Instant::now() < deadline, "HLOD worker timed out");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(prepared.key, game.hlod_key());
    assert!(prepared
        .tree
        .select([0., 2., 0.])
        .unwrap()
        .proxies
        .is_empty());
    assert!(worker.poll().unwrap().is_none());
    assert!(game.undo_world_edit(&mut history).unwrap());
    game.advance_ticks(&mut session, 1).unwrap();
    worker.request(&game, &session).unwrap();
    let prepared = loop {
        if let Some(prepared) = worker.poll().unwrap() {
            break prepared;
        }
        assert!(
            Instant::now() < deadline,
            "HLOD worker timed out after undo"
        );
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(prepared.key, game.hlod_key());
}

#[test]
fn streamed_hlod_worker_reports_corrupt_proxy_without_affecting_simulation() {
    use gana_player::streamed_hlod::StreamedHlodWorker;
    let scratch = Scratch::scene(&hlod_world_scene(), 1000.);
    let output = scratch.0.join("hlod");
    let world = WorldBundle::open(&scratch.0).unwrap();
    gana_runtime::WorldHlodBundle::bake(&world, &output, 10.).unwrap();
    let proxy = output.join("cell_0_0.gana");
    let original = std::fs::read(&proxy).unwrap();
    std::fs::write(&proxy, "invalid\n").unwrap();
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    let worker = StreamedHlodWorker::open(&output).unwrap();
    worker.request(&game, &session).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match worker.poll() {
            Err(_) => break,
            Ok(Some(_)) => panic!("corrupt proxy accepted"),
            Ok(None) => (),
        }
        assert!(Instant::now() < deadline, "HLOD error timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
    game.advance_ticks(&mut session, 1).unwrap();
    assert!(!session.scene().objects.is_empty());
    std::fs::write(proxy, original).unwrap();
    worker.request(&game, &session).unwrap();
    let prepared = loop {
        if let Some(prepared) = worker.poll().unwrap() {
            break prepared;
        }
        assert!(Instant::now() < deadline, "HLOD recovery timed out");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(prepared.key, game.hlod_key());
}

#[test]
fn streamed_hlod_hierarchy_selects_children_and_invalidates_on_edit() {
    let scene = hlod_hierarchy_scene();
    let scratch = Scratch::scene(&scene, 1000.);
    let output = scratch.0.join("hierarchical");
    let world = WorldBundle::open(&scratch.0).unwrap();
    let report =
        gana_runtime::WorldHlodBundle::bake_hierarchical(&world, &output, 30., None).unwrap();
    assert_eq!(report.baked_cells, 1);
    assert_eq!(report.child_proxies, 2);
    assert!(report.child_triangles > 0);
    let mut bundle = gana_runtime::WorldHlodBundle::open(&output).unwrap();
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    let (render_scene, mut tree) = game.prepare_hlod(&session, &mut bundle).unwrap();
    assert!(render_scene.assets.len() >= session.scene().assets.len());
    let near = tree.select([10., 2., 100.]).unwrap();
    assert!(near.proxies.is_empty());
    let middle = tree.select([10., 2., 130.]).unwrap();
    assert_eq!(middle.proxies.len(), 2);
    assert_eq!(middle.hidden.len(), 5);
    let far = tree.select([10., 2., 200.]).unwrap();
    assert_eq!(far.proxies.len(), 1);
    assert_eq!(far.hidden.len(), 6);
    let mut moved = scene.objects[0].transform.clone();
    moved.position[0] += 1.;
    let mut history = gana_runtime::WorldChangeHistory::new(8).unwrap();
    game.edit_world_transforms(
        &mut history,
        &[(gana_core::CellCoord { x: 0, z: 0 }, 1, moved)],
    )
    .unwrap();
    game.advance_ticks(&mut session, 1).unwrap();
    let (_, mut tree) = game.prepare_hlod(&session, &mut bundle).unwrap();
    assert!(tree.select([10., 2., 200.]).unwrap().proxies.is_empty());
    assert!(game.undo_world_edit(&mut history).unwrap());
    game.advance_ticks(&mut session, 1).unwrap();
    let worker = gana_player::streamed_hlod::StreamedHlodWorker::open(&output).unwrap();
    worker.request(&game, &session).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut prepared = loop {
        if let Some(prepared) = worker.poll().unwrap() {
            break prepared;
        }
        assert!(Instant::now() < deadline, "hierarchical HLOD timed out");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(
        prepared.tree.select([10., 2., 200.]).unwrap().hidden.len(),
        6
    );
    let index = output.join("index.gana-hlod");
    let text = std::fs::read_to_string(&index).unwrap();
    let broken = text
        .lines()
        .filter(|line| !line.starts_with("child "))
        .collect::<Vec<_>>()
        .join("\n");
    let mut broken = format!("{broken}\nchild 0 0 42 999999\n");
    broken.push_str("child 0 0 43 2\n");
    std::fs::write(index, broken).unwrap();
    assert!(gana_runtime::WorldHlodBundle::open(&output).is_err());
}

#[test]
fn distant_hlod_is_render_only_and_excludes_persisted_changes() {
    let scene = hlod_distant_scene();
    let scratch = Scratch::scene(&scene, 100.);
    let output = scratch.0.join("hlod");
    let world = WorldBundle::open(&scratch.0).unwrap();
    let report =
        gana_runtime::WorldHlodBundle::bake_hierarchical(&world, &output, 30., None).unwrap();
    assert_eq!(report.baked_cells, 3);
    let (mut game, _, session) = StreamedGame::start(&scratch.0).unwrap();
    let worker = gana_player::streamed_hlod::StreamedHlodWorker::open(&output).unwrap();
    let camera = [0., 2., 0.];
    let wait = || {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(prepared) = worker.poll().unwrap() {
                break prepared;
            }
            assert!(Instant::now() < deadline, "distant HLOD timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    worker.request_distant(&game, &session, camera).unwrap();
    let prepared = wait();
    assert_eq!(prepared.key, game.hlod_key_for_view(camera).unwrap());
    assert_eq!(prepared.distant_objects.len(), 2);
    assert!(prepared.distant_errors.is_empty());
    assert!(prepared
        .distant_objects
        .iter()
        .all(|o| prepared.scene.asset(o.mesh.unwrap()).is_some()));
    assert!(session.scene().objects.iter().all(|o| o.id <= 2));
    assert_ne!(
        game.hlod_key_for_view(camera).unwrap(),
        game.hlod_key_for_view([128., 2., 0.]).unwrap()
    );
    let old_key = prepared.key;
    let mut moved = scene.objects[2].transform.clone();
    moved.position[0] += 1.;
    let mut history = gana_runtime::WorldChangeHistory::new(8).unwrap();
    game.edit_world_transforms(
        &mut history,
        &[(gana_core::CellCoord { x: 0, z: 7 }, 3, moved)],
    )
    .unwrap();
    assert_ne!(old_key, game.hlod_key_for_view(camera).unwrap());
    worker.request_distant(&game, &session, camera).unwrap();
    assert_eq!(wait().distant_objects.len(), 1);
    assert!(game.undo_world_edit(&mut history).unwrap());
    worker.request_distant(&game, &session, camera).unwrap();
    assert_eq!(wait().distant_objects.len(), 2);
    worker
        .request_distant(&game, &session, [0., 2., 700.])
        .unwrap();
    assert!(wait().distant_objects.is_empty());
}

#[test]
fn distant_hlod_skips_a_bad_proxy_without_losing_other_cells() {
    let scratch = Scratch::scene(&hlod_distant_scene(), 100.);
    let output = scratch.0.join("hlod");
    let world = WorldBundle::open(&scratch.0).unwrap();
    gana_runtime::WorldHlodBundle::bake(&world, &output, 30.).unwrap();
    std::fs::write(output.join("cell_0_7.gana"), "invalid\n").unwrap();
    let (game, _, session) = StreamedGame::start(&scratch.0).unwrap();
    let worker = gana_player::streamed_hlod::StreamedHlodWorker::open(&output).unwrap();
    worker
        .request_distant(&game, &session, [0., 2., 0.])
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let prepared = loop {
        if let Some(prepared) = worker.poll().unwrap() {
            break prepared;
        }
        assert!(Instant::now() < deadline, "distant HLOD timed out");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(prepared.distant_objects.len(), 1);
    assert_eq!(prepared.distant_errors.len(), 1);
    assert_eq!(
        prepared.distant_errors[0].0,
        gana_core::CellCoord { x: 0, z: 7 }
    );
    assert!(session.scene().objects.iter().all(|o| o.id <= 2));
}

#[test]
fn distant_hlod_rejects_changed_source_cells() {
    let scratch = Scratch::scene(&hlod_distant_scene(), 100.);
    let output = scratch.0.join("hlod");
    let world = WorldBundle::open(&scratch.0).unwrap();
    gana_runtime::WorldHlodBundle::bake(&world, &output, 30.).unwrap();
    let cell = gana_core::CellCoord { x: 0, z: 7 };
    let mut source = world.store.load(cell).unwrap();
    source.objects[0].transform.position[0] += 1.;
    world.store.save(cell, &source).unwrap();
    let (game, _, session) = StreamedGame::start(&scratch.0).unwrap();
    let worker = gana_player::streamed_hlod::StreamedHlodWorker::open(&output).unwrap();
    worker
        .request_distant(&game, &session, [0., 2., 0.])
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let prepared = loop {
        if let Some(prepared) = worker.poll().unwrap() {
            break prepared;
        }
        assert!(Instant::now() < deadline, "distant HLOD timed out");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(prepared.distant_objects.len(), 1);
    assert!(prepared.distant_errors.is_empty());
}

#[test]
fn distant_hlod_bounds_proxy_count_and_skips_cells_without_bakes() {
    let mut scene = hlod_world_scene();
    let template = scene.objects[0].clone();
    let mut id = 3;
    for z in (420..820).step_by(10) {
        let mut object = template.clone();
        object.id = id;
        object.transform.position = [0., 2., z as f32];
        scene.objects.push(object);
        id += 1;
    }
    for z in (820..1170).step_by(10) {
        for x in [0., 3.] {
            let mut object = template.clone();
            object.id = id;
            object.transform.position = [x, 2., z as f32];
            scene.objects.push(object);
            id += 1;
        }
    }
    let scratch = Scratch::scene(&scene, 10.);
    let output = scratch.0.join("hlod");
    let world = WorldBundle::open(&scratch.0).unwrap();
    let report = gana_runtime::WorldHlodBundle::bake(&world, &output, 30.).unwrap();
    assert_eq!(report.baked_cells, 36);
    let (game, _, session) = StreamedGame::start(&scratch.0).unwrap();
    let worker = gana_player::streamed_hlod::StreamedHlodWorker::open(&output).unwrap();
    worker
        .request_distant(&game, &session, [0., 2., 0.])
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let prepared = loop {
        if let Some(prepared) = worker.poll().unwrap() {
            break prepared;
        }
        assert!(Instant::now() < deadline, "distant HLOD timed out");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(prepared.distant_objects.len(), 32);
    assert!(prepared.distant_errors.is_empty());
}

#[test]
#[ignore = "synthetic latency benchmark, run explicitly in release mode"]
fn distant_hlod_latency_benchmark() {
    let mut scene = hlod_world_scene();
    let template = scene.objects[0].clone();
    let mut id = 3;
    for z in (440..1160).step_by(20) {
        for x in [0., 3.] {
            let mut object = template.clone();
            object.id = id;
            object.transform.position = [x, 2., z as f32];
            scene.objects.push(object);
            id += 1;
        }
    }
    let scratch = Scratch::scene(&scene, 20.);
    let output = scratch.0.join("hlod");
    let world = WorldBundle::open(&scratch.0).unwrap();
    gana_runtime::WorldHlodBundle::bake(&world, &output, 30.).unwrap();
    let (game, _, session) = StreamedGame::start(&scratch.0).unwrap();
    let worker = gana_player::streamed_hlod::StreamedHlodWorker::open(&output).unwrap();
    for distant in [false, true] {
        let mut samples = Vec::new();
        for _ in 0..7 {
            let start = Instant::now();
            if distant {
                worker
                    .request_distant(&game, &session, [0., 2., 0.])
                    .unwrap();
            } else {
                worker.request(&game, &session).unwrap();
            }
            let prepared = loop {
                if let Some(prepared) = worker.poll().unwrap() {
                    break prepared;
                }
                assert!(start.elapsed() < Duration::from_secs(30));
                std::thread::sleep(Duration::from_millis(1));
            };
            assert_eq!(prepared.distant_objects.len(), if distant { 32 } else { 0 });
            samples.push(start.elapsed());
        }
        let first = samples[0];
        samples[1..].sort();
        println!(
            "distant={distant} first={first:?} warm_median={:?} warm_max={:?} (1ms polling)",
            samples[3], samples[6]
        );
    }
}

#[test]
#[ignore = "synthetic latency benchmark, run explicitly in release mode"]
fn cross_cell_hlod_latency_benchmark() {
    let mut scene = hlod_world_scene();
    let template = scene.objects[0].clone();
    let mut id = 3;
    for z in (520..1160).step_by(20) {
        for x in [0., 3.] {
            let mut object = template.clone();
            object.id = id;
            object.transform.position = [x, 2., z as f32];
            scene.objects.push(object);
            id += 1;
        }
    }
    let scratch = Scratch::scene(&scene, 20.);
    let world = WorldBundle::open(&scratch.0).unwrap();
    let (game, _, session) = StreamedGame::start(&scratch.0).unwrap();
    for cross in [false, true] {
        let output = scratch.0.join(if cross { "cross" } else { "cells" });
        gana_runtime::WorldHlodBundle::bake(&world, &output, 30.).unwrap();
        if cross {
            gana_runtime::WorldHlodCrossBundle::bake(&world, &output, 30., None).unwrap();
        }
        let worker = gana_player::streamed_hlod::StreamedHlodWorker::open(&output).unwrap();
        let mut samples = Vec::new();
        for _ in 0..7 {
            let start = Instant::now();
            worker
                .request_distant(&game, &session, [0., 2., 0.])
                .unwrap();
            let prepared = loop {
                if let Some(prepared) = worker.poll().unwrap() {
                    break prepared;
                }
                assert!(start.elapsed() < Duration::from_secs(30));
                std::thread::sleep(Duration::from_millis(1));
            };
            assert_eq!(prepared.distant_objects.len(), if cross { 16 } else { 32 });
            samples.push(start.elapsed());
        }
        let first = samples[0];
        samples[1..].sort();
        println!(
            "cross={cross} first={first:?} warm_upper_median={:?} warm_max={:?} (1ms polling)",
            samples[3], samples[6]
        );
    }
}

#[test]
fn streamed_hlod_grid_reduces_geometry_and_rejects_corruption() {
    let mut scene = hlod_world_scene();
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for y in 0..=20 {
        for x in 0..=20 {
            vertices.push([x as f32, y as f32, 0.]);
        }
    }
    for y in 0..20 {
        for x in 0..20 {
            let a = y * 21 + x;
            triangles.extend([[a, a + 1, a + 21], [a + 1, a + 22, a + 21]]);
        }
    }
    let mesh = scene
        .add_asset(MeshAsset::new("Grid".into(), Mesh::new(vertices, triangles).unwrap()).unwrap())
        .unwrap();
    for object in &mut scene.objects {
        object.mesh = Some(mesh);
    }
    scene.objects[1].transform.position[0] = 25.;
    let scratch = Scratch::scene(&scene, 1000.);
    let world = WorldBundle::open(&scratch.0).unwrap();
    let output = scratch.0.join("reduced");
    assert!(gana_runtime::WorldHlodBundle::bake_with_grid(&world, &output, 10., Some(0)).is_err());
    assert!(!output.exists());
    let report =
        gana_runtime::WorldHlodBundle::bake_with_grid(&world, &output, 10., Some(5)).unwrap();
    assert_eq!(report.simplified_cells, 1);
    assert!(report.proxy_triangles < report.triangles);
    let mut bundle = gana_runtime::WorldHlodBundle::open(&output).unwrap();
    let cell = gana_core::CellCoord { x: 0, z: 0 };
    let source = world.store.load(cell).unwrap();
    let mut origin = gana_core::WorldOrigin::new(1024., 2048.).unwrap();
    origin.rebase_exact([3000., 0., 0.]).unwrap();
    let (_, group) = bundle.load_cell(cell, &source, origin).unwrap().unwrap();
    assert_eq!(origin.to_world(group.transform.position).unwrap()[0], 500.);
    std::fs::write(output.join("index.gana-hlod"), "invalid\n").unwrap();
    assert!(gana_runtime::WorldHlodBundle::open(&output).is_err());
}

#[test]
fn streamed_hlod_excludes_water_and_dynamic_bodies() {
    let mut scene = hlod_world_scene();
    let water = scene
        .add_asset(MeshAsset::new("Water".into(), gana_core::water_mesh().unwrap()).unwrap())
        .unwrap();
    for (id, parent, mesh) in [(3, None, None), (5, None, Some(water))] {
        scene.objects.push(SceneObject {
            id,
            parent,
            mesh,
            material: None,
            name: format!("Excluded {id}"),
            transform: Transform {
                position: [50., 2., 100.],
                ..Default::default()
            },
        });
    }
    scene.box_colliders.push(BoxCollider {
        object: 3,
        half_extents: [0.5; 3],
        trigger: false,
        body: Some(gana_core::BoxBody::default()),
    });
    let scratch = Scratch::scene(&scene, 1000.);
    let world = WorldBundle::open(&scratch.0).unwrap();
    let report = gana_runtime::WorldHlodBundle::bake(&world, &scratch.0.join("hlod"), 10.).unwrap();
    assert_eq!(report.objects, 2);
}

#[cfg(windows)]
#[test]
#[ignore = "requires an interactive Windows OpenGL session"]
fn streamed_hlod_gpu_smoke() {
    let scratch = Scratch::scene(&hlod_world_scene(), 1000.);
    let output = scratch.0.join("hlod");
    let world = WorldBundle::open(&scratch.0).unwrap();
    gana_runtime::WorldHlodBundle::bake(&world, &output, 10.).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--world")
        .arg(&scratch.0)
        .arg("--world-hlod")
        .arg(&output)
        .args(["--world-play", "--smoke-test"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout)
        .contains("Streamed HLOD background preparation smoke passed"));
    assert!(String::from_utf8_lossy(&result.stdout)
        .contains("Streamed HLOD proxy selection smoke passed"));
}

#[cfg(windows)]
#[test]
#[ignore = "requires an interactive Windows OpenGL session"]
fn streamed_hlod_hierarchy_gpu_smoke() {
    let scratch = Scratch::scene(&hlod_hierarchy_scene(), 1000.);
    let output = scratch.0.join("hlod");
    let world = WorldBundle::open(&scratch.0).unwrap();
    let report =
        gana_runtime::WorldHlodBundle::bake_hierarchical(&world, &output, 30., None).unwrap();
    assert_eq!(report.child_proxies, 2);
    let result = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--world")
        .arg(&scratch.0)
        .arg("--world-hlod")
        .arg(&output)
        .args(["--world-play", "--smoke-test"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout)
        .contains("Streamed HLOD proxy selection smoke passed"));
}

#[cfg(windows)]
#[test]
#[ignore = "requires an interactive Windows OpenGL session"]
fn distant_hlod_gpu_smoke() {
    let scratch = Scratch::scene(&hlod_distant_scene(), 100.);
    let output = scratch.0.join("hlod");
    let world = WorldBundle::open(&scratch.0).unwrap();
    gana_runtime::WorldHlodBundle::bake(&world, &output, 30.).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--world")
        .arg(&scratch.0)
        .arg("--world-hlod")
        .arg(&output)
        .args(["--world-play", "--distant-hlod", "--smoke-test"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("Distant HLOD scenery smoke passed"));
}

#[cfg(windows)]
#[test]
#[ignore = "requires an interactive Windows OpenGL session"]
fn cross_cell_hlod_gpu_smoke() {
    let scratch = Scratch::scene(&hlod_cross_scene(), 100.);
    let output = scratch.0.join("hlod");
    let world = WorldBundle::open(&scratch.0).unwrap();
    gana_runtime::WorldHlodBundle::bake(&world, &output, 30.).unwrap();
    gana_runtime::WorldHlodCrossBundle::bake(&world, &output, 30., None).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--world")
        .arg(&scratch.0)
        .arg("--world-hlod")
        .arg(&output)
        .args(["--world-play", "--distant-hlod", "--smoke-test"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        String::from_utf8_lossy(&result.stdout).contains("Cross-cell HLOD scenery smoke passed")
    );
}

#[test]
fn streamed_layers_restore_collision_and_keep_history_atomic() {
    use gana_runtime::{
        WorldChangeHistory, WorldChangeLayer, WorldChangeLayers, WorldChangePatch, WorldChanges,
        WorldLayerEdit, WorldLayerHistory,
    };
    let scene = gana_runtime::reference_world(gana_runtime::ReferenceWorldSpec {
        tiles_per_side: 3,
        seed: 42,
    })
    .unwrap();
    let platform = scene
        .objects
        .iter()
        .find(|o| o.name == "Arrival platform")
        .unwrap();
    let mut moved = platform.transform.clone();
    moved.position[0] += 2.;
    let scratch = Scratch::scene(&scene, 1000.);
    let bundle = WorldBundle::open(&scratch.0).unwrap();
    let cell = gana_core::CellCoord { x: 0, z: 0 };
    let base = WorldChanges::default();
    let mut changed = base.clone();
    changed
        .set_transform(
            &bundle.catalog,
            cell,
            &bundle.store.load(cell).unwrap(),
            platform.id,
            moved.clone(),
        )
        .unwrap();
    let layer = WorldChangeLayer::new(
        1,
        "Arrival".into(),
        WorldChangePatch::between(&base, &changed),
    )
    .unwrap();
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    let mut layers = game.current_world_layers().unwrap();
    let mut history = WorldLayerHistory::new(8, 1024 * 1024).unwrap();
    let mut transforms = WorldChangeHistory::new(8).unwrap();
    let mut worker = game
        .validate_world_layers(&layers, vec![WorldLayerEdit::Insert { index: 0, layer }])
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let prepared = loop {
        if let Some(result) = worker.poll() {
            break result.unwrap();
        }
        assert!(Instant::now() < deadline, "layer validation timed out");
        std::thread::sleep(Duration::from_millis(2));
    };
    game.install_prepared_world_layers(&mut layers, prepared, &mut history, &mut transforms)
        .unwrap();
    game.advance_ticks(&mut session, 1).unwrap();
    let position = |session: &gana_runtime::PlaySession| {
        session
            .scene()
            .objects
            .iter()
            .find(|o| o.id == platform.id)
            .unwrap()
            .transform
            .position
    };
    assert_eq!(position(&session)[0], moved.position[0]);
    let path = scratch.0.join("layers.gana");
    layers.save(&path).unwrap();
    let cli = env!("CARGO_BIN_EXE_gana_player");
    let output = Command::new(cli)
        .arg("--world")
        .arg(&scratch.0)
        .args(["--world-play", "--headless-ticks", "1", "--world-layers"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("World layers: 1 loaded"));
    let mut rejected = game
        .validate_world_layers(
            &layers,
            vec![WorldLayerEdit::Rename {
                id: 1,
                name: "Over budget".into(),
            }],
        )
        .unwrap();
    let prepared = loop {
        if let Some(result) = rejected.poll() {
            break result.unwrap();
        }
        assert!(Instant::now() < deadline, "budget validation timed out");
        std::thread::sleep(Duration::from_millis(2));
    };
    let mut tiny_history = WorldLayerHistory::new(1, 1).unwrap();
    let before = layers.encode().unwrap();
    assert!(game
        .install_prepared_world_layers(&mut layers, prepared, &mut tiny_history, &mut transforms)
        .is_err());
    assert_eq!(layers.encode().unwrap(), before);
    assert_eq!(tiny_history.depths(), (0, 0));
    let mut stale = game
        .validate_world_layers(
            &layers,
            vec![WorldLayerEdit::Rename {
                id: 1,
                name: "Renamed".into(),
            }],
        )
        .unwrap();
    assert!(game
        .undo_world_layers(&mut layers, &mut history, &mut transforms)
        .unwrap());
    let prepared = loop {
        if let Some(result) = stale.poll() {
            break result.unwrap();
        }
        assert!(Instant::now() < deadline, "stale validation timed out");
        std::thread::sleep(Duration::from_millis(2));
    };
    let depths = history.depths();
    assert!(game
        .install_prepared_world_layers(&mut layers, prepared, &mut history, &mut transforms)
        .is_err());
    assert_eq!(history.depths(), depths);
    game.advance_ticks(&mut session, 1).unwrap();
    assert_eq!(position(&session)[0], platform.transform.position[0]);
    assert!(game
        .redo_world_layers(&mut layers, &mut history, &mut transforms)
        .unwrap());
    let enabled_layers = layers.clone();
    let saves = gana_runtime::SaveStore::new(scratch.0.join("layer-saves"), 1).unwrap();
    game.save_checkpoint_with_layers(&mut session, &saves, "enabled", 42, &layers)
        .unwrap();
    let expected_play = session
        .encode_origin_game_checkpoint(42, layers.resolved(), &bundle.catalog, game.origin())
        .unwrap();
    let expected_layers = layers.encode().unwrap();
    assert_eq!(
        saves.load("enabled").unwrap().1,
        format!(
            "gana-layered-play 1\nlayers {}\n{}play {}\n{}",
            expected_layers.len(),
            expected_layers,
            expected_play.len(),
            expected_play
        )
        .as_bytes()
    );
    game.edit_world_layers(
        &mut layers,
        &mut history,
        &mut transforms,
        &[WorldLayerEdit::SetEnabled {
            id: 1,
            enabled: false,
        }],
    )
    .unwrap();
    game.advance_ticks(&mut session, 1).unwrap();
    assert_eq!(position(&session)[0], platform.transform.position[0]);
    game.save_checkpoint_with_layers(&mut session, &saves, "disabled", 42, &layers)
        .unwrap();
    let play = session
        .encode_origin_game_checkpoint(42, layers.resolved(), &bundle.catalog, game.origin())
        .unwrap();
    saves
        .save_layered_checkpoint("mismatch", &play, &enabled_layers)
        .unwrap();
    let mut checkpoint_layers = Some(layers.clone());
    let before = session.character().clone();
    let origin = game.origin();
    let depths = transforms.depths();
    assert!(game
        .load_headless_checkpoint_with_layers(
            &mut session,
            &saves,
            "mismatch",
            42,
            gana_runtime::SaveRecovery::PrimaryOnly,
            &mut transforms,
            &mut checkpoint_layers,
            Some(&mut history),
        )
        .is_err());
    assert_eq!(session.character(), &before);
    assert_eq!(game.origin(), origin);
    assert_eq!(transforms.depths(), depths);
    let mut trailing = saves.load("enabled").unwrap().1;
    trailing.extend_from_slice(b"unexpected");
    saves.save("trailing", &trailing).unwrap();
    assert!(game
        .load_headless_checkpoint_with_layers(
            &mut session,
            &saves,
            "trailing",
            42,
            gana_runtime::SaveRecovery::PrimaryOnly,
            &mut transforms,
            &mut checkpoint_layers,
            Some(&mut history),
        )
        .is_err());
    assert_eq!(session.character(), &before);
    assert_eq!(game.origin(), origin);
    assert_eq!(transforms.depths(), depths);
    game.edit_world_layers(
        &mut layers,
        &mut history,
        &mut transforms,
        &[WorldLayerEdit::SetEnabled {
            id: 1,
            enabled: true,
        }],
    )
    .unwrap();
    game.advance_ticks(&mut session, 1).unwrap();
    game.load_headless_checkpoint_with_layers(
        &mut session,
        &saves,
        "disabled",
        42,
        gana_runtime::SaveRecovery::PrimaryOnly,
        &mut transforms,
        &mut checkpoint_layers,
        Some(&mut history),
    )
    .unwrap();
    game.advance_ticks(&mut session, 1).unwrap();
    layers = checkpoint_layers.take().unwrap();
    assert!(!layers.layers()[0].enabled());
    assert_eq!(position(&session)[0], platform.transform.position[0]);
    checkpoint_layers = Some(layers.clone());
    game.load_headless_checkpoint_with_layers(
        &mut session,
        &saves,
        "enabled",
        42,
        gana_runtime::SaveRecovery::PrimaryOnly,
        &mut transforms,
        &mut checkpoint_layers,
        Some(&mut history),
    )
    .unwrap();
    game.advance_ticks(&mut session, 1).unwrap();
    assert!(checkpoint_layers.as_ref().unwrap().layers()[0].enabled());
    assert_eq!(position(&session)[0], moved.position[0]);
    assert_eq!(history.depths(), (0, 0));
    saves
        .save("malformed", b"gana-layered-play 1\nlayers 9999\n")
        .unwrap();
    let before = session.character().clone();
    assert!(game
        .load_headless_checkpoint_with_layers(
            &mut session,
            &saves,
            "malformed",
            42,
            gana_runtime::SaveRecovery::PrimaryOnly,
            &mut transforms,
            &mut checkpoint_layers,
            Some(&mut history),
        )
        .is_err());
    assert_eq!(session.character(), &before);
    game.save_checkpoint(&mut session, &saves, "legacy", 42)
        .unwrap();
    checkpoint_layers = Some(layers.clone());
    game.load_headless_checkpoint_with_layers(
        &mut session,
        &saves,
        "legacy",
        42,
        gana_runtime::SaveRecovery::PrimaryOnly,
        &mut transforms,
        &mut checkpoint_layers,
        Some(&mut history),
    )
    .unwrap();
    assert!(checkpoint_layers.is_none());
    let old_depth = history.depths();
    let bad = scratch.0.join("bad-layers.gana");
    std::fs::write(&bad, "invalid").unwrap();
    assert!(!Command::new(cli)
        .arg("--world")
        .arg(&scratch.0)
        .args(["--world-play", "--headless-ticks", "1", "--world-layers"])
        .arg(&bad)
        .status()
        .unwrap()
        .success());
    assert!(game
        .load_world_layers(&bad, &mut layers, &mut history, &mut transforms)
        .is_err());
    assert_eq!(history.depths(), old_depth);
    let (mut fresh, _, mut fresh_session) = StreamedGame::start(&scratch.0).unwrap();
    let mut fresh_layers: WorldChangeLayers = fresh.current_world_layers().unwrap();
    fresh
        .load_world_layers(&path, &mut fresh_layers, &mut history, &mut transforms)
        .unwrap();
    assert_eq!(history.depths(), (0, 0));
    fresh.advance_ticks(&mut fresh_session, 1).unwrap();
    assert_eq!(position(&fresh_session)[0], moved.position[0]);
    let ray = fresh
        .origin()
        .to_local([
            f64::from(moved.position[0]),
            f64::from(moved.position[1]) + 10.,
            f64::from(moved.position[2]),
        ])
        .unwrap();
    assert_eq!(
        fresh_session
            .raycast_colliders(ray, [0., -1., 0.], 20., false, None)
            .unwrap()
            .unwrap()
            .object,
        platform.id
    );
}

#[test]
fn streamed_checkpoint_restores_edits_collision_and_origin() {
    let scene = gana_runtime::reference_world(gana_runtime::ReferenceWorldSpec {
        tiles_per_side: 3,
        seed: 42,
    })
    .unwrap();
    let platform = scene
        .objects
        .iter()
        .find(|o| o.name == "Arrival platform")
        .unwrap();
    let mut moved = platform.transform.clone();
    moved.position[0] += 2.;
    let scratch = Scratch::scene(&scene, 1000.);
    let store = gana_runtime::SaveStore::new(scratch.0.join("saves"), 1).unwrap();
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    let mut history = gana_runtime::WorldChangeHistory::new(32).unwrap();
    let cell = gana_core::CellCoord { x: 0, z: 0 };
    game.edit_world_transforms(&mut history, &[(cell, platform.id, moved.clone())])
        .unwrap();
    assert!(game.undo_world_edit(&mut history).unwrap());
    assert!(game.redo_world_edit(&mut history).unwrap());
    let walk = game.verify_walk(&mut session, 2100.).unwrap();
    assert!(walk.origin_shifts > 0);
    game.save_headless_checkpoint(&mut session, &store, "walk", 42)
        .unwrap();
    let saved_position = game
        .origin()
        .to_world(session.character().position)
        .unwrap();
    let mut other = moved.clone();
    other.position[0] += 2.;
    game.edit_world_transforms(&mut history, &[(cell, platform.id, other)])
        .unwrap();
    game.advance_ticks(&mut session, 1).unwrap();
    assert!(game
        .load_headless_checkpoint(
            &mut session,
            &store,
            "walk",
            99,
            gana_runtime::SaveRecovery::PrimaryOnly,
            &mut history,
        )
        .is_err());
    game.load_headless_checkpoint(
        &mut session,
        &store,
        "walk",
        42,
        gana_runtime::SaveRecovery::PrimaryOnly,
        &mut history,
    )
    .unwrap();
    assert!(!game.undo_world_edit(&mut history).unwrap());
    game.advance_ticks(&mut session, 1).unwrap();
    let restored = session
        .scene()
        .objects
        .iter()
        .find(|o| o.id == platform.id)
        .unwrap();
    let world = game.origin().to_world(restored.transform.position).unwrap();
    assert_eq!(world[0], f64::from(moved.position[0]));
    let ray = game
        .origin()
        .to_local([world[0], world[1] + 10., world[2]])
        .unwrap();
    let hit = session
        .raycast_colliders(ray, [0., -1., 0.], 20., false, None)
        .unwrap()
        .unwrap();
    assert_eq!(hit.object, platform.id);
    let actual = game
        .origin()
        .to_world(session.character().position)
        .unwrap();
    assert!((actual[0] - saved_position[0]).abs() < 0.2);

    let (mut fresh, _, mut fresh_session) = StreamedGame::start(&scratch.0).unwrap();
    let bundle = WorldBundle::open(&scratch.0).unwrap();
    let mut origin = fresh.origin();
    let before = fresh_session.character().clone();
    assert!(fresh_session
        .load_headless_game_checkpoint_with_origin(
            &store,
            "walk",
            42,
            gana_runtime::SaveRecovery::PrimaryOnly,
            &bundle.catalog,
            &mut origin,
            |_, _| Err("unsupported migration".into()),
            |_| Err("overlay rejected".into()),
        )
        .is_err());
    assert_eq!(fresh_session.character(), &before);
    assert_eq!(origin.position(), fresh.origin().position());
    let mut fresh_history = gana_runtime::WorldChangeHistory::new(32).unwrap();
    let original = bundle.store.load(cell).unwrap();
    let mut changed = original.clone();
    changed
        .objects
        .iter_mut()
        .find(|o| o.id == platform.id)
        .unwrap()
        .transform
        .position[2] += 1.;
    bundle.store.save(cell, &changed).unwrap();
    let rejected = fresh.load_headless_checkpoint(
        &mut fresh_session,
        &store,
        "walk",
        42,
        gana_runtime::SaveRecovery::PrimaryOnly,
        &mut fresh_history,
    );
    bundle.store.save(cell, &original).unwrap();
    assert!(rejected.is_err());
    assert_eq!(fresh_session.character(), &before);
    assert_eq!(fresh.origin().position(), origin.position());
    fresh
        .load_headless_checkpoint(
            &mut fresh_session,
            &store,
            "walk",
            42,
            gana_runtime::SaveRecovery::PrimaryOnly,
            &mut fresh_history,
        )
        .unwrap();
    fresh.advance_ticks(&mut fresh_session, 1).unwrap();
    assert_eq!(fresh.origin().position(), game.origin().position());
    let object = fresh_session
        .scene()
        .objects
        .iter()
        .find(|o| o.id == platform.id)
        .unwrap();
    assert_eq!(
        fresh.origin().to_world(object.transform.position).unwrap()[0],
        f64::from(moved.position[0])
    );

    // Save while the edited cell is evicted, then restore from a fresh host.
    fresh_session.set_view_yaw(0.).unwrap();
    fresh_session.input().set_stick(0, [-1., 0.], 0.).unwrap();
    fresh.advance_ticks(&mut fresh_session, 25_000).unwrap();
    fresh_session.input().clear();
    let far = fresh
        .origin()
        .to_world(fresh_session.character().position)
        .unwrap();
    assert!(far[0] > 2500.);
    fresh
        .save_headless_checkpoint(&mut fresh_session, &store, "far", 42)
        .unwrap();
    let (mut distant, _, mut distant_session) = StreamedGame::start(&scratch.0).unwrap();
    distant
        .load_headless_checkpoint(
            &mut distant_session,
            &store,
            "far",
            42,
            gana_runtime::SaveRecovery::PrimaryOnly,
            &mut fresh_history,
        )
        .unwrap();
    distant.advance_ticks(&mut distant_session, 1).unwrap();
    let restored_far = distant
        .origin()
        .to_world(distant_session.character().position)
        .unwrap();
    assert!((restored_far[0] - far[0]).abs() < 0.1);
    assert!(!distant_session.scene().terrains.is_empty());
    distant_session.set_view_yaw(0.).unwrap();
    distant_session.input().set_stick(0, [1., 0.], 0.).unwrap();
    distant.advance_ticks(&mut distant_session, 25_000).unwrap();
    distant_session.input().clear();
    let object = distant_session
        .scene()
        .objects
        .iter()
        .find(|o| o.id == platform.id)
        .unwrap();
    assert_eq!(
        distant
            .origin()
            .to_world(object.transform.position)
            .unwrap()[0],
        f64::from(moved.position[0])
    );
}

#[test]
fn live_checkpoint_coordinates_effects_and_restores_view() {
    let mut scene = gana_runtime::reference_world(gana_runtime::ReferenceWorldSpec {
        tiles_per_side: 3,
        seed: 42,
    })
    .unwrap();
    let beacon = scene
        .objects
        .iter()
        .find(|o| o.name == "Arrival beacon")
        .unwrap()
        .id;
    scene
        .particle_emitters
        .push(gana_core::SceneParticleEmitter {
            object: beacon,
            seed: 42,
            autostart: true,
            settings: Default::default(),
        });
    let scratch = Scratch::scene(&scene, 1000.);
    let store = gana_runtime::SaveStore::new(scratch.0.join("saves"), 1).unwrap();
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    session.set_view_direction(0.75, 0.25).unwrap();
    game.save_checkpoint(&mut session, &store, "live", 42)
        .unwrap();
    let saved = game
        .origin()
        .to_world(session.character().position)
        .unwrap();
    assert!(game.verify_walk(&mut session, 2100.).unwrap().origin_shifts > 0);
    let mut particles = gana_runtime::SceneParticles::new(session.scene()).unwrap();
    particles.advance(session.scene(), 0.05).unwrap();
    let mut audio = gana_runtime::SceneAudio::new_streamed(session.scene(), 48_000).unwrap();
    let mut listener = gana_runtime::ListenerMotion::default();
    listener.sample(session.character().position, 0.01);
    let mut history = gana_runtime::WorldChangeHistory::new(8).unwrap();
    let before = session.character().clone();
    let origin = game.origin();
    assert!(game
        .load_checkpoint_with_effects(
            &mut session,
            &store,
            "live",
            42,
            gana_runtime::SaveRecovery::PrimaryOnly,
            &mut history,
            Default::default(),
        )
        .is_err());
    assert_eq!(session.character(), &before);
    assert_eq!(game.origin(), origin);
    let cell_path = scratch.0.join("cell_0_0.gana");
    let original = std::fs::read(&cell_path).unwrap();
    std::fs::write(&cell_path, b"invalid cell").unwrap();
    let rejected = game.load_checkpoint_with_effects(
        &mut session,
        &store,
        "live",
        42,
        gana_runtime::SaveRecovery::PrimaryOnly,
        &mut history,
        gana_player::world::CheckpointEffects {
            particles: Some(&mut particles),
            audio: Some(&mut audio),
            listener_motion: Some(&mut listener),
        },
    );
    std::fs::write(&cell_path, original).unwrap();
    assert!(rejected.is_err());
    assert_eq!(session.character(), &before);
    assert_eq!(game.origin(), origin);
    game.load_checkpoint_with_effects(
        &mut session,
        &store,
        "live",
        42,
        gana_runtime::SaveRecovery::PrimaryOnly,
        &mut history,
        gana_player::world::CheckpointEffects {
            particles: Some(&mut particles),
            audio: Some(&mut audio),
            listener_motion: Some(&mut listener),
        },
    )
    .unwrap();
    game.advance_ticks(&mut session, 1).unwrap();
    let restored = game
        .origin()
        .to_world(session.character().position)
        .unwrap();
    assert!((restored[0] - saved[0]).abs() < 0.1);
    assert_eq!(session.view_direction(), (Some(0.75), 0.25));
    particles.advance(session.scene(), 0.05).unwrap();
    audio.sync_resident(session.scene()).unwrap();
}

#[test]
fn reference_walk_uses_character_collision_and_returns() {
    let scene = gana_runtime::reference_world(gana_runtime::ReferenceWorldSpec {
        tiles_per_side: 1,
        seed: 42,
    })
    .unwrap();
    let scratch = Scratch::scene(&scene, 1000.);
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    assert!(game.verify_walk(&mut session, f64::NAN).is_err());
    let start = session.character().position;
    let report = game.verify_walk(&mut session, 2.).unwrap();
    let end = session.character().position;
    assert!((end[0] - start[0]).abs() <= 0.12);
    assert!(report.distance_travelled >= 3.8);
    assert!(report.grounded_ticks > 0 && report.ticks > 0);
    assert!(report.peak_resident_cells > 0 && report.peak_estimated_cell_bytes > 0);
    assert_eq!(report.waypoints_reached, 2);
    assert!(game.verify_reference_grid(&mut session, 11).is_err());
    let grid = game.verify_reference_grid(&mut session, 1).unwrap();
    assert_eq!(grid.waypoints_reached, 2);
}

#[test]
fn reference_walk_crosses_terrain_seam_and_rebases() {
    let base = gana_runtime::reference_world(gana_runtime::ReferenceWorldSpec {
        tiles_per_side: 3,
        seed: 42,
    })
    .unwrap();
    for (x, tile, center, expect_rebase) in [(999.5_f32, 0, 500., false), (2047.5, 2, 2500., true)]
    {
        let mut scene = base.clone();
        let height = scene.terrains[tile].field.sample(x - center, 0.).unwrap();
        scene.player_start.as_mut().unwrap().position = [x, height + 0.1, 500.];
        let scratch = Scratch::scene(&scene, 1000.);
        let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
        let report = game.verify_walk(&mut session, 2.).unwrap();
        assert_eq!(report.origin_shifts > 0, expect_rebase);
        assert!(report.grounded_ticks > 0);
        let end = game
            .origin()
            .to_world(session.character().position)
            .unwrap();
        assert!((end[0] - f64::from(x)).abs() <= 0.05);
    }
}

#[test]
fn reference_grid_walk_visits_both_axes_and_returns() {
    let scene = gana_runtime::reference_world(gana_runtime::ReferenceWorldSpec {
        tiles_per_side: 2,
        seed: 42,
    })
    .unwrap();
    let scratch = Scratch::scene(&scene, 1000.);
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    let report = game.verify_reference_grid(&mut session, 2).unwrap();
    assert_eq!(report.waypoints_reached, 6);
    assert!(report.distance_travelled > 5900.);
    assert!(report.scene_installs > 0);
    let end = game
        .origin()
        .to_world(session.character().position)
        .unwrap();
    assert!((end[0] - 500.).hypot(end[2] - 500.) <= 0.05);
}

#[test]
fn reference_speed_probe_crosses_cells_and_restores_controller_speed() {
    let scene = gana_runtime::reference_world(gana_runtime::ReferenceWorldSpec {
        tiles_per_side: 3,
        seed: 42,
    })
    .unwrap();
    let scratch = Scratch::scene(&scene, 1000.);
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    let speed = session.character().config.speed;
    assert!(session.set_character_speed(f32::INFINITY).is_err());
    assert!(session.set_character_speed(-1.).is_err());
    assert_eq!(session.character().config.speed, speed);
    assert!(game
        .verify_reference_speed(&mut session, 3, 30., None, Some(1))
        .is_err());
    assert_eq!(session.character().config.speed, speed);
    assert!(game
        .verify_reference_speed(&mut session, 2, f32::NAN, None, None)
        .is_err());
    let report = game
        .verify_reference_speed(&mut session, 3, 30., None, Some(8 * 1024 * 1024))
        .unwrap();
    assert_eq!(session.character().config.speed, speed);
    assert_eq!(report.waypoints_reached, 16);
    assert!(report.peak_horizontal_speed > 29. && report.peak_horizontal_speed < 31.);
    assert!(report.origin_shifts > 0 && report.scene_installs > 0);
    assert!(report.grounded_ticks > 0);
    let end = game
        .origin()
        .to_world(session.character().position)
        .unwrap();
    assert!((end[0] - 500.).hypot(end[2] - 500.) <= 0.05);
}

#[test]
fn reference_vehicle_drives_streamed_grid_and_rebases() {
    let scene = gana_runtime::reference_world(gana_runtime::ReferenceWorldSpec {
        tiles_per_side: 3,
        seed: 42,
    })
    .unwrap();
    let scratch = Scratch::scene(&scene, 1000.);
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    assert!(game
        .verify_reference_vehicle(&mut session, 3, f32::NAN, None)
        .is_err());
    assert!(game
        .verify_reference_vehicle(&mut session, 3, 35., Some(1))
        .is_err());
    let report = game
        .verify_reference_vehicle(&mut session, 3, 35., Some(8 * 1024 * 1024))
        .unwrap();
    assert_eq!(report.waypoints_reached, 16);
    assert!(report.origin_shifts > 0 && report.scene_installs > 0);
    assert!(report.grounded_ticks > 0 && report.distance_travelled > 15_000.);
    assert!(report.peak_speed > 30. && report.peak_speed <= 35.);
    assert!(report.peak_estimated_cell_bytes <= 8 * 1024 * 1024);
    let output = Command::new(env!("CARGO_BIN_EXE_gana_vehicle_verify"))
        .arg(&scratch.0)
        .args(["3", "NaN"])
        .output()
        .unwrap();
    assert!(!output.status.success());
}

#[test]
fn reference_speed_probe_selects_hlod_and_validates_cli() {
    let mut scene = gana_runtime::reference_world(gana_runtime::ReferenceWorldSpec {
        tiles_per_side: 3,
        seed: 42,
    })
    .unwrap();
    let marker_height = scene.player_start.unwrap().position[1] + 2.;
    let mesh = scene
        .add_asset(
            MeshAsset::new(
                "Marker".into(),
                Mesh::new(
                    vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
                    vec![[0, 1, 2]],
                )
                .unwrap(),
            )
            .unwrap(),
        )
        .unwrap();
    for id in [90001, 90002, 90003, 90004] {
        scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: format!("Marker {id}"),
            transform: Transform {
                position: [
                    if id < 90003 { 510. } else { 2510. } + (id % 2) as f32 * 2.,
                    marker_height,
                    510.,
                ],
                ..Default::default()
            },
        });
    }
    let scratch = Scratch::scene(&scene, 1000.);
    let output = scratch.0.join("hlod");
    let world = WorldBundle::open(&scratch.0).unwrap();
    let baked = gana_runtime::WorldHlodBundle::bake(&world, &output, 10.).unwrap();
    assert!(baked.baked_cells > 0, "{baked:?}");
    let mut bundle = gana_runtime::WorldHlodBundle::open(&output).unwrap();
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    let source = world
        .store
        .load(gana_core::CellCoord { x: 0, z: 0 })
        .unwrap();
    assert!(bundle
        .load_cell(gana_core::CellCoord { x: 0, z: 0 }, &source, game.origin())
        .unwrap()
        .is_some());
    let (_, mut tree) = game.prepare_hlod(&session, &mut bundle).unwrap();
    assert!(
        !tree.select([10000., 0., 0.]).unwrap().proxies.is_empty(),
        "source objects {:?}, session objects {:?}",
        source.objects,
        session.scene().objects
    );
    assert!(!tree.select([10000., 0., 0.]).unwrap().proxies.is_empty());
    let report = game
        .verify_reference_speed(&mut session, 2, 30., Some(&mut bundle), None)
        .unwrap();
    assert!(report.hlod_selected_ticks > 0 && report.peak_hlod_proxies > 0);
    let (mut vehicle_game, _, mut vehicle_session) = StreamedGame::start(&scratch.0).unwrap();
    let vehicle_report = vehicle_game
        .verify_reference_vehicle_with_hlod(&mut vehicle_session, 3, 30., Some(&mut bundle), None)
        .unwrap();
    assert!(vehicle_report.hlod_selected_ticks > 0 && vehicle_report.peak_hlod_proxies > 0);
    assert!(vehicle_report.hlod_selected_rebased_ticks > 0);
    assert_eq!(vehicle_report.waypoints_reached, 16);
    assert_eq!(vehicle_report.blocked_ticks, 0);
    let vehicle_output = Command::new(env!("CARGO_BIN_EXE_gana_vehicle_verify"))
        .arg(&scratch.0)
        .args(["3", "30", "--hlod"])
        .arg(&output)
        .args(["--max-cell-bytes", "8388608"])
        .output()
        .unwrap();
    assert!(
        vehicle_output.status.success(),
        "{}",
        String::from_utf8_lossy(&vehicle_output.stderr)
    );
    assert!(String::from_utf8_lossy(&vehicle_output.stdout).contains("\"hlod_selected_ticks\":"));
    let cli = env!("CARGO_BIN_EXE_gana_speed_verify");
    assert!(!Command::new(cli)
        .arg(&scratch.0)
        .args(["2", "NaN"])
        .status()
        .unwrap()
        .success());
    let result = Command::new(cli)
        .arg(&scratch.0)
        .args(["2", "30", "--hlod"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("\"hlod_selected_ticks\":"));
}

#[test]
fn walk_verifier_cli_rejects_invalid_routes_and_emits_json() {
    let scene = gana_runtime::reference_world(gana_runtime::ReferenceWorldSpec {
        tiles_per_side: 1,
        seed: 42,
    })
    .unwrap();
    let scratch = Scratch::scene(&scene, 1000.);
    let cli = env!("CARGO_BIN_EXE_gana_walk_verify");
    let invalid = Command::new(cli)
        .arg(&scratch.0)
        .args(["grid", "11"])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    let valid = Command::new(cli)
        .arg(&scratch.0)
        .args(["grid", "1"])
        .output()
        .unwrap();
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );
    let output = String::from_utf8(valid.stdout).unwrap();
    assert!(output.starts_with("{\"ticks\":"));
    assert!(output.contains("\"waypoints_reached\":2"));
}

struct Scratch(PathBuf);
impl Scratch {
    fn world() -> Self {
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[-1., -1., 0.], [1., -1., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let asset = scene
            .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        scene.objects = [1., 601.]
            .into_iter()
            .enumerate()
            .map(|(i, x)| SceneObject {
                id: i as u64 + 1,
                parent: None,
                mesh: Some(asset),
                material: None,
                name: format!("Object {i}"),
                transform: Transform {
                    position: [x, 5., 6.],
                    ..Default::default()
                },
            })
            .collect();
        Self::scene(&scene, 100.)
    }

    fn scene(scene: &Scene, cell_size: f64) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let serial = SCRATCH_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "gana-player-world-{}-{nonce}-{serial}",
            std::process::id()
        ));
        WorldBundle::export_new(&root, scene, cell_size).unwrap();
        Self(root)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn await_object(preview: &mut WorldPreview, position: [f64; 2], id: u64, absent: u64) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        preview.update(position).unwrap();
        let objects = &preview.scene().objects;
        if objects.iter().any(|o| o.id == id) && !objects.iter().any(|o| o.id == absent) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "stream did not settle: {:?}",
            preview.diagnostics()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn preview_streams_and_evicts_without_modifying_bundle() {
    let scratch = Scratch::world();
    let mut preview = WorldPreview::open(&scratch.0).unwrap();
    await_object(&mut preview, [1., 1.], 1, 2);
    await_object(&mut preview, [601., 1.], 2, 1);
    await_object(&mut preview, [1., 1.], 1, 2);
    drop(preview);
    check_route(&scratch.0, &[[1., 1.], [601., 1.], [1., 1.]]).unwrap();
    assert!(WorldBundle::open(&scratch.0).is_ok());
}

#[test]
fn streamed_game_rebases_spawn_and_keeps_catalog_queries_global() {
    let scene = Scene {
        player_start: Some(PlayerStart {
            position: [4096.25, 5., 0.],
            yaw: 0.,
            pitch: 0.,
        }),
        objects: vec![SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Marker".into(),
            transform: Transform {
                position: [4096., 0., 0.],
                ..Default::default()
            },
        }],
        scene_camera: Some(gana_core::SceneCamera {
            position: [4097., 5., 0.],
            yaw: 0.,
            pitch: 0.,
        }),
        ..Default::default()
    };
    let scratch = Scratch::scene(&scene, 100.);
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    assert!(game.needs_rebase(&session).unwrap());
    assert!(game
        .rebase_at_character(&mut session, None, None, None)
        .unwrap()
        .is_some());
    assert!(!game.needs_rebase(&session).unwrap());
    assert_eq!(
        game.origin()
            .to_world(session.character().position)
            .unwrap()[0],
        4096.25
    );
    assert_eq!(session.scene().objects[0].transform.position[0], 0.);
    assert!(game.presentation_ready(&session).unwrap());
    assert!(game.sync(&mut session).unwrap());
}

#[test]
fn reference_world_runs_as_streamed_gameplay() {
    let scene = gana_runtime::reference_world(gana_runtime::ReferenceWorldSpec {
        tiles_per_side: 2,
        seed: 42,
    })
    .unwrap();
    let scratch = Scratch::scene(&scene, 1000.);
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    assert!(!session.scene().terrains.is_empty());
    assert!(!session.scene().audio_emitters.is_empty());
    assert!(session.water_at([500., 19., 500.]).unwrap().is_some());
    let start = session.character().position;
    session.input().set_key(87, true);
    game.advance_ticks(&mut session, 120).unwrap();
    let p = session.character().position;
    assert!((p[0] - start[0]).hypot(p[2] - start[2]) > 1.);
    let vegetation = session
        .prepare_vegetation_batches(&[[f64::from(p[0]), f64::from(p[2])]], |_, _| 1.)
        .unwrap();
    assert!(vegetation.is_some());
    assert!(game.presentation_ready(&session).unwrap());
}

#[cfg(windows)]
#[test]
#[ignore = "Requires an interactive Windows OpenGL session"]
fn streamed_layers_gpu_smoke() {
    use gana_runtime::{WorldChangeLayer, WorldChangeLayers, WorldChangePatch, WorldChanges};
    let scene = gana_runtime::reference_world(gana_runtime::ReferenceWorldSpec {
        tiles_per_side: 1,
        seed: 42,
    })
    .unwrap();
    let platform = scene
        .objects
        .iter()
        .find(|o| o.name == "Arrival platform")
        .unwrap();
    let scratch = Scratch::scene(&scene, 1000.);
    let bundle = WorldBundle::open(&scratch.0).unwrap();
    let cell = gana_core::CellCoord { x: 0, z: 0 };
    let mut moved = platform.transform.clone();
    moved.position[0] += 2.;
    let base = WorldChanges::default();
    let mut changed = base.clone();
    changed
        .set_transform(
            &bundle.catalog,
            cell,
            &bundle.store.load(cell).unwrap(),
            platform.id,
            moved,
        )
        .unwrap();
    let mut layers = WorldChangeLayers::new(base.clone(), &bundle).unwrap();
    layers
        .push(
            WorldChangeLayer::new(
                1,
                "Arrival".into(),
                WorldChangePatch::between(&base, &changed),
            )
            .unwrap(),
            &bundle,
        )
        .unwrap();
    let path = scratch.0.join("layers.gana");
    layers.save(&path).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--world")
        .arg(&scratch.0)
        .args(["--world-play", "--world-layers"])
        .arg(path)
        .args(["--smoke-test", "--checkpoint-dir"])
        .arg(scratch.0.join("saves"))
        .args(["--world-id", "2a"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("Streamed checkpoint smoke passed"));
}

#[cfg(windows)]
#[test]
#[ignore = "Requires an interactive Windows OpenGL session"]
fn reference_world_gpu_smoke() {
    let scene = gana_runtime::reference_world(gana_runtime::ReferenceWorldSpec {
        tiles_per_side: 2,
        seed: 42,
    })
    .unwrap();
    let scratch = Scratch::scene(&scene, 1000.);
    let output = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--world")
        .arg(&scratch.0)
        .args(["--world-play", "--smoke-test"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("Streamed gameplay viewport smoke passed")
    );
}

#[test]
fn corrupted_cell_is_reported_by_preview_and_route_check() {
    let scratch = Scratch::world();
    std::fs::write(scratch.0.join("cell_0_0.gana"), b"invalid scene").unwrap();
    let mut preview = WorldPreview::open(&scratch.0).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Err(error) = preview.update([1., 1.]) {
            assert!(error.contains("World cell (0, 0)"), "{error}");
            break;
        }
        assert!(Instant::now() < deadline, "corrupt cell was not reported");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(check_route(&scratch.0, &[[1., 1.]]).is_err());
}

#[test]
fn world_cli_checks_routes_and_rejects_invalid_arguments() {
    let scratch = Scratch::world();
    let player = env!("CARGO_BIN_EXE_gana_player");
    let output = Command::new(player)
        .arg("--world")
        .arg(&scratch.0)
        .args([
            "--world-check",
            "--observer",
            "1",
            "1",
            "--observer",
            "601",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("World stop (601, 1)"));
    for args in [
        vec!["--observer", "NaN", "0"],
        vec!["--world-check", "--world-smoke"],
        vec!["--headless-ticks", "1"],
        vec!["--observer", "1"],
    ] {
        let output = Command::new(player)
            .arg("--world")
            .arg(&scratch.0)
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(!output.stderr.is_empty());
    }
    assert!(check_route(&scratch.0.join("missing"), &[[0., 0.]]).is_err());
}

#[cfg(windows)]
fn profile_rows(stdout: &str) -> Vec<&str> {
    let mut lines = stdout.lines();
    let header = lines
        .find(|line| line.starts_with("frame,cpu_render_ns,"))
        .expect("profile header");
    assert!(header.contains(",shadow_gpu_ns,virtual_prepare_ns,"));
    let count = header.split(',').count();
    let rows: Vec<_> = lines.filter(|line| !line.is_empty()).collect();
    assert!(rows.iter().all(|row| row.split(',').count() == count));
    rows
}

#[cfg(windows)]
#[test]
#[ignore = "Requires an interactive Windows OpenGL session"]
fn dense_vegetation_frame_profile_gpu() {
    dense_vegetation_profile(false);
}

#[cfg(windows)]
#[test]
#[ignore = "Requires an interactive Windows OpenGL session"]
fn moving_vegetation_frame_profile_gpu() {
    dense_vegetation_profile(true);
}

#[cfg(windows)]
fn dense_vegetation_profile(moving: bool) {
    let mut scene = gana_runtime::reference_world(gana_runtime::ReferenceWorldSpec {
        tiles_per_side: 2,
        seed: 42,
    })
    .unwrap();
    let profile = scene.vegetation_profile.as_ref().unwrap();
    let mut settings = profile.settings();
    settings.spacing = 2.;
    settings.density = 1.;
    scene.vegetation_profile = Some(
        gana_core::VegetationProfile::new(settings, profile.species().to_vec(), profile.lod())
            .unwrap(),
    );
    let scratch = Scratch::scene(&scene, 1000.);
    let path = scratch.0.join("dense-profile.gana");
    gana_core::scene_io::save(&path, &scene).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_gana_player"));
    command
        .arg("--scene")
        .arg(path)
        .args(["--profile-frames", "180"]);
    if moving {
        command.args(["--profile-traverse", "300", "0"]);
    }
    let output = command.output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let rows = profile_rows(&stdout);
    assert_eq!(rows.len(), 180);
    let mut peak_visible = 0;
    let mut peak_tested = 0;
    let mut peak_bytes = 0;
    let mut loaded = 0;
    let mut settled = 0;
    let mut gpu_samples = 0;
    let mut settled_cpu = Vec::new();
    let mut settled_gpu = Vec::new();
    let mut first_settled = None;
    let mut late_loads = 0;
    let mut late_cpu = Vec::new();
    let mut late_gpu = Vec::new();
    let mut shadow_gpu_samples = 0;
    for (index, row) in rows.into_iter().enumerate() {
        let columns: Vec<_> = row.split(',').collect();
        assert_eq!(columns.len(), 38);
        let pending = columns[20].parse::<usize>().unwrap();
        let frame_loaded = columns[21].parse::<usize>().unwrap();
        loaded += frame_loaded;
        let tested = columns[22].parse::<usize>().unwrap();
        let visible = columns[23].parse::<usize>().unwrap();
        let bytes = columns[24].parse::<usize>().unwrap();
        assert!(visible <= tested);
        peak_visible = peak_visible.max(visible);
        peak_tested = peak_tested.max(tested);
        peak_bytes = peak_bytes.max(bytes);
        if pending == 0 && visible > 0 {
            first_settled.get_or_insert(index);
            settled += 1;
            settled_cpu.push(columns[18].parse::<u64>().unwrap());
            if !columns[19].is_empty() {
                settled_gpu.push(columns[19].parse::<u64>().unwrap());
            }
        }
        if index >= 120 {
            late_loads += frame_loaded;
            late_cpu.push(columns[18].parse::<u64>().unwrap());
            if !columns[19].is_empty() {
                late_gpu.push(columns[19].parse::<u64>().unwrap());
            }
        }
        gpu_samples += usize::from(!columns[19].is_empty());
        if !columns[25].is_empty() {
            columns[25].parse::<u64>().unwrap();
            shadow_gpu_samples += 1;
        }
    }
    assert!(peak_visible > 1000, "Peak visible {peak_visible}: {stderr}");
    if !moving {
        assert!(settled > 0, "Vegetation did not converge: {stderr}");
    } else {
        assert!(
            late_loads > 0,
            "Traversal did not stream new chunks: {stderr}"
        );
        let reuse_count = stderr
            .lines()
            .find_map(|line| line.strip_prefix("Shadow cache: "))
            .and_then(|line| line.split_once(" reuses, "))
            .and_then(|(count, _)| count.parse::<u64>().ok())
            .expect("shadow cache summary");
        assert!(
            reuse_count > 0,
            "Moving view never reused shadows: {stderr}"
        );
    }
    assert!(gpu_samples > 0, "No GPU samples: {stderr}");
    assert!(shadow_gpu_samples > 0, "No shadow GPU samples: {stderr}");
    assert!(peak_bytes > 0 && loaded > 0);
    let p95 = |values: &mut Vec<u64>| {
        values.sort_unstable();
        values
            .get((values.len() * 95).div_ceil(100).saturating_sub(1))
            .copied()
    };
    println!(
        "Peak visible {peak_visible}, tested {peak_tested}, instance bytes {peak_bytes}, loaded {loaded}, first settled {first_settled:?}, settled frames {settled}, GPU samples {gpu_samples}, settled CPU/GPU p95 ns {:?}/{:?}\n{stderr}",
        p95(&mut settled_cpu), p95(&mut settled_gpu)
    );
    println!(
        "Moving {moving}, final 60 frames loaded {late_loads}, CPU/GPU p95 ns {:?}/{:?}",
        p95(&mut late_cpu),
        p95(&mut late_gpu)
    );
}

#[cfg(windows)]
#[test]
#[ignore = "Requires an interactive Windows OpenGL session"]
fn vegetation_frame_profile_gpu() {
    let scene = gana_runtime::reference_world(gana_runtime::ReferenceWorldSpec {
        tiles_per_side: 2,
        seed: 42,
    })
    .unwrap();
    let scratch = Scratch::scene(&scene, 1000.);
    let path = scratch.0.join("profile.gana");
    gana_core::scene_io::save(&path, &scene).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--scene")
        .arg(path)
        .args(["--profile-frames", "8"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let rows = profile_rows(&stdout);
    assert_eq!(rows.len(), 8, "{stdout}");
    let mut gpu_samples = 0;
    for row in rows {
        let columns: Vec<_> = row.split(',').collect();
        assert_eq!(columns.len(), 38);
        assert!(columns[18].parse::<u64>().unwrap() > 0);
        if !columns[19].is_empty() {
            columns[19].parse::<u64>().unwrap();
            gpu_samples += 1;
        }
    }
    assert!(gpu_samples > 0, "No vegetation GPU samples: {stderr}");
    assert!(stderr.contains("Vegetation ns p50/p95/p99/max"));
    println!("{stdout}\n{stderr}");
}

#[cfg(windows)]
#[test]
#[ignore = "Requires an interactive Windows OpenGL session"]
fn world_frame_profile_gpu() {
    let scratch = Scratch::world();
    let output = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--world")
        .arg(&scratch.0)
        .args(["--observer", "1", "1", "--profile-frames", "8"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let rows = profile_rows(&stdout);
    assert_eq!(rows.len(), 8, "{stdout}");
    let mut gpu_samples = 0;
    let mut mesh_bytes = 0;
    for (frame, row) in rows.iter().enumerate() {
        let columns: Vec<_> = row.split(',').collect();
        assert_eq!(columns.len(), 38);
        assert_eq!(columns[0].parse::<usize>().unwrap(), frame);
        assert!(columns[1].parse::<u64>().unwrap() > 0);
        if !columns[2].is_empty() {
            columns[2].parse::<u64>().unwrap();
            gpu_samples += 1;
        }
        let wall = columns[3].parse::<u64>().unwrap();
        let residency = columns[4].parse::<u64>().unwrap();
        assert!(wall >= columns[1].parse::<u64>().unwrap());
        assert!(wall >= residency);
        for column in &columns[5..19] {
            column.parse::<u64>().unwrap();
        }
        if !columns[19].is_empty() {
            columns[19].parse::<u64>().unwrap();
        }
        for column in &columns[20..25] {
            assert_eq!(column.parse::<u64>().unwrap(), 0);
        }
        if !columns[25].is_empty() {
            columns[25].parse::<u64>().unwrap();
        }
        mesh_bytes += columns[5].parse::<u64>().unwrap();
    }
    assert!(gpu_samples > 0, "No GPU samples: {stdout}");
    assert!(mesh_bytes > 0, "No mesh uploads: {stdout}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("Frame profile ns p50/p95/p99/max"));
    assert!(String::from_utf8_lossy(&output.stderr).contains("World streaming: loaded"));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Shadow cache:"));
    println!("{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
}

#[cfg(windows)]
#[test]
#[ignore = "Requires an interactive Windows OpenGL session"]
fn world_preview_gpu_smoke() {
    let scratch = Scratch::world();
    let output = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--world")
        .arg(&scratch.0)
        .args(["--observer", "1", "1", "--world-smoke"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("World preview smoke passed"));
    let clustered = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--world")
        .arg(&scratch.0)
        .args([
            "--observer",
            "1",
            "1",
            "--world-smoke",
            "--clustered-lighting",
        ])
        .output()
        .unwrap();
    assert!(
        clustered.status.success(),
        "{}",
        String::from_utf8_lossy(&clustered.stderr)
    );
    assert!(
        String::from_utf8_lossy(&clustered.stdout).contains("lighting clustered"),
        "{}",
        String::from_utf8_lossy(&clustered.stderr)
    );
}

#[test]
fn streamed_gameplay_preserves_motion_and_collides_after_cell_changes() {
    let mut scene = Scene {
        player_start: Some(PlayerStart {
            position: [0., 0.01, 0.],
            yaw: 0.,
            pitch: 0.,
        }),
        ..Default::default()
    };
    for (id, position) in [
        (1, [0., -0.5, 0.]),
        (2, [0., 1., 300.]),
        (3, [0., 0., -100.]),
    ] {
        scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: None,
            material: None,
            name: format!("Object {id}"),
            transform: Transform {
                position,
                ..Default::default()
            },
        });
    }
    for (object, half_extents) in [(1, [20., 0.5, 400.]), (2, [2., 1., 3.])] {
        scene.box_colliders.push(BoxCollider {
            object,
            half_extents,
            trigger: false,
            body: None,
        });
    }
    let scratch = Scratch::scene(&scene, 100.);
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    assert!(session.scene().objects.iter().any(|o| o.id == 3));
    session.input().set_key(87, true);
    game.advance_ticks(&mut session, 3900).unwrap();
    let position = session.character().position;
    assert!(position[2] > 296. && position[2] < 297., "{position:?}");
    assert!(session.character().grounded);
    assert!(session.scene().objects.iter().any(|o| o.id == 2));
    assert!(!session.scene().objects.iter().any(|o| o.id == 3));
    assert!(session.water_seconds() > 64.);
}

#[test]
fn streamed_gameplay_rejects_legacy_catalog_and_unsupported_systems() {
    let scratch = Scratch::world();
    let catalog = scratch.0.join("world.gana-catalog");
    let text = std::fs::read_to_string(&catalog)
        .unwrap()
        .replace("gana-world-catalog 2", "gana-world-catalog 1");
    std::fs::write(catalog, text).unwrap();
    assert!(StreamedGame::start(&scratch.0)
        .err()
        .unwrap()
        .contains("Re-export"));
    let scene = Scene {
        visual_graph: Some("unsupported".into()),
        ..Default::default()
    };
    assert!(gana_runtime::PlaySession::validate_streamed_static_scene(&scene).is_err());
}

#[test]
fn streamed_scene_replacement_is_transactional() {
    let scene = Scene::default();
    let mut session =
        gana_runtime::PlaySession::new_with_colliders(&scene, [0., 2., 0.], &[]).unwrap();
    session.advance(0.1).unwrap();
    let position = session.character().position;
    let invalid = Scene {
        box_colliders: vec![BoxCollider {
            object: 999,
            half_extents: [1.; 3],
            trigger: false,
            body: None,
        }],
        ..Default::default()
    };
    assert!(session.replace_streamed_static_scene(&invalid).is_err());
    assert_eq!(session.character().position, position);
    assert!(session.scene().box_colliders.is_empty());
    session.replace_streamed_static_scene(&scene).unwrap();
    assert_eq!(session.character().position, position);
}

#[test]
fn streamed_audio_assets_follow_world_cell_residency() {
    let mut scene = Scene::default();
    for (id, x) in [(1, 1.), (2, 601.)] {
        scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: None,
            material: None,
            name: format!("Speaker {id}"),
            transform: Transform {
                position: [x, 2., 1.],
                ..Default::default()
            },
        });
        scene.audio_emitters.push(gana_core::AudioEmitter {
            object: id,
            clip: 3,
            ..Default::default()
        });
    }
    scene.audio_clips.push(gana_core::SceneAudioClip {
        id: 3,
        clip: gana_core::AudioClip::new(8_000, 1, vec![0.5; 64]).unwrap(),
    });
    let scratch = Scratch::scene(&scene, 100.);
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    assert_eq!(session.scene().audio_emitters[0].object, 1);
    let generation = game.scene_generation();
    game.advance_ticks(&mut session, 2).unwrap();
    assert_eq!(game.scene_generation(), generation);
    session
        .replace_streamed_static_scene(&Scene::default())
        .unwrap();
    assert!(session.scene().audio_emitters.is_empty());
    session.replace_streamed_static_scene(&scene).unwrap();
    assert_eq!(session.scene().audio_emitters.len(), 2);
}

#[test]
fn streamed_dynamic_body_crosses_cells_and_collides_with_destination() {
    let mut scene = Scene::default();
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: None,
        material: None,
        name: "Moving box".into(),
        transform: Transform {
            position: [99.9, 5., 2.],
            ..Default::default()
        },
    });
    scene.box_colliders.push(BoxCollider {
        object: 1,
        half_extents: [0.5; 3],
        trigger: false,
        body: Some(gana_core::BoxBody::default()),
    });
    scene.objects.push(SceneObject {
        id: 2,
        parent: None,
        mesh: None,
        material: None,
        name: "Destination wall".into(),
        transform: Transform {
            position: [103., 5., 2.],
            ..Default::default()
        },
    });
    scene.box_colliders.push(BoxCollider {
        object: 2,
        half_extents: [0.5, 10., 10.],
        trigger: false,
        body: None,
    });
    scene.objects.push(SceneObject {
        id: 3,
        parent: None,
        mesh: None,
        material: None,
        name: "Constraint anchor".into(),
        transform: Transform {
            position: [95., 5., 2.],
            ..Default::default()
        },
    });
    scene.box_colliders.push(BoxCollider {
        object: 3,
        half_extents: [0.5; 3],
        trigger: false,
        body: None,
    });
    scene.box_distance_limits.push(gana_core::BoxDistanceLimit {
        a: 1,
        b: 3,
        min_distance: 2.,
        max_distance: 10.,
    });
    let scratch = Scratch::scene(&scene, 100.);
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    session.set_box_velocity(1, [20., 0., 0.]).unwrap();
    game.advance_ticks(&mut session, 30).unwrap();
    let body = session.box_state(1).unwrap();
    assert!(
        body.position[0] > 100. && body.position[0] < 102.1,
        "{body:?}"
    );
    let migrations = session.streamed_body_migrations().unwrap();
    assert_eq!(migrations.len(), 1);
    assert_eq!(migrations[0].source, gana_core::CellCoord { x: 0, z: 0 });
    assert_eq!(session.distance_limit_diagnostics().len(), 1);
}

#[test]
fn streamed_physics_rejects_motion_beyond_collision_lookahead() {
    let scene = Scene {
        objects: vec![SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Fast box".into(),
            transform: Transform {
                position: [1., 2., 1.],
                ..Default::default()
            },
        }],
        box_colliders: vec![BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(gana_core::BoxBody::default()),
        }],
        ..Default::default()
    };
    let scratch = Scratch::scene(&scene, 100.);
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    session.set_box_velocity(1, [2000., 0., 0.]).unwrap();
    let before = session.box_state(1).unwrap();
    assert!(game
        .sync(&mut session)
        .unwrap_err()
        .contains("collision lookahead budget"));
    assert_eq!(session.box_state(1).unwrap(), before);
}

#[test]
fn streamed_migrating_body_pins_source_and_resumes_after_eviction() {
    let mut scene = Scene {
        player_start: Some(PlayerStart {
            position: [500., 0.1, 1.],
            yaw: std::f32::consts::FRAC_PI_2,
            pitch: 0.,
        }),
        ..Default::default()
    };
    for (id, position, half_extents, body) in [
        (
            1,
            [250., 2., 1.],
            [0.5; 3],
            Some(gana_core::BoxBody::default()),
        ),
        (2, [800., 4., 1.], [0.5, 10., 10.], None),
        (3, [500., -0.5, 1.], [1000., 0.5, 10.], None),
    ] {
        scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: None,
            material: None,
            name: format!("Physics {id}"),
            transform: Transform {
                position,
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: id,
            half_extents,
            trigger: false,
            body,
        });
    }
    let scratch = Scratch::scene(&scene, 100.);
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    session.set_box_velocity(1, [600., 0., 0.]).unwrap();
    game.advance_ticks(&mut session, 60).unwrap();
    let x = session.box_state(1).unwrap().position[0];
    assert!((798. ..800.).contains(&x), "{x}");
    session.input().set_key(87, true);
    game.advance_ticks(&mut session, 1800).unwrap();
    assert!(session.character().position[0] > 640.);
    assert!(session.box_state(1).is_some(), "source must remain pinned");
    session.input().set_key(87, false);
    session.input().set_key(83, true);
    game.advance_ticks(&mut session, 12_000).unwrap();
    assert!(session.box_state(1).is_none());
    let sleeping = session.streamed_body_migrations().unwrap()[0];
    session.input().set_key(83, false);
    session.input().set_key(87, true);
    game.advance_ticks(&mut session, 12_000).unwrap();
    let resumed = session.box_state(1).unwrap();
    assert!((resumed.position[0] - sleeping.position[0]).abs() < 0.1);
    assert_eq!(
        session.streamed_body_migrations().unwrap()[0].source,
        gana_core::CellCoord { x: 2, z: 0 }
    );
}

#[test]
fn streamed_physics_reenters_with_authored_constraints() {
    let mut scene = Scene::default();
    for (id, position) in [(1, [1., 2., 1.]), (2, [3., 2., 1.]), (3, [0., -0.5, 100.])] {
        scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: None,
            material: None,
            name: format!("Physics {id}"),
            transform: Transform {
                position,
                ..Default::default()
            },
        });
    }
    for (object, half_extents, body) in [
        (1, [0.5; 3], Some(gana_core::BoxBody::default())),
        (2, [0.5; 3], None),
        (3, [20., 0.5, 1000.], None),
    ] {
        scene.box_colliders.push(BoxCollider {
            object,
            half_extents,
            trigger: false,
            body,
        });
    }
    scene.box_distance_limits.push(gana_core::BoxDistanceLimit {
        a: 1,
        b: 2,
        min_distance: 1.,
        max_distance: 3.,
    });
    let scratch = Scratch::scene(&scene, 100.);
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    session.input().set_key(87, true);
    game.advance_ticks(&mut session, 6200).unwrap();
    assert!(session.box_state(1).is_none());
    session.input().set_key(87, false);
    session.input().set_key(83, true);
    game.advance_ticks(&mut session, 6200).unwrap();
    assert!(session.box_state(1).is_some());
    assert_eq!(session.distance_limit_diagnostics().len(), 1);
    assert!(session.distance_limit_diagnostics()[0].error.abs() < 0.1);
}

#[test]
fn streamed_vegetation_keeps_global_species_meshes_without_resident_cells() {
    let mut scene = Scene::default();
    let mesh = Mesh::new(
        vec![[-1., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
        vec![[0, 1, 2]],
    )
    .unwrap();
    let id = scene
        .add_asset(MeshAsset::new("Tree".into(), mesh).unwrap())
        .unwrap();
    scene.vegetation_profile = Some(
        gana_core::VegetationProfile::new(
            gana_core::VegetationSettings {
                spacing: 2.,
                density: 1.,
                max_slope_degrees: 45.,
                seed: 7,
            },
            vec![gana_core::VegetationSpecies {
                id: 1,
                weight: 1.,
                scale: [1., 1.],
            }],
            gana_core::VegetationLod::new(3., 6., 9., 0.4, 3).unwrap(),
        )
        .unwrap(),
    );
    scene
        .vegetation_mesh_bindings
        .push(gana_core::VegetationMeshBinding {
            species: 1,
            mesh: id,
        });
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: None,
        material: None,
        name: "Anchor".into(),
        transform: Transform::default(),
    });
    let scratch = Scratch::scene(&scene, 100.);
    let bundle = WorldBundle::open(&scratch.0).unwrap();
    assert_eq!(
        bundle.global.vegetation_mesh_bindings,
        scene.vegetation_mesh_bindings
    );
    assert!(bundle.global.asset(id).is_some());
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    game.advance_ticks(&mut session, 1).unwrap();
    assert!(session.scene().asset(id).is_some());
    let empty = gana_core::WorldSceneCells::combine(&bundle.global, []).unwrap();
    session.replace_streamed_static_scene(&empty).unwrap();
    assert!(session.scene().asset(id).is_some());
    assert!(session
        .prepare_vegetation_batches(&[[0., 0.]], |_, _| 1.)
        .is_ok());
}

#[cfg(windows)]
#[test]
#[ignore = "Requires an interactive Windows OpenGL session"]
fn streamed_checkpoint_gpu_smoke() {
    let mut scene = Scene {
        player_start: Some(PlayerStart {
            position: [4096., 2., 0.],
            yaw: 0.,
            pitch: 0.,
        }),
        ..Default::default()
    };
    let mesh = Mesh::new(
        vec![[-1., -1., 0.], [1., -1., 0.], [0., 1., 0.]],
        vec![[0, 1, 2]],
    )
    .unwrap();
    let asset = scene
        .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
        .unwrap();
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: Some(asset),
        material: None,
        name: "Triangle".into(),
        transform: Transform {
            position: [4096., 3.6, 5.],
            ..Default::default()
        },
    });
    scene
        .particle_emitters
        .push(gana_core::SceneParticleEmitter {
            object: 1,
            seed: 42,
            autostart: true,
            settings: Default::default(),
        });
    scene.audio_clips.push(gana_core::SceneAudioClip {
        id: 1,
        clip: gana_core::AudioClip::new(8000, 1, vec![0.01; 800]).unwrap(),
    });
    scene.audio_emitters.push(gana_core::AudioEmitter {
        object: 1,
        clip: 1,
        looping: true,
        ..Default::default()
    });
    let scratch = Scratch::scene(&scene, 1000.);
    let saves = scratch.0.join("checkpoint-smoke");
    let output = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--world")
        .arg(&scratch.0)
        .args(["--world-play", "--smoke-test", "--checkpoint-dir"])
        .arg(&saves)
        .args(["--world-id", "2a"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("Streamed checkpoint smoke passed"));
    assert!(std::fs::read_dir(saves).unwrap().any(|entry| entry
        .unwrap()
        .path()
        .extension()
        .is_some_and(|ext| ext == "gana-save")));
}

#[cfg(windows)]
#[test]
#[ignore = "Requires an interactive Windows OpenGL session"]
fn streamed_gameplay_gpu_smoke() {
    let mut scene = Scene {
        player_start: Some(PlayerStart {
            position: [4096., 2., 0.],
            yaw: 0.,
            pitch: 0.,
        }),
        ..Default::default()
    };
    let mesh = Mesh::new(
        vec![[-1., -1., 0.], [1., -1., 0.], [0., 1., 0.]],
        vec![[0, 1, 2]],
    )
    .unwrap();
    let asset = scene
        .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
        .unwrap();
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: Some(asset),
        material: None,
        name: "Triangle".into(),
        transform: Transform {
            position: [4096., 3.6, 5.],
            ..Default::default()
        },
    });
    scene
        .particle_emitters
        .push(gana_core::SceneParticleEmitter {
            object: 1,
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
    button.content = UiContent::Button("Play".into());
    button.offset = [20., 20.];
    button.size = [UiLength::Pixels(80.); 2];
    button.color = [1., 0., 0., 1.];
    scene.visual_ui = Some(
        UiDocument {
            nodes: vec![root, button],
        }
        .encode()
        .unwrap(),
    );
    let scratch = Scratch::scene(&scene, 100.);
    let output = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--world")
        .arg(&scratch.0)
        .args(["--world-play", "--smoke-test"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("Streamed gameplay viewport smoke passed")
    );
    scene.point_lights = vec![
        gana_core::PointLight {
            position: [4096., 3.6, 5.],
            radius: 12.,
            intensity: 0.1,
            ..Default::default()
        };
        6
    ];
    let dense = Scratch::scene(&scene, 100.);
    let profile = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--world")
        .arg(&dense.0)
        .args([
            "--world-play",
            "--profile-frames",
            "8",
            "--clustered-lighting",
        ])
        .output()
        .unwrap();
    assert!(
        profile.status.success(),
        "{}",
        String::from_utf8_lossy(&profile.stderr)
    );
    let profile_stdout = String::from_utf8_lossy(&profile.stdout);
    assert!(
        profile_stdout.contains("cluster_upload_ns"),
        "{profile_stdout}"
    );
    assert!(String::from_utf8_lossy(&profile.stderr).contains("Frame profile ns p50/p95/p99/max"));
    let clustered = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--world")
        .arg(&dense.0)
        .args(["--world-play", "--smoke-test", "--clustered-lighting"])
        .output()
        .unwrap();
    assert!(
        clustered.status.success(),
        "{}",
        String::from_utf8_lossy(&clustered.stderr)
    );
    assert!(
        String::from_utf8_lossy(&clustered.stdout)
            .contains("Player lighting: clustered, 6 max lights/cell"),
        "stdout: {} stderr: {}",
        String::from_utf8_lossy(&clustered.stdout),
        String::from_utf8_lossy(&clustered.stderr)
    );
}

#[test]
fn streamed_static_replacement_preserves_trigger_transitions() {
    let mut scene = Scene::default();
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: None,
        material: None,
        name: "Trigger".into(),
        transform: Transform {
            position: [0., 1., 0.],
            ..Default::default()
        },
    });
    scene.box_colliders.push(BoxCollider {
        object: 1,
        half_extents: [2., 2., 2.],
        trigger: true,
        body: None,
    });
    let mut session =
        gana_runtime::PlaySession::new_with_colliders(&scene, [0., 0., 0.], &scene.box_colliders)
            .unwrap();
    let initial = session.drain_trigger_events();
    assert!(initial.iter().any(|e| e.trigger == 1 && e.entered));
    session.replace_streamed_static_scene(&scene).unwrap();
    assert!(session.drain_trigger_events().is_empty());
    session
        .replace_streamed_static_scene(&Scene::default())
        .unwrap();
    let removed = session.drain_trigger_events();
    assert!(removed.iter().any(|e| e.trigger == 1 && !e.entered));
}

#[test]
#[ignore = "Run explicitly to measure static snapshot rebuild cost"]
fn streamed_static_snapshot_rebuild_benchmark() {
    let mut scene = Scene::default();
    for i in 0..256_u64 {
        scene.objects.push(SceneObject {
            id: i + 1,
            parent: None,
            mesh: None,
            material: None,
            name: format!("Box {i}"),
            transform: Transform {
                position: [(i % 16) as f32 * 3., 0., (i / 16) as f32 * 3.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: i + 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: None,
        });
    }
    let mut session =
        gana_runtime::PlaySession::new_with_colliders(&scene, [0., 2., 0.], &scene.box_colliders)
            .unwrap();
    let start = Instant::now();
    for _ in 0..10 {
        session
            .replace_streamed_static_scene(std::hint::black_box(&scene))
            .unwrap();
    }
    println!(
        "Static snapshot rebuild: 256 boxes, 10 iterations, {:.3} ms total, debug_assertions={}",
        start.elapsed().as_secs_f64() * 1000.,
        cfg!(debug_assertions)
    );
}

#[test]
fn streamed_global_graph_ui_and_locale_survive_cell_replacement() {
    use gana_runtime::{
        DataLink, ExecLink, ExecPort, Graph, GraphNode, LocalizationCatalog, NodeKind, PluralForm,
        UiContent, UiDocument, UiInput, UiLength, UiNode,
    };
    let mut catalog = LocalizationCatalog::new("en").unwrap();
    catalog
        .insert("en", "play", PluralForm::Other, "Play".into())
        .unwrap();
    catalog
        .insert("fr", "play", PluralForm::Other, "Jouer".into())
        .unwrap();
    let mut button = UiNode::panel(2, Some(1));
    button.content = UiContent::Button("Play".into());
    button.localization_key = Some("play".into());
    button.size = [UiLength::Pixels(100.); 2];
    let ui = UiDocument {
        nodes: vec![UiNode::panel(1, None), button, UiNode::panel(3, Some(1))],
    };
    let graph = Graph {
        nodes: [
            (1, NodeKind::Start),
            (2, NodeKind::Bool(false)),
            (3, NodeKind::SetUiVisible(3)),
            (4, NodeKind::Tick),
            (5, NodeKind::Number(0.25)),
            (6, NodeKind::SetSunIntensity),
            (7, NodeKind::UiClick(2)),
            (8, NodeKind::Emit(42)),
        ]
        .into_iter()
        .map(|(id, kind)| GraphNode { id, kind })
        .collect(),
        exec: [(1, 3), (4, 6), (7, 8)]
            .into_iter()
            .map(|(from, to)| ExecLink {
                from,
                to,
                port: ExecPort::Next,
            })
            .collect(),
        data: [(2, 3), (5, 6)]
            .into_iter()
            .map(|(from, to)| DataLink { from, to, input: 0 })
            .collect(),
    };
    let scene = Scene {
        visual_graph: Some(graph.encode().unwrap()),
        visual_ui: Some(ui.encode().unwrap()),
        localization_catalog: Some(catalog.encode().unwrap()),
        ..Default::default()
    };
    let scratch = Scratch::scene(&scene, 100.);
    let (_, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    session.set_locale("fr").unwrap();
    session.advance(1. / 60.).unwrap();
    assert_eq!(session.scene().lighting.intensity, 0.25);
    session.ui_mut().unwrap().layout(800., 600.).unwrap();
    session.ui_input(UiInput::FocusNext);
    session.ui_input(UiInput::Activate);
    let mut next = session.scene().clone();
    next.objects.push(SceneObject {
        id: 99,
        parent: None,
        mesh: None,
        material: None,
        name: "New cell".into(),
        transform: Transform::default(),
    });
    session.replace_streamed_static_scene(&next).unwrap();
    assert_eq!(session.locale(), Some("fr"));
    assert_eq!(session.scene().lighting.intensity, 0.25);
    let draws = session.ui_mut().unwrap().layout(800., 600.).unwrap();
    assert!(draws
        .iter()
        .any(|d| d.content == UiContent::Button("Jouer".into())));
    assert!(draws.iter().all(|d| d.id != 3));
    session.advance(1. / 60.).unwrap();
    assert_eq!(session.drain_graph_signals(), vec![42]);
    assert!(session.graph_state().unwrap().ticks() >= 2);
    let mut invalid = next.clone();
    invalid.visual_ui = None;
    assert!(session.replace_streamed_static_scene(&invalid).is_err());
    assert_eq!(session.locale(), Some("fr"));
}

#[test]
fn streamed_graph_rejects_missing_export_objects_and_cinematic_bindings() {
    use gana_runtime::{DataLink, ExecLink, ExecPort, Graph, GraphNode, NodeKind, PlaySession};
    let graph = Graph {
        nodes: vec![
            GraphNode {
                id: 1,
                kind: NodeKind::Start,
            },
            GraphNode {
                id: 2,
                kind: NodeKind::Bool(true),
            },
            GraphNode {
                id: 3,
                kind: NodeKind::SetVisible(99),
            },
        ],
        exec: vec![ExecLink {
            from: 1,
            to: 3,
            port: ExecPort::Next,
        }],
        data: vec![DataLink {
            from: 2,
            to: 3,
            input: 0,
        }],
    };
    let scene = Scene {
        visual_graph: Some(graph.encode().unwrap()),
        ..Default::default()
    };
    assert!(PlaySession::validate_streamed_static_scene(&scene).is_ok());
    let scratch = Scratch::world();
    let destination = scratch.0.join("invalid-export");
    assert!(WorldBundle::export_new(&destination, &scene, 100.).is_err());
    assert!(!destination.exists());
    let mut cinematic = graph;
    cinematic.nodes[2].kind = NodeKind::PlaySceneCinematic;
    cinematic.data.clear();
    let scene = Scene {
        visual_graph: Some(cinematic.encode().unwrap()),
        ..Default::default()
    };
    assert!(PlaySession::validate_streamed_static_scene(&scene).is_ok());
    assert!(
        PlaySession::new_streamed_with_colliders(&scene, [0.; 3], &Default::default()).is_err()
    );
}

#[test]
fn streamed_cinematics_follow_camera_and_keep_player_cells_resident() {
    use gana_runtime::{
        CameraInterpolation, CameraKey, CameraSequence, CinematicTimeline, TimelineEvent,
    };
    let mut scene = Scene::default();
    for (id, x) in [(1, 1.), (2, 1201.), (3, 2401.)] {
        scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: None,
            material: None,
            name: format!("Marker {id}"),
            transform: Transform {
                position: [x, 2., 1.],
                ..Default::default()
            },
        });
    }
    let camera = CameraSequence::new(
        vec![
            CameraKey {
                time: 0.,
                position: [1201., 2., 1.],
                rotation: Default::default(),
                vertical_fov: 60.,
            },
            CameraKey {
                time: 1.,
                position: [2401., 2., 1.],
                rotation: Default::default(),
                vertical_fov: 60.,
            },
        ],
        CameraInterpolation::Linear,
    )
    .unwrap();
    let timeline = CinematicTimeline::new(
        camera,
        vec![TimelineEvent {
            time: 0.5,
            name: "middle".into(),
        }],
        1.,
    )
    .unwrap();
    scene.cinematic_timeline = Some(timeline.encode().unwrap());
    let scratch = Scratch::scene(&scene, 100.);
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    session.start_scene_cinematic(false).unwrap();
    assert!(!game.presentation_ready(&session).unwrap());
    game.advance_ticks(&mut session, 1).unwrap();
    assert!(game.presentation_ready(&session).unwrap());
    assert!(session.scene().objects.iter().any(|o| o.id == 1));
    assert!(session.scene().objects.iter().any(|o| o.id == 2));
    game.advance_ticks(&mut session, 60).unwrap();
    assert!(session.scene().objects.iter().any(|o| o.id == 1));
    assert!(session.scene().objects.iter().any(|o| o.id == 3));
    assert!(!session.scene().objects.iter().any(|o| o.id == 2));
    session.stop_cinematic();
    game.advance_ticks(&mut session, 1).unwrap();
    assert!(!session.scene().objects.iter().any(|o| o.id == 3));
}

#[test]
fn streamed_scene_camera_loads_its_view_and_rejects_global_changes() {
    let mut scene = Scene::default();
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: None,
        material: None,
        name: "Camera target".into(),
        transform: Transform {
            position: [1201., 2., 1.],
            ..Default::default()
        },
    });
    scene.scene_camera = Some(gana_core::SceneCamera {
        position: [1201., 2., 1.],
        yaw: 0.,
        pitch: 0.,
    });
    let scratch = Scratch::scene(&scene, 100.);
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    assert!(session.scene().objects.iter().any(|o| o.id == 1));
    let mut changed = session.scene().clone();
    changed.scene_camera.as_mut().unwrap().position[0] = 0.;
    assert!(session.replace_streamed_static_scene(&changed).is_err());
    assert!(game.sync(&mut session).unwrap());
}

fn object_graph_scene() -> Scene {
    use gana_runtime::{
        DataLink, ExecLink, ExecPort, Graph, GraphNode, NodeKind, UiContent, UiDocument, UiLength,
        UiNode,
    };
    let graph = Graph {
        nodes: [
            (1, NodeKind::Start),
            (2, NodeKind::Bool(false)),
            (3, NodeKind::SetVisible(2)),
            (4, NodeKind::UiClick(11)),
            (5, NodeKind::Bool(true)),
            (6, NodeKind::SetVisible(2)),
            (7, NodeKind::InteractObject(2)),
            (8, NodeKind::Emit(42)),
        ]
        .into_iter()
        .map(|(id, kind)| GraphNode { id, kind })
        .collect(),
        exec: [(1, 3), (4, 6), (7, 8)]
            .into_iter()
            .map(|(from, to)| ExecLink {
                from,
                to,
                port: ExecPort::Next,
            })
            .collect(),
        data: [(2, 3), (5, 6)]
            .into_iter()
            .map(|(from, to)| DataLink { from, to, input: 0 })
            .collect(),
    };
    let mut button = UiNode::panel(11, Some(10));
    button.content = UiContent::Button("Show".into());
    button.size = [UiLength::Pixels(100.); 2];
    let mut scene = Scene {
        player_start: Some(PlayerStart {
            position: [0., 0.01, 0.],
            yaw: 0.,
            pitch: 0.,
        }),
        visual_graph: Some(graph.encode().unwrap()),
        visual_ui: Some(
            UiDocument {
                nodes: vec![UiNode::panel(10, None), button],
            }
            .encode()
            .unwrap(),
        ),
        ..Default::default()
    };
    for (id, position, half_extents) in [
        (1, [0., -0.5, 0.], [20., 0.5, 400.]),
        (2, [0., 1., 300.], [1., 1., 1.]),
    ] {
        scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: None,
            material: None,
            name: format!("Object {id}"),
            transform: Transform {
                position,
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: id,
            half_extents,
            trigger: false,
            body: None,
        });
    }
    scene
}

#[test]
fn streamed_object_visibility_and_interaction_survive_unloading() {
    use gana_runtime::UiInput;
    let scratch = Scratch::scene(&object_graph_scene(), 100.);
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    assert!(!session.object_visible(2));
    assert!(!session.scene().objects.iter().any(|o| o.id == 2));
    session.input().set_key(87, true);
    game.advance_ticks(&mut session, 3900).unwrap();
    assert!(session.scene().objects.iter().any(|o| o.id == 2));
    assert!(!session.object_visible(2));
    session.input().set_key(87, false);
    session.input().set_key(69, true);
    session.advance(1. / 60.).unwrap();
    assert!(session.drain_graph_signals().is_empty());
    session.input().set_key(69, false);
    session.ui_mut().unwrap().layout(800., 600.).unwrap();
    session.ui_input(UiInput::FocusNext);
    session.ui_input(UiInput::Activate);
    session.advance(1. / 60.).unwrap();
    assert!(session.object_visible(2));
    session.input().set_key(69, true);
    session.advance(1. / 60.).unwrap();
    assert_eq!(session.drain_graph_signals(), vec![42]);
    session.input().set_key(69, false);
    session.input().set_key(83, true);
    game.advance_ticks(&mut session, 3900).unwrap();
    assert!(!session.scene().objects.iter().any(|o| o.id == 2));
    assert!(session.object_visible(2));
    session.input().set_key(83, false);
    session.input().set_key(87, true);
    game.advance_ticks(&mut session, 3900).unwrap();
    assert!(session.scene().objects.iter().any(|o| o.id == 2));
    assert!(session.object_visible(2));
}

#[test]
fn streamed_graph_index_rejects_missing_and_stale_records() {
    let scene = object_graph_scene();
    let plan = WorldBundle::plan_export(&scene, 100., false).unwrap();
    let scratch = Scratch::scene(&scene, 100.);
    let actual_bytes: u64 = std::fs::read_dir(&scratch.0)
        .unwrap()
        .map(|entry| entry.unwrap().metadata().unwrap().len())
        .sum();
    assert!(plan.graph_index_bytes > 0);
    assert_eq!(plan.total_bytes().unwrap() as u64, actual_bytes);
    let index = scratch.0.join("world.gana-graph-objects");
    let original = std::fs::read_to_string(&index).unwrap();
    assert!(original.contains("object 2 0 3"));
    std::fs::write(&index, "gana-world-graph-objects 1\n").unwrap();
    assert!(StreamedGame::start(&scratch.0).is_err());
    std::fs::write(&index, original.replace("object 2 0 3", "object 2 0 0")).unwrap();
    assert!(StreamedGame::start(&scratch.0).is_err());
    std::fs::remove_file(index).unwrap();
    assert!(StreamedGame::start(&scratch.0).is_err());
}

#[cfg(windows)]
#[test]
#[ignore = "Requires an interactive Windows OpenGL session"]
fn streamed_graph_visibility_gpu_smoke() {
    use gana_runtime::{DataLink, ExecLink, ExecPort, Graph, GraphNode, NodeKind};
    let mut scene = Scene::default();
    let mesh = Mesh::new(
        vec![[-1., -1., 0.], [1., -1., 0.], [0., 1., 0.]],
        vec![[0, 1, 2]],
    )
    .unwrap();
    let asset = scene
        .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
        .unwrap();
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: Some(asset),
        material: None,
        name: "Triangle".into(),
        transform: Transform {
            position: [0., 3.6, 5.],
            ..Default::default()
        },
    });
    let mut graph = Graph {
        nodes: vec![
            GraphNode {
                id: 1,
                kind: NodeKind::Start,
            },
            GraphNode {
                id: 2,
                kind: NodeKind::Bool(false),
            },
            GraphNode {
                id: 3,
                kind: NodeKind::SetVisible(1),
            },
        ],
        exec: vec![ExecLink {
            from: 1,
            to: 3,
            port: ExecPort::Next,
        }],
        data: vec![DataLink {
            from: 2,
            to: 3,
            input: 0,
        }],
    };
    scene.visual_graph = Some(graph.encode().unwrap());
    let hidden = Scratch::scene(&scene, 100.);
    let launch = |path: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_gana_player"))
            .arg("--world")
            .arg(path)
            .args(["--world-play", "--smoke-test"])
            .output()
            .unwrap()
    };
    let output = launch(&hidden.0);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("did not render visible geometry"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    graph.nodes[1].kind = NodeKind::Bool(true);
    scene.visual_graph = Some(graph.encode().unwrap());
    let visible = Scratch::scene(&scene, 100.);
    let output = launch(&visible.0);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn layer_script_runs_timed_edits_and_checkpoint_round_trips() {
    use gana_player::layer_script::LayerScript;
    use gana_runtime::{
        SaveStore, WorldChangeLayer, WorldChangeLayers, WorldChangePatch, WorldChanges,
    };
    let scene = gana_runtime::reference_world(gana_runtime::ReferenceWorldSpec {
        tiles_per_side: 3,
        seed: 42,
    })
    .unwrap();
    let platform = scene
        .objects
        .iter()
        .find(|o| o.name == "Arrival platform")
        .unwrap();
    let mut moved = platform.transform.clone();
    moved.position[0] += 2.;
    let scratch = Scratch::scene(&scene, 1000.);
    let bundle = WorldBundle::open(&scratch.0).unwrap();
    let cell = gana_core::CellCoord { x: 0, z: 0 };
    let base = WorldChanges::default();
    let mut changed = base.clone();
    changed
        .set_transform(
            &bundle.catalog,
            cell,
            &bundle.store.load(cell).unwrap(),
            platform.id,
            moved.clone(),
        )
        .unwrap();
    let mut initial = WorldChangeLayers::new(base.clone(), &bundle).unwrap();
    initial
        .push(
            WorldChangeLayer::new(
                1,
                "Arrival".into(),
                WorldChangePatch::between(&base, &changed),
            )
            .unwrap(),
            &bundle,
        )
        .unwrap();
    let layer_path = scratch.0.join("layers.gana");
    initial.save(&layer_path).unwrap();
    let script_path = scratch.0.join("play.gana-script");
    let script_text = "gana-layer-script 1\nat 0 edit\ndisable 1\nend\nat 0 expect-disabled 1\nat 1 undo\nat 1 expect-enabled 1\nat 2 redo\nat 2 expect-disabled 1\nat 2 save off\nat 3 edit\nenable 1\nrename 1 New name\nend\nat 4 load off\nat 4 expect-disabled 1\nat 5 edit\nenable 1\nend\n";
    std::fs::write(&script_path, script_text).unwrap();
    let script = LayerScript::decode(script_text).unwrap();
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    let mut active = game.current_world_layers().unwrap();
    let mut history = gana_runtime::WorldLayerHistory::new(8, 1024 * 1024).unwrap();
    let mut transforms = gana_runtime::WorldChangeHistory::new(8).unwrap();
    game.load_world_layers(&layer_path, &mut active, &mut history, &mut transforms)
        .unwrap();
    game.wait_for_session(&mut session).unwrap();
    let mut layers = Some(active);
    let saves = SaveStore::new(scratch.0.join("saves"), 1).unwrap();
    assert!(script
        .run(&mut game, &mut session, &mut layers, 4, Some((&saves, 42)))
        .is_err());
    assert_eq!(
        script
            .run(&mut game, &mut session, &mut layers, 6, Some((&saves, 42)))
            .unwrap(),
        11
    );
    let layers = layers.as_ref().unwrap();
    assert!(layers.layers()[0].enabled());
    assert_eq!(layers.layers()[0].name(), "Arrival");
    let object = session
        .scene()
        .objects
        .iter()
        .find(|o| o.id == platform.id)
        .unwrap();
    assert_eq!(object.transform.position, moved.position);
    let output = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--world")
        .arg(&scratch.0)
        .args(["--world-play", "--headless-ticks", "6", "--world-layers"])
        .arg(&layer_path)
        .arg("--layer-script")
        .arg(&script_path)
        .arg("--checkpoint-dir")
        .arg(scratch.0.join("cli-saves"))
        .args(["--world-id", "2a"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("World layer script: 11 events completed")
    );

    let invalid =
        LayerScript::decode("gana-layer-script 1\nat 0 edit\ndisable 1\nremove 999\nend").unwrap();
    let mut layers = Some(layers.clone());
    let before = layers.as_ref().unwrap().encode().unwrap();
    assert!(invalid
        .run(&mut game, &mut session, &mut layers, 0, None)
        .is_err());
    assert_eq!(layers.as_ref().unwrap().encode().unwrap(), before);
}
