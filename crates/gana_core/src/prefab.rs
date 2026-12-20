//! Reusable scene hierarchies stored independently of a scene.
use crate::{scene_io, Scene, Transform};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

const HEADER: &str = "gana-prefab 1\n";

#[derive(Clone, Debug, PartialEq)]
pub struct Prefab {
    scene: Scene,
}

impl Prefab {
    fn validate(&self) -> Result<(), String> {
        self.scene.hierarchy_order()?;
        self.scene.validate_assets()?;
        if self
            .scene
            .objects
            .iter()
            .filter(|o| o.parent.is_none())
            .count()
            != 1
        {
            return Err("A prefab must contain exactly one root".into());
        }
        Ok(())
    }
    /// Capture a hierarchy with its root at the origin. Child transforms remain local.
    pub fn from_scene(scene: &Scene, root: u64) -> Result<Self, String> {
        let indices = scene.subtree(root)?;
        let mut result = Scene::default();
        let mut meshes = HashSet::new();
        for i in indices {
            let mut object = scene.objects[i].clone();
            if object.id == root {
                object.parent = None;
                object.transform = Transform::default();
            }
            if let Some(mesh) = object.mesh {
                meshes.insert(mesh);
            }
            result.objects.push(object);
        }
        let mut meshes: Vec<_> = meshes.into_iter().collect();
        meshes.sort_unstable();
        for mesh in meshes {
            result.add_asset(scene.asset(mesh).ok_or("Missing prefab mesh")?.clone())?;
            if let Some(source) = scene.asset_sources.iter().find(|s| s.mesh == mesh) {
                result.register_source(mesh, source.path.clone())?;
            }
        }
        let prefab = Self { scene: result };
        prefab.validate()?;
        Ok(prefab)
    }
    /// Insert an independent copy, remapping object IDs and sharing mesh data.
    pub fn instantiate(&self, scene: &mut Scene, transform: Transform) -> Result<u64, String> {
        self.validate()?;
        if !transform
            .position
            .iter()
            .chain(&transform.rotation)
            .chain(&transform.scale)
            .all(|v| v.is_finite())
            || transform
                .scale
                .iter()
                .any(|v| !(0.001..=10_000.).contains(v))
        {
            return Err("Invalid prefab transform".into());
        }
        let count = self.scene.objects.len();
        if scene
            .objects
            .len()
            .checked_add(count)
            .is_none_or(|n| n > 100_000)
        {
            return Err("Scene object limit reached".into());
        }
        let first = scene.next_id().ok_or("No object IDs available")?;
        first
            .checked_add(count as u64 - 1)
            .ok_or("No object IDs available")?;
        let remap: HashMap<_, _> = self
            .scene
            .objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o.id, first + i as u64))
            .collect();
        let mut next = scene.clone();
        for asset in &self.scene.assets {
            next.add_asset(asset.clone())?;
        }
        for source in &self.scene.asset_sources {
            next.register_source(source.mesh, source.path.clone())?;
        }
        let mut root_id = None;
        for object in &self.scene.objects {
            let mut copy = object.clone();
            copy.id = remap[&object.id];
            copy.parent = object.parent.map(|id| remap[&id]);
            if copy.parent.is_none() {
                copy.transform = transform.clone();
                root_id = Some(copy.id);
            }
            next.objects.push(copy);
        }
        next.world_transforms()?;
        next.validate_assets()?;
        *scene = next;
        root_id.ok_or_else(|| "Missing prefab root".into())
    }
    pub fn encode(&self) -> Result<String, String> {
        self.validate()?;
        Ok(format!("{HEADER}{}", scene_io::encode(&self.scene)?))
    }
    pub fn decode(text: &str) -> Result<Self, String> {
        let body = text
            .strip_prefix(HEADER)
            .ok_or("Unsupported prefab format")?;
        let prefab = Self {
            scene: scene_io::decode(body)?,
        };
        prefab.validate()?;
        Ok(prefab)
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        scene_io::save_text(path, &self.encode()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SceneObject;
    fn object(id: u64, parent: Option<u64>, x: f32) -> SceneObject {
        SceneObject {
            id,
            parent,
            mesh: None,
            material: None,
            name: format!("Object {id}"),
            transform: Transform {
                position: [x, 0., 0.],
                ..Transform::default()
            },
        }
    }
    #[test]
    fn prefab_round_trip_and_instances_remap_hierarchy() {
        let mut scene = Scene {
            objects: vec![
                object(7, None, 5.),
                object(9, Some(7), 2.),
                object(11, None, 8.),
            ],
            ..Scene::default()
        };
        let prefab = Prefab::from_scene(&scene, 7).unwrap();
        let prefab = Prefab::decode(&prefab.encode().unwrap()).unwrap();
        let transform = Transform {
            position: [10., 0., 0.],
            ..Transform::default()
        };
        let root = prefab.instantiate(&mut scene, transform.clone()).unwrap();
        let other = prefab.instantiate(&mut scene, transform).unwrap();
        assert_ne!(root, other);
        assert_eq!(scene.objects[4].parent, Some(root));
        assert_eq!(scene.objects[4].transform.position[0], 2.);
        assert_eq!(scene.objects[3].transform.position[0], 10.);
        assert!(scene.world_transforms().is_ok());
    }
    #[test]
    fn invalid_prefabs_and_transforms_leave_scene_unchanged() {
        let mut scene = Scene {
            objects: vec![object(1, None, 0.), object(2, None, 0.)],
            ..Scene::default()
        };
        let text = format!("{HEADER}{}", scene_io::encode(&scene).unwrap());
        assert!(Prefab::decode(&text).is_err());
        let prefab = Prefab::from_scene(&scene, 1).unwrap();
        let before = scene.clone();
        let bad = Transform {
            scale: [0.; 3],
            ..Transform::default()
        };
        assert!(prefab.instantiate(&mut scene, bad).is_err());
        assert_eq!(scene, before);
        assert!(Prefab::decode("gana-prefab 99\n").is_err());
    }
    #[test]
    fn prefab_instances_share_meshes_and_preserve_source_links() {
        let mesh = crate::Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let mut scene = Scene {
            objects: vec![object(1, None, 0.)],
            ..Scene::default()
        };
        let id = scene
            .add_asset(crate::MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        scene.objects[0].mesh = Some(id);
        scene.register_source(id, "triangle.gltf".into()).unwrap();
        let prefab =
            Prefab::decode(&Prefab::from_scene(&scene, 1).unwrap().encode().unwrap()).unwrap();
        let mut target = Scene::default();
        prefab
            .instantiate(&mut target, Transform::default())
            .unwrap();
        prefab
            .instantiate(&mut target, Transform::default())
            .unwrap();
        assert_eq!(target.assets.len(), 1);
        assert_eq!(target.asset_sources.len(), 1);
        assert!(target.objects.iter().all(|o| o.mesh == Some(id)));
    }
}
