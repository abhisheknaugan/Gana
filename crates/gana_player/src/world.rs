//! Standalone inspection of a packaged, asynchronously streamed world.
use gana_core::Scene;
use gana_runtime::{
    StreamConfig, StreamedWorld, WorldBundle, WorldDiagnostics, WorldStreamOptions,
};
use std::path::Path;

pub fn stream_config() -> StreamConfig {
    StreamConfig {
        load_distance: 256.,
        unload_distance: 320.,
        max_resident: 32,
        max_in_flight: 4,
    }
}

pub fn stream_options() -> WorldStreamOptions {
    WorldStreamOptions {
        serialized_cell_bytes: Some(256 * 1024 * 1024),
        estimated_cell_bytes: Some(512 * 1024 * 1024),
        terrain_cache_bytes: Some(128 * 1024 * 1024),
    }
}

/// A read-only presentation snapshot. Cell IO stays in the runtime's worker.
pub struct WorldPreview {
    world: StreamedWorld,
    scene: Scene,
    dirty: bool,
}

impl WorldPreview {
    pub fn open(path: &Path) -> Result<Self, String> {
        let world = StreamedWorld::with_options(
            WorldBundle::open(path)?,
            stream_config(),
            stream_options(),
            None,
        )?;
        let scene = world.snapshot()?;
        Ok(Self {
            world,
            scene,
            dirty: false,
        })
    }

    fn poll_residency(&mut self, observer: [f64; 2]) -> Result<(), String> {
        self.poll_residency_observers(&[observer])
    }

    fn poll_residency_observers(&mut self, observers: &[[f64; 2]]) -> Result<(), String> {
        let update = self.world.update_observers(observers)?;
        self.dirty |= !update.loaded.is_empty() || !update.unloaded.is_empty();
        if let Some((cell, error)) = update.failed.first() {
            return Err(format!("World cell ({}, {}): {error}", cell.x, cell.z));
        }
        Ok(())
    }

    fn refresh_snapshot(&mut self) -> Result<bool, String> {
        let changed = self.dirty;
        if changed {
            self.scene = self.world.snapshot()?;
            self.dirty = false;
        }
        Ok(changed)
    }

    /// Refresh the snapshot only when residency changes.
    pub fn update(&mut self, observer: [f64; 2]) -> Result<bool, String> {
        self.poll_residency(observer)?;
        self.refresh_snapshot()
    }

    fn missing_near(&self, position: [f64; 2]) -> Result<Vec<gana_core::CellCoord>, String> {
        Ok(self
            .world
            .catalog()
            .near(position, 2.)?
            .into_iter()
            .filter(|cell| !self.world.cells().contains_key(cell))
            .collect())
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }
    pub fn diagnostics(&self) -> WorldDiagnostics {
        self.world.diagnostics()
    }
    pub fn start_position(&self) -> [f32; 3] {
        self.scene.player_start.map_or([0., 5., 0.], |s| {
            let mut position = s.position;
            position[1] += 1.6;
            position
        })
    }
}

pub fn check_route(path: &Path, observers: &[[f64; 2]]) -> Result<(), String> {
    let stops: Vec<_> = observers
        .iter()
        .map(|&observer| gana_runtime::WorldTraversalStop {
            observer,
            required_cells: vec![],
            required_objects: vec![],
        })
        .collect();
    let report = gana_runtime::verify_world_traversal(
        WorldBundle::open(path)?,
        stream_config(),
        stream_options(),
        &stops,
        std::time::Duration::from_secs(10),
        true,
        None,
    )?;
    for stop in &report.stops {
        println!(
            "World stop ({}, {}): {} cells, {} bytes, {} excluded, {} errors",
            stop.observer[0],
            stop.observer[1],
            stop.resident_cells,
            stop.peak_estimated_bytes,
            stop.budget_excluded,
            stop.errors.len()
        );
        for error in &stop.errors {
            eprintln!("{error}");
        }
    }
    if !report.is_valid() || report.stops.iter().any(|s| s.budget_excluded != 0) {
        return Err("World traversal failed or exceeded the streaming budget".into());
    }
    Ok(())
}

/// Gameplay for the static subset of a streamed world. Simulation waits while
/// requested cells are loading so the character cannot fall through them.
pub struct StreamedGame {
    preview: WorldPreview,
    pending_install: bool,
    graph_objects: gana_runtime::WorldGraphObjects,
    scene_generation: u64,
    body_owners: Vec<(u64, gana_core::CellCoord, usize)>,
}

impl StreamedGame {
    pub fn start(
        path: &Path,
    ) -> Result<(Self, crate::GamePackage, gana_runtime::PlaySession), String> {
        let preview = WorldPreview::open(path)?;
        if !preview.world.catalog().includes_collider_bounds() {
            return Err(
                "Re-export the world to include collider bounds before using streamed gameplay"
                    .into(),
            );
        }
        gana_runtime::PlaySession::validate_streamed_static_scene(preview.scene())?;
        let graph_objects = match &preview.scene().visual_graph {
            Some(text) => WorldBundle::load_graph_objects(
                path,
                preview.world.catalog(),
                &gana_runtime::Graph::decode(text)?,
            )?,
            None => Default::default(),
        };
        let mut game = Self {
            preview,
            pending_install: true,
            graph_objects,
            scene_generation: 0,
            body_owners: Default::default(),
        };
        let spawn = game
            .preview
            .scene()
            .player_start
            .map_or([0., 2., 0.], |s| s.position);
        game.wait_for_position([f64::from(spawn[0]), f64::from(spawn[2])])?;
        let package = crate::GamePackage {
            scene: game.preview.scene().clone(),
            hlod: Vec::new(),
            behaviors: None,
        };
        gana_runtime::PlaySession::validate_streamed_static_scene(&package.scene)?;
        let ids = game.graph_objects.keys().copied().collect();
        let mut session = package.start_with_world_objects(Some(&ids))?;
        game.wait_for_session(&mut session)?;
        Ok((game, package, session))
    }

