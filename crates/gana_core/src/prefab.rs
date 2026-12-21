//! Reusable scene hierarchies stored independently of a scene.
use crate::{scene_io, Scene, Transform};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

const HEADER: &str = "gana-prefab 1\n";

/// A linked instance keeps the last applied values for each editable property.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrefabMember {
    pub template: u64,
    pub object: u64,
    pub parent: Option<u64>,
    pub baseline: [u64; 5],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrefabLink {
    pub root: u64,
    pub path: String,
    /// Parent-first template IDs and their corresponding scene objects.
    pub members: Vec<PrefabMember>,
}

fn hash(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(0xcbf29ce484222325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    })
}

pub(crate) fn collider_hash(collider: Option<&crate::BoxCollider>) -> u64 {
    match collider {
        None => hash([0]),
        Some(c) => hash(
            std::iter::once(1)
                .chain([u8::from(c.trigger)])
                .chain(
                    c.half_extents
                        .iter()
                        .flat_map(|v| v.to_bits().to_le_bytes()),
                )
                .chain(c.body.into_iter().flat_map(|b| {
                    [b.mass, b.restitution, b.friction]
                        .into_iter()
                        .flat_map(|v| v.to_bits().to_le_bytes())
                })),
        ),
    }
}

fn property_hashes(object: &crate::SceneObject, collider: Option<&crate::BoxCollider>) -> [u64; 5] {
    let transform = object
        .transform
        .position
        .iter()
        .chain(&object.transform.rotation)
        .chain(&object.transform.scale)
        .flat_map(|v| v.to_bits().to_le_bytes());
    let mesh = object.mesh.unwrap_or(0).to_le_bytes();
    let material = object.material.map_or_else(
        || vec![0],
        |m| {
            let mut bytes: Vec<u8> = std::iter::once(1)
                .chain(
                    m.factors()
                        .into_iter()
                        .flat_map(|v| v.to_bits().to_le_bytes()),
                )
                .collect();
            if m.emissive != [0.; 3] {
                bytes.push(0xfd);
                bytes.extend(
                    m.emissive
                        .into_iter()
                        .flat_map(|v| v.to_bits().to_le_bytes()),
                );
            }
            bytes
        },
    );
    [
        hash(object.name.bytes()),
        hash(transform),
        hash(mesh),
        hash(material),
        collider_hash(collider),
    ]
}

fn scene_hashes(object: &crate::SceneObject, scene: &Scene) -> [u64; 5] {
    property_hashes(
        object,
        scene.box_colliders.iter().find(|c| c.object == object.id),
    )
}

