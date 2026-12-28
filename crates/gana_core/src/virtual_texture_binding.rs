//! Portable scene references to virtual texture products.
use crate::{Scene, TextureUsage};
use std::collections::{BTreeSet, HashMap};

/// Material channel order matches the runtime's texture units.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum MaterialTextureChannel {
    BaseColor,
    Normal,
    MetallicRoughness,
    Emissive,
    Occlusion,
}

impl MaterialTextureChannel {
    pub fn usage(self) -> TextureUsage {
        match self {
            Self::BaseColor | Self::Emissive => TextureUsage::Color,
            Self::Normal => TextureUsage::Normal,
            Self::MetallicRoughness | Self::Occlusion => TextureUsage::Data,
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(index: u8) -> Option<Self> {
        match index {
            0 => Some(Self::BaseColor),
            1 => Some(Self::Normal),
            2 => Some(Self::MetallicRoughness),
            3 => Some(Self::Emissive),
            4 => Some(Self::Occlusion),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VirtualTextureBinding {
    pub mesh: u64,
    pub material: u32,
    pub channel: MaterialTextureChannel,
    /// Slash-separated path to a manifest, relative to the project root.
    pub manifest: String,
}

impl VirtualTextureBinding {
    pub(crate) fn key(&self) -> (u64, u32, MaterialTextureChannel) {
        (self.mesh, self.material, self.channel)
    }

    fn valid_path(&self) -> bool {
        let path = &self.manifest;
        !path.is_empty()
            && path.len() <= 4096
            && !path.chars().any(char::is_control)
            && !path.contains(['\\', ':', '\0'])
            && path
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..")
            && path.to_ascii_lowercase().ends_with(".gvt")
    }
}

impl Scene {
    fn validate_virtual_binding_slot(
        binding: &VirtualTextureBinding,
        slots: usize,
    ) -> Result<(), String> {
        if binding.material as usize >= slots {
            return Err("Missing virtual texture material slot".into());
        }
        if !binding.valid_path() {
            return Err("Virtual texture manifest must be a project-relative .gvt path".into());
        }
        Ok(())
    }

    /// Validate one proposed binding against the mesh and path rules.
    pub fn validate_virtual_texture_binding(
        &self,
        binding: &VirtualTextureBinding,
    ) -> Result<(), String> {
        let mesh = self
            .asset(binding.mesh)
            .ok_or("Missing virtual texture mesh")?;
        Self::validate_virtual_binding_slot(binding, mesh.mesh.materials().len())
    }

    pub fn validate_virtual_texture_bindings(&self) -> Result<(), String> {
        if self.virtual_texture_bindings.is_empty() {
            return Ok(());
        }
        let slots: HashMap<_, _> = self
            .assets
            .iter()
            .map(|asset| (asset.id, asset.mesh.materials().len()))
            .collect();
        let mut keys = BTreeSet::new();
        for binding in &self.virtual_texture_bindings {
            Self::validate_virtual_binding_slot(
                binding,
                *slots
                    .get(&binding.mesh)
                    .ok_or("Missing virtual texture mesh")?,
            )?;
            if !keys.insert(binding.key()) {
                return Err("Duplicate virtual texture channel binding".into());
            }
        }
        Ok(())
    }

    /// Replace one channel binding atomically. Product IO is handled by the asset layer.
    pub fn set_virtual_texture_binding(
        &mut self,
        binding: VirtualTextureBinding,
    ) -> Result<(), String> {
        self.validate_virtual_texture_binding(&binding)?;
        self.virtual_texture_bindings
            .retain(|old| old.key() != binding.key());
        self.virtual_texture_bindings.push(binding);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{scene_io, Material, Mesh, MeshAsset};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn asset(size: f32, material: bool) -> MeshAsset {
        let mut mesh =
            Mesh::new(vec![[0.; 3], [size, 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]]).unwrap();
        if material {
            mesh = mesh
                .with_materials(vec![Material::default()], vec![0])
                .unwrap();
        }
        MeshAsset::new("Triangle".into(), mesh).unwrap()
    }

    fn binding(mesh: u64) -> VirtualTextureBinding {
        VirtualTextureBinding {
            mesh,
            material: 0,
            channel: MaterialTextureChannel::BaseColor,
            manifest: "textures/rock/pages.gvt".into(),
        }
    }

    #[test]
    fn virtual_bindings_round_trip_in_scene_and_bundle() {
        let mut scene = Scene::default();
        let mesh = scene.add_asset(asset(1., true)).unwrap();
        scene.set_virtual_texture_binding(binding(mesh)).unwrap();
        let text = scene_io::encode(&scene).unwrap();
        assert!(text.starts_with("gana-scene 63\n"));
        assert_eq!(scene_io::decode(&text).unwrap(), scene);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "gana-virtual-binding-{}-{nonce}",
            std::process::id()
        ));
        scene_io::save_bundle(&dir, &scene).unwrap();
        assert_eq!(scene_io::load_bundle(&dir).unwrap(), scene);
        scene_io::update_bundle(&dir, &scene).unwrap();
        assert_eq!(scene_io::load_bundle(&dir).unwrap(), scene);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_bindings_are_rejected_without_changing_scene() {
        let mut scene = Scene::default();
        let mesh = scene.add_asset(asset(1., true)).unwrap();
        scene.set_virtual_texture_binding(binding(mesh)).unwrap();
        let before = scene.clone();
        for path in [
            "",
            "../pages.gvt",
            "/pages.gvt",
            "C:/pages.gvt",
            "a\\pages.gvt",
            "a//pages.gvt",
            "a/../pages.gvt",
            "a.png",
        ] {
            assert!(scene
                .set_virtual_texture_binding(VirtualTextureBinding {
                    manifest: path.into(),
                    ..binding(mesh)
                })
                .is_err());
            assert_eq!(scene, before);
        }
        assert!(scene
            .set_virtual_texture_binding(VirtualTextureBinding {
                material: 1,
                ..binding(mesh)
            })
            .is_err());
        assert!(scene.set_virtual_texture_binding(binding(0)).is_err());
        assert_eq!(scene, before);
        scene.virtual_texture_bindings.push(binding(mesh));
        assert!(scene_io::encode(&scene).is_err());
        scene.virtual_texture_bindings.pop();
        let text = scene_io::encode(&scene).unwrap();
        let duplicate = text
            .lines()
            .find(|line| line.starts_with("virtual-texture "))
            .unwrap();
        assert!(scene_io::decode(&format!("{text}{duplicate}\n")).is_err());
        assert!(
            scene_io::decode(&text.replace("virtual-texture ", "virtual-texture invalid "))
                .is_err()
        );
    }

    #[test]
    fn reimport_remaps_bindings_and_protects_referenced_meshes() {
        let mut scene = Scene::default();
        let mesh = scene.add_asset(asset(1., true)).unwrap();
        let source = scene.register_source(mesh, "model.obj".into()).unwrap();
        scene.set_virtual_texture_binding(binding(mesh)).unwrap();
        assert!(scene.remove_unreferenced_mesh(mesh, &[]).is_err());
        assert!(scene.mesh_usage().unwrap()[0].virtual_textures);
        let before = scene.clone();
        assert!(scene
            .reimport_source(source, asset(2., false), "model.obj".into())
            .is_err());
        assert_eq!(scene, before);
        let next = asset(2., true);
        let id = next.id;
        scene
            .reimport_source(source, next, "model.obj".into())
            .unwrap();
        assert_eq!(scene.virtual_texture_bindings[0].mesh, id);
        scene.validate_virtual_texture_bindings().unwrap();
    }
}