    fn poll(&mut self, observers: &[[f64; 2]]) -> Result<bool, String> {
        self.preview.poll_residency_observers(observers)?;
        let diagnostics = self.preview.diagnostics();
        if diagnostics.excluded_cells != 0 {
            return Err("Streamed gameplay exceeded the world residency budget".into());
        }
        if diagnostics.pending_loads != 0 {
            return Ok(false);
        }
        for &position in observers {
            if !self.preview.missing_near(position)?.is_empty() {
                return Err("Required nearby cells exceed the residency limit".into());
            }
        }
        if self.preview.dirty {
            for (&cell, scene) in self.preview.world.cells() {
                for object in &scene.objects {
                    if self
                        .graph_objects
                        .get(&object.id)
                        .is_some_and(|owner| *owner != cell)
                    {
                        return Err(format!(
                            "Graph object {} is in the wrong world cell",
                            object.id
                        ));
                    }
                }
            }
            for (&id, &owner) in &self.graph_objects {
                if let Some(scene) = self.preview.world.cells().get(&owner) {
                    if !scene.objects.iter().any(|object| object.id == id) {
                        return Err(format!(
                            "Graph object {id} is missing from its indexed cell"
                        ));
                    }
                }
            }
        }
        self.pending_install |= self.preview.refresh_snapshot()?;
        Ok(true)
    }

    fn wait_for_position(&mut self, position: [f64; 2]) -> Result<(), String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if self.poll(&[position])? {
                return Ok(());
            }
            if std::time::Instant::now() >= deadline {
                return Err("Timed out loading the streamed gameplay spawn".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn observers(session: &gana_runtime::PlaySession) -> Result<Vec<[f64; 2]>, String> {
        let p = session.character().position;
        if p.iter().any(|v| !v.is_finite() || v.abs() > 100_000.) {
            return Err("Streamed gameplay exceeds the supported local coordinate range".into());
        }
        let mut observers = vec![[f64::from(p[0]), f64::from(p[2])]];
        let camera = session
            .cinematic_pose()?
            .map(|pose| pose.position)
            .or(session.scene_camera_pose()?.map(|pose| pose.position));
        if let Some(camera) = camera {
            if camera.iter().any(|v| !v.is_finite() || v.abs() > 100_000.) {
                return Err("Streamed camera exceeds the supported local coordinate range".into());
            }
            observers.push([f64::from(camera[0]), f64::from(camera[2])]);
        }
        Ok(observers)
    }

    /// Check for a camera cut or movement into an unloaded area after a tick.
    pub fn presentation_ready(&self, session: &gana_runtime::PlaySession) -> Result<bool, String> {
        for observer in Self::observers(session)? {
            if !self.preview.missing_near(observer)?.is_empty() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Return false while loading. Call before each simulation advance.
    pub fn sync(&mut self, session: &mut gana_runtime::PlaySession) -> Result<bool, String> {
        let observers = Self::observers(session)?;
        // Ownership migration is not yet supported. Fail before another tick
        // or eviction can leave a moving body without its collision cell.
        let size = self.preview.world.catalog().cell_size();
        for &(id, owner, index) in &self.body_owners {
            let object = session
                .scene()
                .objects
                .get(index)
                .filter(|o| o.id == id)
                .ok_or("Missing resident dynamic object")?;
            let p = object.transform.position;
            if (f64::from(p[0]) / size).floor() != f64::from(owner.x)
                || (f64::from(p[2]) / size).floor() != f64::from(owner.z)
            {
                return Err(format!(
                    "Dynamic body {id} crossed its source cell; body migration is unsupported"
                ));
            }
        }
        if !self.poll(&observers)? {
            return Ok(false);
        }
        if self.pending_install {
            let indices: std::collections::HashMap<_, _> = self
                .preview
                .scene()
                .objects
                .iter()
                .enumerate()
                .map(|(index, object)| (object.id, index))
                .collect();
            let mut owners = Vec::new();
            for (&owner, cell) in self.preview.world.cells() {
                for collider in cell.box_colliders.iter().filter(|c| c.body.is_some()) {
                    owners.push((
                        collider.object,
                        owner,
                        *indices
                            .get(&collider.object)
                            .ok_or("Missing streamed dynamic object")?,
                    ));
                }
            }
            session.replace_streamed_static_scene(self.preview.scene())?;
            self.body_owners = owners;
            self.pending_install = false;
            self.scene_generation = self.scene_generation.wrapping_add(1);
        }
        Ok(true)
    }

    /// Changes whenever a new resident scene is installed.
    pub fn scene_generation(&self) -> u64 {
        self.scene_generation
    }

    fn wait_for_session(&mut self, session: &mut gana_runtime::PlaySession) -> Result<(), String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !self.sync(session)? {
            if std::time::Instant::now() >= deadline {
                return Err("Timed out loading streamed gameplay cells".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        Ok(())
    }

    /// Advance a fixed number of headless ticks, waiting for required cells.
    pub fn advance_ticks(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        ticks: u32,
    ) -> Result<(), String> {
        for _ in 0..ticks {
            self.wait_for_session(session)?;
            session.advance(1. / 60.)?;
            session.drain_graph_signals();
            session.drain_trigger_events();
            session.drain_cinematic_events();
            session.drain_audio_interactions();
        }
        Ok(())
    }
}
