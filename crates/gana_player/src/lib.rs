//! Standalone scene loading and simulation for packaged games.
use gana_core::{scene_io, Scene};
use gana_runtime::{
    Action, HlodGroup, HlodTree, PlaySession, SceneBehaviorBundle, SimulationLodConfig,
};
use std::{
    io::Read,
    path::{Path, PathBuf},
};

pub struct GamePackage {
    pub scene: Scene,
    pub hlod: Vec<HlodGroup>,
    pub behaviors: Option<SceneBehaviorBundle>,
}

fn read_bounded(path: &Path, limit: usize) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut text = String::new();
    file.take(limit as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if text.len() > limit {
        return Err(format!("{} exceeds the size limit", path.display()));
    }
    Ok(text)
}

pub fn packaged_scene_path(executable: &Path) -> Result<PathBuf, String> {
    Ok(executable
        .parent()
        .and_then(Path::parent)
        .ok_or("Invalid player location")?
        .join("assets")
        .join("main.gana-scene"))
}

impl GamePackage {
    pub fn load(path: &Path) -> Result<Self, String> {
        let scene = scene_io::decode(&read_bounded(path, scene_io::MAX_SCENE_BYTES)?)?;
        if let Some(text) = &scene.localization_catalog {
            gana_runtime::LocalizationCatalog::decode(text)?;
        }
        if let Some(text) = &scene.cinematic_timeline {
            gana_runtime::CinematicTimeline::decode(text)?;
        }
        let hlod_path = path.with_extension("gana-hlod");
        let hlod = if hlod_path.try_exists().map_err(|e| e.to_string())? {
            HlodTree::decode(&scene, &read_bounded(&hlod_path, 2 * 1024 * 1024)?)?
        } else {
            Vec::new()
        };
        let behavior_path = path.with_extension("gana-ai");
        let behaviors = if behavior_path.try_exists().map_err(|e| e.to_string())? {
            Some(SceneBehaviorBundle::load(&behavior_path, &scene)?)
        } else {
            None
        };
        Ok(Self {
            scene,
            hlod,
            behaviors,
        })
    }

    pub fn start(&self) -> Result<PlaySession, String> {
        self.start_with_world_objects(None)
    }

    pub(crate) fn start_with_world_objects(
        &self,
        objects: Option<&std::collections::HashSet<u64>>,
    ) -> Result<PlaySession, String> {
        let spawn =
            if let Some(start) = self.scene.player_start {
                start.validate()?;
                start.position
            } else {
                let mut point = [0., 2., 0.];
                let world = self.scene.world_transforms()?;
                if let Some((index, field)) =
                    self.scene.objects.iter().enumerate().find_map(|(i, o)| {
                        o.mesh.and_then(|id| self.scene.terrain(id)).map(|f| (i, f))
                    })
                {
                    let height = field.surface_at(0., 0.).ok_or("Invalid terrain center")?.0;
                    point = world[index].point([0., height, 0.]);
                    point[1] += 0.05;
                }
                point
            };
        let mut play = match objects {
            Some(ids) => PlaySession::new_streamed_with_colliders(&self.scene, spawn, ids)?,
            None => PlaySession::new_with_colliders(&self.scene, spawn, &self.scene.box_colliders)?,
        };
        for (key, action) in [
            (65, Action::Left),
            (68, Action::Right),
            (87, Action::Forward),
            (83, Action::Back),
            (32, Action::Jump),
            (69, Action::Interact),
        ] {
            play.input().bind(key, action);
        }
        let (yaw, pitch) = self
            .scene
            .player_start
            .map_or((0., 0.), |s| (s.yaw, s.pitch));
        play.set_view_direction(yaw, pitch)?;
        if let Some(bundle) = &self.behaviors {
            play.attach_scene_behavior_bundle(bundle, SimulationLodConfig::default(), 4096)?;
        }
        Ok(play)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_packaged_scene_relative_to_executable() {
        assert_eq!(
            packaged_scene_path(Path::new("game/bin/player.exe")).unwrap(),
            PathBuf::from("game/assets/main.gana-scene")
        );
        assert!(packaged_scene_path(Path::new("player.exe")).is_err());
    }

    #[test]
    fn bounded_reader_rejects_oversized_and_invalid_utf8() {
        let path = std::env::temp_dir().join(format!("gana-player-reader-{}", std::process::id()));
        std::fs::write(&path, b"12345").unwrap();
        assert!(read_bounded(&path, 4).is_err());
        assert_eq!(read_bounded(&path, 5).unwrap(), "12345");
        std::fs::write(&path, [0xff]).unwrap();
        assert!(read_bounded(&path, 5).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn starts_authored_scene_and_advances() {
        let package = GamePackage {
            scene: Scene::default(),
            hlod: vec![],
            behaviors: None,
        };
        let mut session = package.start().unwrap();
        session.advance(1. / 60.).unwrap();
    }
}

pub mod layer_script;
pub mod streamed_hlod;
pub mod world;
