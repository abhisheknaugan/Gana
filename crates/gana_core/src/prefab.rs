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
    pub baseline: [u64; 9],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrefabLink {
    pub root: u64,
    pub path: String,
    /// Parent-first template IDs and their corresponding scene objects.
    pub members: Vec<PrefabMember>,
}

/// Template IDs affected by a linked prefab synchronization.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrefabSyncPreview {
    pub added: Vec<u64>,
    pub reparented: Vec<u64>,
    pub removed: Vec<u64>,
    pub preserved_overrides: usize,
    /// Property changes on existing members, in template and property order.
    pub properties: Vec<PrefabPropertyPreview>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrefabProperty {
    Name,
    Transform,
    Mesh,
    Material,
    BoxCollider,
    Particles,
    AudioEmitter,
    AudioZone,
    MeshRayCollider,
}

impl PrefabProperty {
    const ALL: [Self; 9] = [
        Self::Name,
        Self::Transform,
        Self::Mesh,
        Self::Material,
        Self::BoxCollider,
        Self::Particles,
        Self::AudioEmitter,
        Self::AudioZone,
        Self::MeshRayCollider,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrefabPropertyPreview {
    pub template: u64,
    pub property: PrefabProperty,
    /// True when a local override prevents the source value from being applied.
    pub preserved: bool,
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
                        .chain(b.buoyancy.into_iter().flat_map(|w| {
                            [w.density_ratio, w.drag]
                                .into_iter()
                                .flat_map(|v| v.to_bits().to_le_bytes())
                        }))
                })),
        ),
    }
}

pub(crate) fn particle_hash(emitter: Option<&crate::SceneParticleEmitter>) -> u64 {
    let Some(e) = emitter else {
        return hash([0]);
    };
    let s = &e.settings;
    hash(
        std::iter::once(1)
            .chain(e.seed.to_le_bytes())
            .chain([u8::from(e.autostart)])
            .chain((s.capacity as u64).to_le_bytes())
            .chain(
                [s.rate, s.cone_radians, s.drag]
                    .into_iter()
                    .chain(s.lifetime)
                    .chain(s.speed)
                    .chain(s.direction)
                    .chain(s.gravity)
                    .chain(s.size)
                    .chain(s.color_start)
                    .chain(s.color_end)
                    .flat_map(|v| v.to_bits().to_le_bytes()),
            )
            .chain((s.sprite == crate::ParticleSprite::Soft).then_some(1))
            .chain(
                s.sprite_texture
                    .as_ref()
                    .into_iter()
                    .flat_map(|t| std::iter::once(4).chain(t.content_id().to_le_bytes())),
            )
            .chain((s.inherit_velocity != 1.).then_some(2))
            .chain(
                (s.inherit_velocity != 1.)
                    .then_some(s.inherit_velocity.to_bits())
                    .into_iter()
                    .flat_map(u32::to_le_bytes),
            )
            .chain((s.emission_radius != 0.).then_some(3))
            .chain(
                (s.emission_radius != 0.)
                    .then_some(s.emission_radius.to_bits())
                    .into_iter()
                    .flat_map(u32::to_le_bytes),
            ),
    )
}

pub(crate) fn audio_emitter_hash(emitter: Option<&crate::AudioEmitter>) -> u64 {
    let Some(e) = emitter else {
        return hash([0]);
    };
    hash(
        std::iter::once(1)
            .chain(e.clip.to_le_bytes())
            .chain([
                e.bus as u8,
                e.start as u8,
                u8::from(e.looping),
                u8::from(e.spatial),
            ])
            .chain(
                [e.gain, e.pitch, e.min_distance, e.max_distance]
                    .into_iter()
                    .flat_map(|v| v.to_bits().to_le_bytes()),
            ),
    )
}

pub(crate) fn audio_zone_hash(zone: Option<&crate::SceneAudioZone>) -> u64 {
    let Some(z) = zone else {
        return hash([0]);
    };
    hash(
        std::iter::once(1).chain(
            [z.inner_radius, z.outer_radius, z.wet, z.feedback]
                .into_iter()
                .flat_map(|v| v.to_bits().to_le_bytes()),
        ),
    )
}

fn property_hashes(
    object: &crate::SceneObject,
    collider: Option<&crate::BoxCollider>,
    emitter: Option<&crate::SceneParticleEmitter>,
) -> [u64; 6] {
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
        particle_hash(emitter),
    ]
}

pub(crate) fn mesh_ray_hash(enabled: bool) -> u64 {
    hash([u8::from(enabled)])
}

fn filtered_collider_hash(collider: u64, filter: Option<&crate::BoxCollisionFilter>) -> u64 {
    match filter {
        None => collider,
        Some(filter) => hash(
            collider
                .to_le_bytes()
                .into_iter()
                .chain([0xfc])
                .chain(filter.membership.to_le_bytes())
                .chain(filter.mask.to_le_bytes()),
        ),
    }
}

#[cfg(test)]
fn scene_hashes(object: &crate::SceneObject, scene: &Scene) -> [u64; 9] {
    let [name, transform, mesh, material, collider, particle] = property_hashes(
        object,
        scene.box_colliders.iter().find(|c| c.object == object.id),
        scene
            .particle_emitters
            .iter()
            .find(|e| e.object == object.id),
    );
    [
        name,
        transform,
        mesh,
        material,
        filtered_collider_hash(
            collider,
            scene
                .box_collision_filters
                .iter()
                .find(|f| f.object == object.id),
        ),
        particle,
        audio_emitter_hash(scene.audio_emitters.iter().find(|e| e.object == object.id)),
        audio_zone_hash(scene.audio_zones.iter().find(|z| z.object == object.id)),
        mesh_ray_hash(scene.mesh_ray_colliders.contains(&object.id)),
    ]
}

/// Index components once for operations that inspect many prefab members.
fn indexed_scene_hashes(scene: &Scene) -> HashMap<u64, [u64; 9]> {
    let boxes: HashMap<_, _> = scene.box_colliders.iter().map(|c| (c.object, c)).collect();
    let filters: HashMap<_, _> = scene
        .box_collision_filters
        .iter()
        .map(|f| (f.object, f))
        .collect();
    let particles: HashMap<_, _> = scene
        .particle_emitters
        .iter()
        .map(|c| (c.object, c))
        .collect();
    let audio: HashMap<_, _> = scene.audio_emitters.iter().map(|c| (c.object, c)).collect();
    let zones: HashMap<_, _> = scene.audio_zones.iter().map(|c| (c.object, c)).collect();
    let rays: HashSet<_> = scene.mesh_ray_colliders.iter().copied().collect();
    scene
        .objects
        .iter()
        .map(|object| {
            let [name, transform, mesh, material, collider, particle] = property_hashes(
                object,
                boxes.get(&object.id).copied(),
                particles.get(&object.id).copied(),
            );
            (
                object.id,
                [
                    name,
                    transform,
                    mesh,
                    material,
                    filtered_collider_hash(collider, filters.get(&object.id).copied()),
                    particle,
                    audio_emitter_hash(audio.get(&object.id).copied()),
                    audio_zone_hash(zones.get(&object.id).copied()),
                    mesh_ray_hash(rays.contains(&object.id)),
                ],
            )
        })
        .collect()
}