impl Scene {
    pub(crate) fn validate_prefab_links(&self) -> Result<(), String> {
        let objects: HashSet<_> = self.objects.iter().map(|o| o.id).collect();
        let mut owned = HashSet::new();
        for link in &self.prefab_links {
            if link.path.trim().is_empty()
                || link.path.len() > 4096
                || link.path.contains('\0')
                || link.members.is_empty()
            {
                return Err("Invalid prefab link".into());
            }
            let mut templates = HashSet::new();
            for (i, member) in link.members.iter().enumerate() {
                if member.template == 0
                    || !templates.insert(member.template)
                    || !objects.contains(&member.object)
                    || !owned.insert(member.object)
                    || (i == 0 && (member.object != link.root || member.parent.is_some()))
                    || (i > 0
                        && !member
                            .parent
                            .is_some_and(|p| templates.contains(&p) && p != member.template))
                {
                    return Err("Invalid prefab member".into());
                }
            }
        }
        Ok(())
    }
    /// Remove links whose members were deleted. Remaining objects become independent.
    pub fn prune_prefab_links(&mut self) {
        let objects: HashSet<_> = self.objects.iter().map(|o| o.id).collect();
        self.prefab_links
            .retain(|l| l.members.iter().all(|m| objects.contains(&m.object)));
    }
    pub fn prefab_link_for(&self, object: u64) -> Option<&PrefabLink> {
        self.prefab_links
            .iter()
            .find(|l| l.members.iter().any(|m| m.object == object))
    }
    /// Count modified properties, excluding the root transform which controls placement.
    pub fn prefab_override_count(&self, root: u64) -> Result<usize, String> {
        let link = self
            .prefab_links
            .iter()
            .find(|l| l.root == root)
            .ok_or("Missing prefab link")?;
        let objects: HashMap<_, _> = self.objects.iter().map(|o| (o.id, o)).collect();
        let mut count = 0;
        for member in &link.members {
            let hashes = scene_hashes(
                objects.get(&member.object).ok_or("Missing prefab object")?,
                self,
            );
            count += (0..5)
                .filter(|&i| !(member.object == root && i == 1) && hashes[i] != member.baseline[i])
                .count();
        }
        Ok(count)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prefab {
    scene: Scene,
}

impl Prefab {
    fn validate(&self) -> Result<(), String> {
        if !self.scene.prefab_links.is_empty() {
            return Err("Nested prefab links are not supported".into());
        }
        self.scene.hierarchy_order()?;
        self.scene.validate_assets()?;
        self.scene.validate_box_colliders()?;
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
            if let Some(collider) = scene.box_colliders.iter().find(|c| c.object == object.id) {
                result.box_colliders.push(*collider);
            }
            if object.id == root {
                object.parent = None;
                object.transform = Transform::default();
            }
            if let Some(mesh) = object.mesh {
                meshes.insert(mesh);
            }
            result.objects.push(object);
        }
        let chains: Vec<_> = scene
            .lod_chains
            .iter()
            .filter(|c| meshes.contains(&c.base))
            .cloned()
            .collect();
        for chain in &chains {
            meshes.extend(chain.levels.iter().map(|l| l.mesh));
        }
        let mut meshes: Vec<_> = meshes.into_iter().collect();
        meshes.sort_unstable();
        for mesh in meshes {
            result.add_asset(scene.asset(mesh).ok_or("Missing prefab mesh")?.clone())?;
            if let Some(source) = scene.asset_sources.iter().find(|s| s.mesh == mesh) {
                result.register_source(mesh, source.path.clone())?;
            }
        }
        for chain in chains {
            result.add_lod_chain(chain)?;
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
        for chain in &self.scene.lod_chains {
            next.add_lod_chain(chain.clone())?;
        }
        for source in &self.scene.asset_sources {
            next.register_source(source.mesh, source.path.clone())?;
        }
        for collider in &self.scene.box_colliders {
            next.box_colliders.push(crate::BoxCollider {
                object: remap[&collider.object],
                ..*collider
            });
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
        next.validate_box_colliders()?;
        *scene = next;
        root_id.ok_or_else(|| "Missing prefab root".into())
    }
    /// Place a copy linked to a prefab file for later explicit synchronization.
    pub fn instantiate_linked(
        &self,
        scene: &mut Scene,
        transform: Transform,
        path: String,
    ) -> Result<u64, String> {
        let mut next = scene.clone();
        let first = next.next_id().ok_or("No object IDs available")?;
        let root = self.instantiate(&mut next, transform)?;
        let order = self.scene.hierarchy_order()?;
        let members = order
            .into_iter()
            .map(|(i, _)| {
                let object = &self.scene.objects[i];
                PrefabMember {
                    template: object.id,
                    object: first + i as u64,
                    parent: object.parent,
                    baseline: scene_hashes(object, &self.scene),
                }
            })
            .collect();
        next.prefab_links.push(PrefabLink {
            root,
            path,
            members,
        });
        next.validate_prefab_links()?;
        *scene = next;
        Ok(root)
    }
    /// Update unchanged properties from the file. Revert also replaces local overrides.
    /// Hierarchy changes require a new instance in this version.
    pub fn sync_linked(&self, scene: &mut Scene, root: u64, revert: bool) -> Result<usize, String> {
        self.validate()?;
        let link_index = scene
            .prefab_links
            .iter()
            .position(|l| l.root == root)
            .ok_or("Missing prefab link")?;
        let link = &scene.prefab_links[link_index];
        let templates: HashMap<_, _> = self.scene.objects.iter().map(|o| (o.id, o)).collect();
        let mapping: HashMap<_, _> = link
            .members
            .iter()
            .map(|m| (m.template, m.object))
            .collect();
        if templates.len() != mapping.len()
            || link.members.iter().any(|m| {
                templates
                    .get(&m.template)
                    .is_none_or(|o| o.parent != m.parent)
            })
        {
            return Err("Prefab hierarchy changed -- place a new instance".into());
        }
        let mut next = scene.clone();
        let indices: HashMap<_, _> = next
            .objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o.id, i))
            .collect();
        for member in &link.members {
            let object = next
                .objects
                .get(*indices.get(&member.object).ok_or("Missing prefab object")?)
                .ok_or("Missing prefab object")?;
            if let Some(parent) = member.parent {
                if object.parent != mapping.get(&parent).copied() {
                    return Err(
                        "Prefab member was reparented -- restore its parent before syncing".into(),
                    );
                }
            }
        }
        for asset in &self.scene.assets {
            next.add_asset(asset.clone())?;
        }
        for chain in &self.scene.lod_chains {
            next.add_lod_chain(chain.clone())?;
        }
        for source in &self.scene.asset_sources {
            next.register_source(source.mesh, source.path.clone())?;
        }
        let mut preserved = 0;
        for member in &mut next.prefab_links[link_index].members {
            let template = templates[&member.template];
            let collider = next
                .box_colliders
                .iter()
                .find(|c| c.object == member.object)
                .copied();
            let object = &mut next.objects[indices[&member.object]];
            let current = property_hashes(object, collider.as_ref());
            let keep = |i: usize| !revert && current[i] != member.baseline[i];
            if keep(0) {
                preserved += 1;
            } else {
                object.name = template.name.clone();
            }
            if member.object != root {
                if keep(1) {
                    preserved += 1;
                } else {
                    object.transform = template.transform.clone();
                }
            }
            if keep(2) {
                preserved += 1;
            } else {
                object.mesh = template.mesh;
            }
            if keep(3) {
                preserved += 1;
            } else {
                object.material = template.material;
            }
            if keep(4) {
                preserved += 1;
            } else {
                next.box_colliders.retain(|c| c.object != member.object);
                if let Some(collider) = self
                    .scene
                    .box_colliders
                    .iter()
                    .find(|c| c.object == member.template)
                {
                    next.box_colliders.push(crate::BoxCollider {
                        object: member.object,
                        ..*collider
                    });
                }
            }
            member.baseline = scene_hashes(template, &self.scene);
        }
        next.world_transforms()?;
        next.validate_assets()?;
        next.validate_prefab_links()?;
        *scene = next;
        Ok(preserved)
    }
    /// Build an updated prefab from a linked instance, retaining template IDs.
    /// Reject stale source files and structural edits to avoid overwriting changes.
    pub fn apply_linked(&self, scene: &Scene, root: u64) -> Result<Self, String> {
        self.validate()?;
        scene.validate_prefab_links()?;
        let link = scene
            .prefab_links
            .iter()
            .find(|l| l.root == root)
            .ok_or("Missing prefab link")?;
        let templates: HashMap<_, _> = self.scene.objects.iter().map(|o| (o.id, o)).collect();
        if templates.len() != link.members.len()
            || link.members.iter().any(|m| {
                templates.get(&m.template).is_none_or(|o| {
                    o.parent != m.parent || scene_hashes(o, &self.scene) != m.baseline
                })
            })
        {
            return Err("Prefab source changed -- sync before applying overrides".into());
        }
        let mapping: HashMap<_, _> = link
            .members
            .iter()
            .map(|m| (m.template, m.object))
            .collect();
        let objects: HashMap<_, _> = scene.objects.iter().map(|o| (o.id, o)).collect();
        let mut captured = scene.clone();
        captured.prefab_links.clear();
        captured.objects.clear();
        captured.box_colliders.clear();
        for member in &link.members {
            let mut object = (*objects.get(&member.object).ok_or("Missing prefab object")?).clone();
            if member
                .parent
                .is_some_and(|p| object.parent != mapping.get(&p).copied())
            {
                return Err(
                    "Prefab member was reparented -- restore its parent before applying".into(),
                );
            }
            object.id = member.template;
            if let Some(collider) = scene
                .box_colliders
                .iter()
                .find(|c| c.object == member.object)
            {
                captured.box_colliders.push(crate::BoxCollider {
                    object: member.template,
                    ..*collider
                });
            }
            object.parent = member.parent;
            if member.object == root {
                object.transform = templates[&member.template].transform.clone();
            }
            captured.objects.push(object);
        }
        Self::from_scene(&captured, link.members[0].template)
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
    fn linked_prefabs_preserve_overrides_and_round_trip() {
        let source = Scene {
            objects: vec![object(7, None, 0.), object(9, Some(7), 2.)],
            ..Scene::default()
        };
        let prefab = Prefab::from_scene(&source, 7).unwrap();
        let mut scene = Scene::default();
        let first = prefab
            .instantiate_linked(&mut scene, Transform::default(), "tree.gana-prefab".into())
            .unwrap();
        let second = prefab
            .instantiate_linked(
                &mut scene,
                Transform {
                    position: [10., 0., 0.],
                    ..Transform::default()
                },
                "tree.gana-prefab".into(),
            )
            .unwrap();
        scene
            .objects
            .iter_mut()
            .find(|o| o.id == first + 1)
            .unwrap()
            .name = "New branch".into();
        assert_eq!(scene.prefab_override_count(first).unwrap(), 1);
        let updated = prefab.apply_linked(&scene, first).unwrap();
        assert!(updated.apply_linked(&scene, first).is_err());
        scene
            .objects
            .iter_mut()
            .find(|o| o.id == second + 1)
            .unwrap()
            .name = "Local branch".into();
        assert_eq!(updated.sync_linked(&mut scene, second, false).unwrap(), 1);
        assert_eq!(
            scene
                .objects
                .iter()
                .find(|o| o.id == second + 1)
                .unwrap()
                .name,
            "Local branch"
        );
        updated.sync_linked(&mut scene, second, true).unwrap();
        assert_eq!(
            scene
                .objects
                .iter()
                .find(|o| o.id == second + 1)
                .unwrap()
                .name,
            "New branch"
        );
        assert_eq!(scene.prefab_override_count(second).unwrap(), 0);
        assert_eq!(
            scene
                .objects
                .iter()
                .find(|o| o.id == second)
                .unwrap()
                .transform
                .position,
            [10., 0., 0.]
        );
        assert_eq!(
            scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
            scene
        );
    }
    #[test]
    fn linked_prefab_rejects_changed_hierarchy_atomically() {
        let source = Scene {
            objects: vec![object(1, None, 0.), object(2, Some(1), 1.)],
            ..Scene::default()
        };
        let prefab = Prefab::from_scene(&source, 1).unwrap();
        let mut scene = Scene::default();
        let root = prefab
            .instantiate_linked(&mut scene, Transform::default(), "a.prefab".into())
            .unwrap();
        let mut changed = source.clone();
        changed.objects.push(object(3, Some(1), 3.));
        let changed = Prefab::from_scene(&changed, 1).unwrap();
        let before = scene.clone();
        assert!(changed.sync_linked(&mut scene, root, false).is_err());
        assert_eq!(scene, before);
        scene.objects.pop();
        scene.prune_prefab_links();
        assert!(scene.prefab_links.is_empty());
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
