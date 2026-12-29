//! Standalone scene loading and simulation for packaged games.
use gana_core::{scene_io, Scene};
use gana_runtime::{
    Action, HlodGroup, HlodTree, PlaySession, SceneBehaviorBundle, SimulationLodConfig,
};
use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct GamePackage {
    pub asset_root: PathBuf,
    pub scene: Scene,
    pub hlod: Vec<HlodGroup>,
    pub behaviors: Option<SceneBehaviorBundle>,
    pub virtual_textures: BTreeMap<String, Arc<gana_assets::FileVirtualTexture>>,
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
        let scene = scene_io::load_scene(path)?;
        let asset_root = if path.is_dir() {
            path.to_owned()
        } else {
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .to_owned()
        };
        for reference in scene
            .audio_clips
            .iter()
            .filter_map(|c| c.clip.stream_reference())
        {
            gana_assets::open_scene_audio_stream(reference, &[&asset_root])?;
        }
        let mut virtual_textures = BTreeMap::new();
        if !scene.virtual_texture_bindings.is_empty() {
            let root = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            for resolved in gana_assets::resolve_virtual_texture_bindings(&scene, root)? {
                virtual_textures.insert(resolved.binding.manifest, resolved.source);
            }
        }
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
            asset_root,
            scene,
            hlod,
            behaviors,
            virtual_textures,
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
    fn loads_packaged_virtual_sources_and_rejects_missing_manifests() {
        use gana_core::{
            Material, MaterialTextureChannel, Mesh, MeshAsset, Texture, TextureUsage,
            VirtualTextureBinding, VirtualTextureSource,
        };
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "gana-player-virtual-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&root).unwrap();
        let input = root.join("source.png");
        let image = Texture::new(64, 64, [30, 60, 90, 255].repeat(64 * 64)).unwrap();
        std::fs::write(&input, gana_assets::encode_png_texture(&image)).unwrap();
        gana_assets::build_virtual_texture(&input, &root.join("product"), 32, TextureUsage::Color)
            .unwrap();
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Material::default()], vec![0])
            .unwrap();
        let mut scene = Scene::default();
        let id = scene
            .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        scene
            .set_virtual_texture_binding(VirtualTextureBinding {
                mesh: id,
                material: 0,
                channel: MaterialTextureChannel::BaseColor,
                manifest: "product/pages.gvt".into(),
            })
            .unwrap();
        let level = root.join("main.gana-scene");
        scene_io::save(&level, &scene).unwrap();
        let package = GamePackage::load(&level).unwrap();
        assert_eq!(
            package.virtual_textures["product/pages.gvt"]
                .read_page(0, 0, 0)
                .unwrap()
                .pixels()[..4],
            [30, 60, 90, 255]
        );
        std::fs::remove_file(root.join("product/pages.gvt")).unwrap();
        assert!(GamePackage::load(&level).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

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
            asset_root: PathBuf::from("."),
            scene: Scene::default(),
            hlod: vec![],
            behaviors: None,
            virtual_textures: BTreeMap::new(),
        };
        let mut session = package.start().unwrap();
        session.advance(1. / 60.).unwrap();
    }
}

pub mod layer_script;
pub mod streamed_hlod;
pub mod world;