fn merge_audio_clip(scene: &mut Scene, clip: &crate::SceneAudioClip) -> Result<(), String> {
    if let Some(existing) = scene.audio_clips.iter().find(|c| c.id == clip.id) {
        if existing != clip {
            return Err("Prefab audio clip ID conflicts with an existing clip".into());
        }
    } else {
        scene.audio_clips.push(clip.clone());
    }
    Ok(())
}

fn merge_terrain(scene: &mut Scene, terrain: &crate::TerrainAsset) -> Result<(), String> {
    if let Some(existing) = scene.terrains.iter().find(|t| t.mesh == terrain.mesh) {
        if existing != terrain {
            return Err("Prefab terrain conflicts with an existing terrain".into());
        }
    } else {
        scene.terrains.push(terrain.clone());
    }
    Ok(())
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
        let indexed = indexed_scene_hashes(self);
        let mut count = 0;
        for member in &link.members {
            let hashes = indexed.get(&member.object).ok_or("Missing prefab object")?;
            count += (0..9)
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
        if !self.scene.box_distance_limits.is_empty() {
            return Err("Prefab distance limits are not supported".into());
        }
        if !self.scene.prefab_links.is_empty() {
            return Err("Nested prefab links are not supported".into());
        }
        self.scene.hierarchy_order()?;
        self.scene.validate_assets()?;
        self.scene.validate_terrains()?;
        self.scene.validate_box_colliders()?;
        self.scene.validate_box_collision_filters()?;
        self.scene.validate_particles()?;
        self.scene.validate_audio()?;
        self.scene.validate_mesh_ray_colliders()?;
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
        let objects: HashSet<_> = indices.iter().map(|&i| scene.objects[i].id).collect();
        if scene.prefab_links.iter().any(|link| {
            link.members.iter().any(|m| objects.contains(&m.object))
                && (link.root != root || link.members.iter().any(|m| !objects.contains(&m.object)))
        }) {
            return Err("Nested prefab links cannot be captured yet -- explicitly flatten the hierarchy first".into());
        }
        Self::from_scene_flattened(scene, root)
    }
    /// Capture current values as independent objects, discarding any included links.
    pub fn from_scene_flattened(scene: &Scene, root: u64) -> Result<Self, String> {
        let indices = scene.subtree(root)?;
        let objects: HashSet<_> = indices.iter().map(|&i| scene.objects[i].id).collect();
        if scene
            .box_distance_limits
            .iter()
            .any(|j| objects.contains(&j.a) || objects.contains(&j.b))
        {
            return Err("Prefab capture does not yet support box distance limits".into());
        }
        let mut result = Scene::default();
        let mut meshes = HashSet::new();
        let mut clips = HashSet::new();
        for i in indices {
            let mut object = scene.objects[i].clone();
            if let Some(filter) = scene
                .box_collision_filters
                .iter()
                .find(|f| f.object == object.id)
            {
                result.box_collision_filters.push(*filter);
            }
            if let Some(collider) = scene.box_colliders.iter().find(|c| c.object == object.id) {
                result.box_colliders.push(*collider);
            }
            if let Some(emitter) = scene
                .particle_emitters
                .iter()
                .find(|e| e.object == object.id)
            {
                result.particle_emitters.push(emitter.clone());
            }
            if let Some(emitter) = scene.audio_emitters.iter().find(|e| e.object == object.id) {
                clips.insert(emitter.clip);
                result.audio_emitters.push(emitter.clone());
            }
            if let Some(zone) = scene.audio_zones.iter().find(|z| z.object == object.id) {
                result.audio_zones.push(*zone);
            }
            if scene.mesh_ray_colliders.contains(&object.id) {
                result.mesh_ray_colliders.push(object.id);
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
            if let Some(terrain) = scene.terrains.iter().find(|t| t.mesh == mesh) {
                merge_terrain(&mut result, terrain)?;
            }
            if let Some(source) = scene.asset_sources.iter().find(|s| s.mesh == mesh) {
                result.register_source_part(mesh, source.path.clone(), source.section)?;
            }
        }
        for chain in chains {
            result.add_lod_chain(chain)?;
        }
        for id in clips {
            merge_audio_clip(
                &mut result,
                scene
                    .audio_clips
                    .iter()
                    .find(|c| c.id == id)
                    .ok_or("Missing prefab audio clip")?,
            )?;
        }
        result.audio_clips.sort_by_key(|c| c.id);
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
        for terrain in &self.scene.terrains {
            merge_terrain(&mut next, terrain)?;
        }
        for chain in &self.scene.lod_chains {
            next.add_lod_chain(chain.clone())?;
        }
        for source in &self.scene.asset_sources {
            next.register_source_part(source.mesh, source.path.clone(), source.section)?;
        }
        for collider in &self.scene.box_colliders {
            next.box_colliders.push(crate::BoxCollider {
                object: remap[&collider.object],
                ..*collider
            });
        }
        for filter in &self.scene.box_collision_filters {
            next.box_collision_filters.push(crate::BoxCollisionFilter {
                object: remap[&filter.object],
                ..*filter
            });
        }
        for emitter in &self.scene.particle_emitters {
            next.particle_emitters.push(crate::SceneParticleEmitter {
                object: remap[&emitter.object],
                ..emitter.clone()
            });
        }
        for clip in &self.scene.audio_clips {
            merge_audio_clip(&mut next, clip)?;
        }
        for emitter in &self.scene.audio_emitters {
            next.audio_emitters.push(crate::AudioEmitter {
                object: remap[&emitter.object],
                ..emitter.clone()
            });
        }
        for zone in &self.scene.audio_zones {
            next.audio_zones.push(crate::SceneAudioZone {
                object: remap[&zone.object],
                ..*zone
            });
        }
        next.mesh_ray_colliders
            .extend(self.scene.mesh_ray_colliders.iter().map(|id| remap[id]));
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
        next.validate_terrains()?;
        next.validate_box_colliders()?;
        next.validate_box_collision_filters()?;
        next.validate_particles()?;
        next.validate_audio()?;
        next.validate_mesh_ray_colliders()?;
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
        let hashes = indexed_scene_hashes(&self.scene);
        let members = order
            .into_iter()
            .map(|(i, _)| {
                let object = &self.scene.objects[i];
                PrefabMember {
                    template: object.id,
                    object: first + i as u64,
                    parent: object.parent,
                    baseline: hashes[&object.id],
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
    /// Validate a sync against a copy of the scene without changing authoring data.
    /// Returns the same conflict errors as `sync_linked`.
    pub fn preview_linked_sync(
        &self,
        scene: &Scene,
        root: u64,
        revert: bool,
    ) -> Result<PrefabSyncPreview, String> {
        let link = scene
            .prefab_links
            .iter()
            .find(|l| l.root == root)
            .ok_or("Missing prefab link")?;
        let old: HashMap<_, _> = link
            .members
            .iter()
            .map(|m| (m.template, m.parent))
            .collect();
        let mut preview = PrefabSyncPreview::default();
        for object in &self.scene.objects {
            match old.get(&object.id) {
                None => preview.added.push(object.id),
                Some(parent) if *parent != object.parent => preview.reparented.push(object.id),
                _ => {}
            }
        }
        let templates: HashSet<_> = self.scene.objects.iter().map(|o| o.id).collect();
        preview.removed = old
            .keys()
            .filter(|id| !templates.contains(id))
            .copied()
            .collect();
        preview.added.sort_unstable();
        preview.reparented.sort_unstable();
        preview.removed.sort_unstable();
        let mut next = scene.clone();
        preview.preserved_overrides = self.sync_linked(&mut next, root, revert)?;
        let old_hashes = indexed_scene_hashes(scene);
        let new_hashes = indexed_scene_hashes(&next);
        let mut members = link.members.iter().collect::<Vec<_>>();
        members.sort_by_key(|m| m.template);
        for member in members {
            let (Some(current), Some(result)) = (
                old_hashes.get(&member.object),
                new_hashes.get(&member.object),
            ) else {
                continue;
            };
            for (index, property) in PrefabProperty::ALL.into_iter().enumerate() {
                if member.object == root && index == 1 {
                    continue;
                }
                let preserved = !revert && current[index] != member.baseline[index];
                if preserved || current[index] != result[index] {
                    preview.properties.push(PrefabPropertyPreview {
                        template: member.template,
                        property,
                        preserved,
                    });
                }
            }
        }
        Ok(preview)
    }
    /// Update unchanged properties from the file. Revert also replaces local overrides.
    /// Synchronize children and reparenting. Remove only members without local
    /// overrides or external references, unless reverting local overrides.
    pub fn sync_linked(&self, scene: &mut Scene, root: u64, revert: bool) -> Result<usize, String> {
        self.validate()?;
        scene.validate_prefab_links()?;
        let link_index = scene
            .prefab_links
            .iter()
            .position(|l| l.root == root)
            .ok_or("Missing prefab link")?;
        let link = &scene.prefab_links[link_index];
        let current_hashes = indexed_scene_hashes(scene);
        let template_hashes = indexed_scene_hashes(&self.scene);
        let templates: HashMap<_, _> = self.scene.objects.iter().map(|o| (o.id, o)).collect();
        if !templates.contains_key(&link.members[0].template)
            || templates[&link.members[0].template].parent.is_some()
        {
            return Err("Prefab root changed -- place a new instance".into());
        }
        let removed: Vec<_> = link
            .members
            .iter()
            .filter(|m| !templates.contains_key(&m.template))
            .collect();
        let removed_ids: HashSet<_> = removed.iter().map(|m| m.object).collect();
        let old_mapping: HashMap<_, _> = link
            .members
            .iter()
            .map(|m| (m.template, m.object))
            .collect();
        if !removed.is_empty() {
            if scene.visual_graph.is_some()
                || scene.visual_ui.is_some()
                || scene.cinematic_timeline.is_some()
            {
                return Err("Removed prefab members may have external references -- resolve them before syncing".into());
            }
            let surviving: HashSet<_> = link
                .members
                .iter()
                .filter(|m| templates.contains_key(&m.template))
                .map(|m| m.object)
                .collect();
            if scene.objects.iter().any(|o| {
                o.parent.is_some_and(|p| removed_ids.contains(&p))
                    && !removed_ids.contains(&o.id)
                    && !surviving.contains(&o.id)
            }) {
                return Err("Removed prefab member has an external child".into());
            }
            for member in &removed {
                let object = scene
                    .objects
                    .iter()
                    .find(|o| o.id == member.object)
                    .ok_or("Missing prefab object")?;
                if object.parent != member.parent.and_then(|p| old_mapping.get(&p).copied()) {
                    return Err("Removed prefab member was locally reparented".into());
                }
                if !revert && current_hashes[&member.object] != member.baseline {
                    return Err(
                        "Removed prefab member has local overrides -- revert before syncing".into(),
                    );
                }
            }
        }
        let mut mapping: HashMap<_, _> = link
            .members
            .iter()
            .filter(|m| templates.contains_key(&m.template))
            .map(|m| (m.template, m.object))
            .collect();
        let mut next = scene.clone();
        next.objects.retain(|o| !removed_ids.contains(&o.id));
        next.organization
            .objects
            .retain(|id, _| !removed_ids.contains(id));
        next.box_colliders
            .retain(|c| !removed_ids.contains(&c.object));
        next.box_collision_filters
            .retain(|f| !removed_ids.contains(&f.object));
        next.particle_emitters
            .retain(|e| !removed_ids.contains(&e.object));
        next.audio_emitters
            .retain(|e| !removed_ids.contains(&e.object));
        next.audio_zones
            .retain(|z| !removed_ids.contains(&z.object));
        next.mesh_ray_colliders
            .retain(|id| !removed_ids.contains(id));
        next.prefab_links[link_index]
            .members
            .retain(|m| !removed_ids.contains(&m.object));
        let indices: HashMap<_, _> = next
            .objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o.id, i))
            .collect();
        for member in link
            .members
            .iter()
            .filter(|m| !removed_ids.contains(&m.object))
        {
            let object = next
                .objects
                .get(*indices.get(&member.object).ok_or("Missing prefab object")?)
                .ok_or("Missing prefab object")?;
            if let Some(parent) = member.parent {
                if object.parent != old_mapping.get(&parent).copied() {
                    return Err(
                        "Prefab member was reparented -- restore its parent before syncing".into(),
                    );
                }
            }
            if templates[&member.template].parent != member.parent
                && !revert
                && current_hashes[&member.object][1] != member.baseline[1]
            {
                return Err("Reparented prefab member has a local transform override -- revert before syncing".into());
            }
        }
        for asset in &self.scene.assets {
            next.add_asset(asset.clone())?;
        }
        for terrain in &self.scene.terrains {
            merge_terrain(&mut next, terrain)?;
        }
        for chain in &self.scene.lod_chains {
            next.add_lod_chain(chain.clone())?;
        }
        for source in &self.scene.asset_sources {
            next.register_source_part(source.mesh, source.path.clone(), source.section)?;
        }
        for clip in &self.scene.audio_clips {
            merge_audio_clip(&mut next, clip)?;
        }
        let mut preserved = 0;
        for member_index in 0..next.prefab_links[link_index].members.len() {
            let member = next.prefab_links[link_index].members[member_index].clone();
            let template = templates[&member.template];
            let current = current_hashes[&member.object];
            let object = &mut next.objects[indices[&member.object]];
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
                next.box_collision_filters
                    .retain(|f| f.object != member.object);
                if let Some(filter) = self
                    .scene
                    .box_collision_filters
                    .iter()
                    .find(|f| f.object == member.template)
                {
                    next.box_collision_filters.push(crate::BoxCollisionFilter {
                        object: member.object,
                        ..*filter
                    });
                }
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
            if keep(5) {
                preserved += 1;
            } else {
                next.particle_emitters.retain(|e| e.object != member.object);
                if let Some(emitter) = self
                    .scene
                    .particle_emitters
                    .iter()
                    .find(|e| e.object == member.template)
                {
                    next.particle_emitters.push(crate::SceneParticleEmitter {
                        object: member.object,
                        ..emitter.clone()
                    });
                }
            }
            if keep(6) {
                preserved += 1;
            } else {
                next.audio_emitters.retain(|e| e.object != member.object);
                if let Some(emitter) = self
                    .scene
                    .audio_emitters
                    .iter()
                    .find(|e| e.object == member.template)
                {
                    next.audio_emitters.push(crate::AudioEmitter {
                        object: member.object,
                        ..emitter.clone()
                    });
                }
            }
            if keep(7) {
                preserved += 1;
            } else {
                next.audio_zones.retain(|z| z.object != member.object);
                if let Some(zone) = self
                    .scene
                    .audio_zones
                    .iter()
                    .find(|z| z.object == member.template)
                {
                    next.audio_zones.push(crate::SceneAudioZone {
                        object: member.object,
                        ..*zone
                    });
                }
            }
            if keep(8) {
                preserved += 1;
            } else {
                next.mesh_ray_colliders.retain(|id| *id != member.object);
                if self.scene.mesh_ray_colliders.contains(&member.template) {
                    next.mesh_ray_colliders.push(member.object);
                }
            }
            next.prefab_links[link_index].members[member_index].baseline =
                template_hashes[&template.id];
        }
        // Add new members in parent-first order without changing existing IDs.
        let order = self.scene.hierarchy_order()?;
        let added = templates.len() - mapping.len();
        if next
            .objects
            .len()
            .checked_add(added)
            .is_none_or(|n| n > 100_000)
        {
            return Err("Scene object limit reached".into());
        }
        if added > 0 {
            let first = scene.next_id().ok_or("No object IDs available")?;
            first
                .checked_add(added as u64 - 1)
                .ok_or("No object IDs available")?;
            let mut offset = 0;
            for (index, _) in order {
                let template = &self.scene.objects[index];
                if mapping.contains_key(&template.id) {
                    continue;
                }
                let id = first + offset;
                offset += 1;
                let parent = template
                    .parent
                    .and_then(|parent| mapping.get(&parent).copied())
                    .ok_or("Missing prefab parent")?;
                let mut object = template.clone();
                object.id = id;
                object.parent = Some(parent);
                next.objects.push(object);
                if let Some(collider) = self
                    .scene
                    .box_colliders
                    .iter()
                    .find(|c| c.object == template.id)
                {
                    next.box_colliders.push(crate::BoxCollider {
                        object: id,
                        ..*collider
                    });
                }
                if let Some(filter) = self
                    .scene
                    .box_collision_filters
                    .iter()
                    .find(|f| f.object == template.id)
                {
                    next.box_collision_filters.push(crate::BoxCollisionFilter {
                        object: id,
                        ..*filter
                    });
                }
                if let Some(emitter) = self
                    .scene
                    .particle_emitters
                    .iter()
                    .find(|e| e.object == template.id)
                {
                    next.particle_emitters.push(crate::SceneParticleEmitter {
                        object: id,
                        ..emitter.clone()
                    });
                }
                if let Some(emitter) = self
                    .scene
                    .audio_emitters
                    .iter()
                    .find(|e| e.object == template.id)
                {
                    next.audio_emitters.push(crate::AudioEmitter {
                        object: id,
                        ..emitter.clone()
                    });
                }
                if let Some(zone) = self
                    .scene
                    .audio_zones
                    .iter()
                    .find(|z| z.object == template.id)
                {
                    next.audio_zones.push(crate::SceneAudioZone {
                        object: id,
                        ..*zone
                    });
                }
                if self.scene.mesh_ray_colliders.contains(&template.id) {
                    next.mesh_ray_colliders.push(id);
                }
                next.prefab_links[link_index].members.push(PrefabMember {
                    template: template.id,
                    object: id,
                    parent: template.parent,
                    baseline: template_hashes[&template.id],
                });
                mapping.insert(template.id, id);
            }
        }
        // Resolve new parents after inserting additions, then restore the link's
        // parent-first order for serialization and future synchronization.
        let mut members: HashMap<_, _> = std::mem::take(&mut next.prefab_links[link_index].members)
            .into_iter()
            .map(|m| (m.template, m))
            .collect();
        let mut ordered = Vec::with_capacity(members.len());
        for (index, _) in self.scene.hierarchy_order()? {
            let template = &self.scene.objects[index];
            let mut member = members
                .remove(&template.id)
                .ok_or("Missing prefab member")?;
            if member.parent != template.parent {
                let parent = template
                    .parent
                    .and_then(|id| mapping.get(&id).copied())
                    .ok_or("Missing prefab parent")?;
                next.objects
                    .iter_mut()
                    .find(|o| o.id == member.object)
                    .ok_or("Missing prefab object")?
                    .parent = Some(parent);
                next.organization.objects.remove(&member.object);
                member.parent = template.parent;
            }
            ordered.push(member);
        }
        next.prefab_links[link_index].members = ordered;
        next.world_transforms()?;
        next.validate_assets()?;
        next.validate_terrains()?;
        next.validate_prefab_links()?;
        next.validate_box_colliders()?;
        next.validate_box_collision_filters()?;
        next.validate_particles()?;
        next.validate_audio()?;
        next.validate_mesh_ray_colliders()?;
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
        let hashes = indexed_scene_hashes(&self.scene);
        if templates.len() != link.members.len()
            || link.members.iter().any(|m| {
                templates
                    .get(&m.template)
                    .is_none_or(|o| o.parent != m.parent || hashes[&o.id] != m.baseline)
            })
        {
            return Err("Prefab source changed -- sync before applying overrides".into());
        }
        let mapping: HashMap<_, _> = link
            .members
            .iter()
            .map(|m| (m.template, m.object))
            .collect();
        let owned: HashSet<_> = link.members.iter().map(|m| m.object).collect();
        if scene
            .box_distance_limits
            .iter()
            .any(|j| owned.contains(&j.a) || owned.contains(&j.b))
        {
            return Err("Prefab distance limits cannot be applied".into());
        }
        if scene
            .objects
            .iter()
            .any(|o| !owned.contains(&o.id) && o.parent.is_some_and(|p| owned.contains(&p)))
        {
            return Err(
                "Prefab instance has external children -- detach them before applying".into(),
            );
        }
        let objects: HashMap<_, _> = scene.objects.iter().map(|o| (o.id, o)).collect();
        let mut captured = scene.clone();
        captured.organization = Default::default();
        captured.prefab_links.clear();
        captured.objects.clear();
        captured.box_colliders.clear();
        captured.box_collision_filters.clear();
        captured.box_distance_limits.clear();
        captured.particle_emitters.clear();
        captured.audio_emitters.clear();
        captured.audio_zones.clear();
        captured.mesh_ray_colliders.clear();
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
            if let Some(filter) = scene
                .box_collision_filters
                .iter()
                .find(|f| f.object == member.object)
            {
                captured
                    .box_collision_filters
                    .push(crate::BoxCollisionFilter {
                        object: member.template,
                        ..*filter
                    });
            }
            if let Some(emitter) = scene
                .particle_emitters
                .iter()
                .find(|e| e.object == member.object)
            {
                captured
                    .particle_emitters
                    .push(crate::SceneParticleEmitter {
                        object: member.template,
                        ..emitter.clone()
                    });
            }
            if let Some(emitter) = scene
                .audio_emitters
                .iter()
                .find(|e| e.object == member.object)
            {
                captured.audio_emitters.push(crate::AudioEmitter {
                    object: member.template,
                    ..emitter.clone()
                });
            }
            if let Some(zone) = scene.audio_zones.iter().find(|z| z.object == member.object) {
                captured.audio_zones.push(crate::SceneAudioZone {
                    object: member.template,
                    ..*zone
                });
            }
            if scene.mesh_ray_colliders.contains(&member.object) {
                captured.mesh_ray_colliders.push(member.template);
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
    fn assert_index_matches_scan(scene: &Scene) {
        let indexed = indexed_scene_hashes(scene);
        for object in &scene.objects {
            assert_eq!(indexed[&object.id], scene_hashes(object, scene));
        }
    }
    #[test]
    #[ignore = "synthetic timing benchmark"]
    fn benchmark_prefab_component_hash_index() {
        let mut scene = Scene::default();
        for id in 1..=2000 {
            scene.objects.push(object(id, None, id as f32));
            if id % 2 == 0 {
                scene.box_colliders.push(crate::BoxCollider {
                    object: id,
                    half_extents: [0.5; 3],
                    trigger: false,
                    body: None,
                });
            }
        }
        let start = std::time::Instant::now();
        let scanned: HashMap<_, _> = scene
            .objects
            .iter()
            .map(|o| (o.id, scene_hashes(o, &scene)))
            .collect();
        let scan_time = start.elapsed();
        let start = std::time::Instant::now();
        let indexed = indexed_scene_hashes(&scene);
        let index_time = start.elapsed();
        assert_eq!(indexed, scanned);
        eprintln!("2000 objects, 1000 boxes: scan {scan_time:?}, indexed {index_time:?}");
    }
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
    fn capture_requires_explicit_flattening_for_nested_links() {
        let source = Scene {
            objects: vec![object(1, None, 0.), object(2, Some(1), 1.)],
            ..Scene::default()
        };
        let prefab = Prefab::from_scene(&source, 1).unwrap();
        let mut scene = Scene {
            objects: vec![object(10, None, 0.)],
            ..Scene::default()
        };
        let nested = prefab
            .instantiate_linked(&mut scene, Transform::default(), "nested.prefab".into())
            .unwrap();
        scene
            .objects
            .iter_mut()
            .find(|o| o.id == nested)
            .unwrap()
            .parent = Some(10);
        assert!(Prefab::from_scene(&scene, 10)
            .unwrap_err()
            .contains("Nested prefab"));
        let flat = Prefab::from_scene_flattened(&scene, 10).unwrap();
        let decoded = Prefab::decode(&flat.encode().unwrap()).unwrap();
        let mut destination = Scene::default();
        decoded
            .instantiate(&mut destination, Transform::default())
            .unwrap();
        assert_eq!(destination.objects.len(), 3);
        assert!(destination.prefab_links.is_empty());
        assert_eq!(scene.prefab_links.len(), 1);
    }

    #[test]
    fn preview_reports_updates_overrides_and_reverts_without_mutation() {
        let mut source = Scene {
            objects: vec![object(1, None, 0.), object(2, Some(1), 1.)],
            ..Scene::default()
        };
        let prefab = Prefab::from_scene(&source, 1).unwrap();
        let mut scene = Scene::default();
        let root = prefab
            .instantiate_linked(&mut scene, Transform::default(), "a.prefab".into())
            .unwrap();
        let child = scene.prefab_links[0].members[1].object;
        scene
            .objects
            .iter_mut()
            .find(|o| o.id == child)
            .unwrap()
            .name = "Local".into();
        source.objects[1].name = "Source".into();
        source.objects[1].transform.position[0] = 3.;
        let updated = Prefab::from_scene(&source, 1).unwrap();
        let before = scene.clone();
        let preview = updated.preview_linked_sync(&scene, root, false).unwrap();
        assert_eq!(
            preview.properties,
            vec![
                PrefabPropertyPreview {
                    template: 2,
                    property: PrefabProperty::Name,
                    preserved: true
                },
                PrefabPropertyPreview {
                    template: 2,
                    property: PrefabProperty::Transform,
                    preserved: false
                },
            ]
        );
        assert_eq!(preview.preserved_overrides, 1);
        let revert = updated.preview_linked_sync(&scene, root, true).unwrap();
        assert_eq!(revert.properties.len(), 2);
        assert!(revert.properties.iter().all(|p| !p.preserved));
        assert_eq!(scene, before);
    }

    #[test]
    fn applying_does_not_silently_discard_external_children() {
        let source = Scene {
            objects: vec![object(1, None, 0.)],
            ..Scene::default()
        };
        let prefab = Prefab::from_scene(&source, 1).unwrap();
        let mut scene = Scene::default();
        let root = prefab
            .instantiate_linked(&mut scene, Transform::default(), "a.prefab".into())
            .unwrap();
        scene.objects.push(object(99, Some(root), 1.));
        let before = scene.clone();
        assert!(prefab
            .apply_linked(&scene, root)
            .unwrap_err()
            .contains("external children"));
        assert_eq!(scene, before);
        scene.objects.pop();
        assert!(prefab.apply_linked(&scene, root).is_ok());
    }
    #[test]
    fn terrain_prefabs_preserve_editable_fields_through_sync_and_save() {
        let mut field = crate::HeightField::flat(9, 9, 1., 0.).unwrap();
        field
            .set_layer_texture(
                0,
                Some(crate::Texture::new(1, 1, vec![20, 80, 30, 255]).unwrap()),
            )
            .unwrap();
        let mut source = Scene::default();
        let mesh = source
            .add_asset(crate::MeshAsset::new("Ground".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        source.terrains.push(crate::TerrainAsset {
            mesh,
            field: field.clone(),
        });
        let mut ground = object(7, None, 0.);
        ground.mesh = Some(mesh);
        source.objects.push(ground);
        let prefab = Prefab::from_scene(&source, 7).unwrap();
        let prefab = Prefab::decode(&prefab.encode().unwrap()).unwrap();
        let mut scene = Scene::default();
        let root = prefab
            .instantiate_linked(&mut scene, Transform::default(), "ground.prefab".into())
            .unwrap();
        assert_eq!(scene.terrain(mesh), Some(&field));
        assert_eq!(
            scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
            scene
        );

        field
            .sculpt(
                [0., 0.],
                crate::Brush {
                    mode: crate::BrushMode::Raise,
                    radius: 2.,
                    strength: 1.,
                },
            )
            .unwrap();
        let updated_mesh = source
            .add_asset(
                crate::MeshAsset::new("Updated ground".into(), field.to_mesh().unwrap()).unwrap(),
            )
            .unwrap();
        source.terrains.push(crate::TerrainAsset {
            mesh: updated_mesh,
            field: field.clone(),
        });
        source.objects[0].mesh = Some(updated_mesh);
        let updated = Prefab::from_scene(&source, 7).unwrap();
        updated.sync_linked(&mut scene, root, false).unwrap();
        assert_eq!(
            scene.objects.iter().find(|o| o.id == root).unwrap().mesh,
            Some(updated_mesh)
        );
        assert_eq!(scene.terrain(updated_mesh), Some(&field));
        assert_eq!(
            scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
            scene
        );
    }

    #[test]
    fn conflicting_terrain_prefab_placement_is_atomic() {
        let field = crate::HeightField::flat(9, 9, 1., 0.).unwrap();
        let mut source = Scene::default();
        let mesh = source
            .add_asset(crate::MeshAsset::new("Ground".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        source.terrains.push(crate::TerrainAsset {
            mesh,
            field: field.clone(),
        });
        let mut ground = object(7, None, 0.);
        ground.mesh = Some(mesh);
        source.objects.push(ground);
        let prefab = Prefab::from_scene(&source, 7).unwrap();
        let mut scene = source.clone();
        scene.terrains[0].field.paint([0., 0.], 2., 1., 1).unwrap();
        let original = scene.clone();
        assert!(prefab
            .instantiate(&mut scene, Transform::default())
            .is_err());
        assert_eq!(scene, original);
    }
    #[test]
    fn particle_prefabs_capture_sync_and_preserve_overrides() {
        let mut source = Scene {
            objects: vec![object(7, None, 0.), object(9, Some(7), 2.)],
            ..Scene::default()
        };
        source.particle_emitters.push(crate::SceneParticleEmitter {
            object: 9,
            seed: 42,
            autostart: true,
            settings: Default::default(),
        });
        assert_index_matches_scan(&source);
        let prefab = Prefab::from_scene(&source, 7).unwrap();
        let prefab = Prefab::decode(&prefab.encode().unwrap()).unwrap();
        let mut scene = Scene::default();
        let first = prefab
            .instantiate_linked(&mut scene, Transform::default(), "fx.prefab".into())
            .unwrap();
        let second = prefab
            .instantiate_linked(&mut scene, Transform::default(), "fx.prefab".into())
            .unwrap();
        assert_eq!(scene.particle_emitters.len(), 2);
        scene
            .particle_emitters
            .iter_mut()
            .find(|e| e.object == first + 1)
            .unwrap()
            .seed = 99;
        assert_eq!(scene.prefab_override_count(first).unwrap(), 1);
        let updated = prefab.apply_linked(&scene, first).unwrap();
        scene
            .particle_emitters
            .iter_mut()
            .find(|e| e.object == second + 1)
            .unwrap()
            .seed = 123;
        assert_eq!(updated.sync_linked(&mut scene, second, false).unwrap(), 1);
        assert_eq!(
            scene
                .particle_emitters
                .iter()
                .find(|e| e.object == second + 1)
                .unwrap()
                .seed,
            123
        );
        updated.sync_linked(&mut scene, second, true).unwrap();
        assert_eq!(
            scene
                .particle_emitters
                .iter()
                .find(|e| e.object == second + 1)
                .unwrap()
                .seed,
            99
        );
        let encoded = scene_io::encode(&scene).unwrap();
        assert_eq!(scene_io::decode(&encoded).unwrap(), scene);
        let legacy = encoded
            .lines()
            .map(|line| {
                if line == "gana-scene 53" {
                    "gana-scene 34"
                } else if line.starts_with("prefab-member ") {
                    line.rsplitn(5, ' ').last().unwrap()
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let migrated = scene_io::decode(&legacy).unwrap();
        assert_eq!(migrated.prefab_override_count(second).unwrap(), 1);
    }

    #[test]
    fn audio_prefabs_share_clips_and_track_component_overrides() {
        let mut source = Scene {
            objects: vec![object(7, None, 0.), object(9, Some(7), 2.)],
            ..Scene::default()
        };
        source.audio_clips.push(crate::SceneAudioClip {
            id: 42,
            clip: crate::AudioClip::new(8_000, 1, vec![0., 0.5]).unwrap(),
        });
        source.audio_emitters.push(crate::AudioEmitter {
            object: 9,
            clip: 42,
            ..Default::default()
        });
        source.audio_zones.push(crate::SceneAudioZone {
            object: 7,
            inner_radius: 1.,
            outer_radius: 5.,
            wet: 0.3,
            feedback: 0.4,
        });
        assert_index_matches_scan(&source);
        let prefab = Prefab::from_scene(&source, 7).unwrap();
        let prefab = Prefab::decode(&prefab.encode().unwrap()).unwrap();
        let mut scene = Scene::default();
        let first = prefab
            .instantiate_linked(&mut scene, Transform::default(), "audio.prefab".into())
            .unwrap();
        let second = prefab
            .instantiate_linked(&mut scene, Transform::default(), "audio.prefab".into())
            .unwrap();
        assert_eq!(scene.audio_clips.len(), 1);
        assert_eq!(scene.audio_emitters.len(), 2);
        assert_eq!(scene.audio_zones.len(), 2);
        scene
            .audio_emitters
            .iter_mut()
            .find(|e| e.object == first + 1)
            .unwrap()
            .gain = 0.5;
        scene
            .audio_zones
            .iter_mut()
            .find(|z| z.object == first)
            .unwrap()
            .wet = 0.8;
        assert_eq!(scene.prefab_override_count(first).unwrap(), 2);
        let updated = prefab.apply_linked(&scene, first).unwrap();
        scene
            .audio_emitters
            .iter_mut()
            .find(|e| e.object == second + 1)
            .unwrap()
            .gain = 0.25;
        assert_eq!(updated.sync_linked(&mut scene, second, false).unwrap(), 1);
        assert_eq!(
            scene
                .audio_zones
                .iter()
                .find(|z| z.object == second)
                .unwrap()
                .wet,
            0.8
        );
        updated.sync_linked(&mut scene, second, true).unwrap();
        assert_eq!(
            scene
                .audio_emitters
                .iter()
                .find(|e| e.object == second + 1)
                .unwrap()
                .gain,
            0.5
        );
        assert_eq!(
            scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
            scene
        );

        let mut conflicting = Scene::default();
        conflicting.audio_clips.push(crate::SceneAudioClip {
            id: 42,
            clip: crate::AudioClip::new(8_000, 1, vec![1.]).unwrap(),
        });
        let before = conflicting.clone();
        assert!(prefab
            .instantiate(&mut conflicting, Transform::default())
            .is_err());
        assert_eq!(conflicting, before);
    }

    #[test]
    fn version_49_prefab_members_migrate_with_no_audio_overrides() {
        let prefab = Prefab::from_scene(
            &Scene {
                objects: vec![object(1, None, 0.)],
                ..Default::default()
            },
            1,
        )
        .unwrap();
        let mut scene = Scene::default();
        let root = prefab
            .instantiate_linked(&mut scene, Transform::default(), "old.prefab".into())
            .unwrap();
        let encoded = scene_io::encode(&scene).unwrap();
        let legacy = encoded
            .lines()
            .map(|line| {
                if line == "gana-scene 53" {
                    "gana-scene 49"
                } else if line.starts_with("prefab-member ") {
                    line.rsplitn(4, ' ').last().unwrap()
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let migrated = scene_io::decode(&legacy).unwrap();
        assert_eq!(migrated.prefab_override_count(root).unwrap(), 0);
    }

    #[test]
    fn mesh_ray_prefabs_sync_and_preserve_overrides() {
        let mut source = Scene {
            objects: vec![object(1, None, 0.)],
            ..Default::default()
        };
        let mesh = crate::Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let mesh_id = source
            .add_asset(crate::MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        source.objects[0].mesh = Some(mesh_id);
        source.mesh_ray_colliders.push(1);
        assert_index_matches_scan(&source);
        let prefab =
            Prefab::decode(&Prefab::from_scene(&source, 1).unwrap().encode().unwrap()).unwrap();
        let mut scene = Scene::default();
        let first = prefab
            .instantiate_linked(&mut scene, Transform::default(), "ray.prefab".into())
            .unwrap();
        let second = prefab
            .instantiate_linked(&mut scene, Transform::default(), "ray.prefab".into())
            .unwrap();
        assert_eq!(scene.mesh_ray_colliders.len(), 2);
        scene.mesh_ray_colliders.retain(|id| *id != first);
        assert_eq!(scene.prefab_override_count(first).unwrap(), 1);
        let updated = prefab.apply_linked(&scene, first).unwrap();
        updated.sync_linked(&mut scene, second, false).unwrap();
        assert!(!scene.mesh_ray_colliders.contains(&second));
        scene.mesh_ray_colliders.push(second);
        assert_eq!(updated.sync_linked(&mut scene, second, false).unwrap(), 1);
        assert!(scene.mesh_ray_colliders.contains(&second));
        updated.sync_linked(&mut scene, second, true).unwrap();
        assert!(!scene.mesh_ray_colliders.contains(&second));
        assert_eq!(
            scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
            scene
        );
    }

    #[test]
    fn version_50_prefab_members_migrate_without_ray_overrides() {
        let prefab = Prefab::from_scene(
            &Scene {
                objects: vec![object(1, None, 0.)],
                ..Default::default()
            },
            1,
        )
        .unwrap();
        let mut scene = Scene::default();
        let root = prefab
            .instantiate_linked(&mut scene, Transform::default(), "old.prefab".into())
            .unwrap();
        let encoded = scene_io::encode(&scene).unwrap();
        let legacy = encoded
            .lines()
            .map(|line| {
                if line == "gana-scene 53" {
                    "gana-scene 50"
                } else if line.starts_with("prefab-member ") {
                    line.rsplit_once(' ').unwrap().0
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            scene_io::decode(&legacy)
                .unwrap()
                .prefab_override_count(root)
                .unwrap(),
            0
        );
    }

    #[test]
    fn linked_particle_add_remove_and_capacity_are_atomic() {
        let source = Scene {
            objects: vec![object(1, None, 0.)],
            ..Scene::default()
        };
        let empty = Prefab::from_scene(&source, 1).unwrap();
        let mut scene = Scene::default();
        let root = empty
            .instantiate_linked(&mut scene, Transform::default(), "fx.prefab".into())
            .unwrap();
        let mut changed = source.clone();
        changed.particle_emitters.push(crate::SceneParticleEmitter {
            object: 1,
            seed: 1,
            autostart: true,
            settings: crate::ParticleSettings {
                capacity: 100_000,
                ..Default::default()
            },
        });
        let added = Prefab::from_scene(&changed, 1).unwrap();
        added.sync_linked(&mut scene, root, false).unwrap();
        assert_eq!(scene.particle_emitters.len(), 1);
        empty.sync_linked(&mut scene, root, false).unwrap();
        assert!(scene.particle_emitters.is_empty());

        // Independent emitters must survive a sync beyond the former scene budget.
        for id in 100..110 {
            scene.objects.push(object(id, None, 0.));
            scene.particle_emitters.push(crate::SceneParticleEmitter {
                object: id,
                seed: id,
                autostart: true,
                settings: crate::ParticleSettings {
                    capacity: 100_000,
                    ..Default::default()
                },
            });
        }
        let independent = scene.particle_emitters.clone();
        added.sync_linked(&mut scene, root, false).unwrap();
        assert_eq!(scene.particle_emitters.len(), independent.len() + 1);
        assert!(independent
            .iter()
            .all(|e| scene.particle_emitters.contains(e)));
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
    fn linked_prefab_syncs_structure_and_rejects_conflicts_atomically() {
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
        changed.objects.push(object(4, Some(3), 4.));
        changed.box_colliders.push(crate::BoxCollider {
            object: 4,
            half_extents: [0.5; 3],
            trigger: false,
            body: None,
        });
        let updated = Prefab::from_scene(&changed, 1).unwrap();
        let before_preview = scene.clone();
        let preview = updated.preview_linked_sync(&scene, root, false).unwrap();
        assert_eq!(preview.added, vec![3, 4]);
        assert!(preview.reparented.is_empty());
        assert_eq!(scene, before_preview);
        updated.sync_linked(&mut scene, root, false).unwrap();
        let link = &scene.prefab_links[0];
        let child = link
            .members
            .iter()
            .find(|m| m.template == 3)
            .unwrap()
            .object;
        let grandchild = link
            .members
            .iter()
            .find(|m| m.template == 4)
            .unwrap()
            .object;
        assert_eq!(
            scene
                .objects
                .iter()
                .find(|o| o.id == grandchild)
                .unwrap()
                .parent,
            Some(child)
        );
        assert!(scene.box_colliders.iter().any(|c| c.object == grandchild));
        let encoded = scene_io::encode(&scene).unwrap();
        assert_eq!(scene_io::decode(&encoded).unwrap(), scene);
        updated.sync_linked(&mut scene, root, false).unwrap();
        assert_eq!(scene.objects.len(), 4);
        changed.objects[1].parent = Some(3);
        let reparented = Prefab::from_scene(&changed, 1).unwrap();
        let existing = scene.prefab_links[0]
            .members
            .iter()
            .find(|m| m.template == 2)
            .unwrap()
            .object;
        let old_transform = scene
            .objects
            .iter()
            .find(|o| o.id == existing)
            .unwrap()
            .transform
            .clone();
        scene
            .objects
            .iter_mut()
            .find(|o| o.id == existing)
            .unwrap()
            .transform
            .position[0] += 1.;
        let before = scene.clone();
        assert!(reparented.preview_linked_sync(&scene, root, false).is_err());
        assert!(reparented.sync_linked(&mut scene, root, false).is_err());
        assert_eq!(
            prefab
                .preview_linked_sync(&scene, root, false)
                .unwrap()
                .removed,
            vec![3, 4]
        );
        assert_eq!(scene, before);
        scene
            .objects
            .iter_mut()
            .find(|o| o.id == existing)
            .unwrap()
            .transform = old_transform;
        assert_eq!(
            reparented
                .preview_linked_sync(&scene, root, false)
                .unwrap()
                .reparented,
            vec![2]
        );
        reparented.sync_linked(&mut scene, root, false).unwrap();
        assert_eq!(
            scene
                .objects
                .iter()
                .find(|o| o.id == existing)
                .unwrap()
                .parent,
            Some(child)
        );
        assert_eq!(
            scene.prefab_links[0]
                .members
                .iter()
                .find(|m| m.template == 2)
                .unwrap()
                .parent,
            Some(3)
        );
        assert_eq!(
            scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
            scene
        );
        scene.objects.pop();
        scene.prune_prefab_links();
        assert!(scene.prefab_links.is_empty());
    }

    #[test]
    fn prefab_removal_preserves_references_and_local_overrides() {
        let source = Scene {
            objects: vec![
                object(1, None, 0.),
                object(2, Some(1), 1.),
                object(3, Some(2), 2.),
            ],
            ..Scene::default()
        };
        let full = Prefab::from_scene(&source, 1).unwrap();
        let mut reduced_source = source.clone();
        reduced_source.objects.truncate(1);
        let reduced = Prefab::from_scene(&reduced_source, 1).unwrap();
        let mut scene = Scene::default();
        let root = full
            .instantiate_linked(&mut scene, Transform::default(), "a.prefab".into())
            .unwrap();
        let child = scene.prefab_links[0].members[1].object;
        scene
            .objects
            .iter_mut()
            .find(|o| o.id == child)
            .unwrap()
            .name = "Local".into();
        let before = scene.clone();
        assert!(reduced.sync_linked(&mut scene, root, false).is_err());
        assert_eq!(scene, before);
        scene.objects.push(object(99, Some(child), 0.));
        let before = scene.clone();
        assert!(reduced.sync_linked(&mut scene, root, true).is_err());
        assert_eq!(scene, before);
        scene.objects.pop();
        scene.visual_graph = Some("opaque graph".into());
        assert!(reduced.sync_linked(&mut scene, root, true).is_err());
        scene.visual_graph = None;
        reduced.sync_linked(&mut scene, root, true).unwrap();
        assert_eq!(scene.objects.len(), 1);
        assert_eq!(scene.prefab_links[0].members.len(), 1);
        assert_eq!(
            scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
            scene
        );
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
