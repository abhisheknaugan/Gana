//! Prepare transformed, streamed terrain for the shared runtime renderer.
use crate::{RenderBatch, RenderBatcher, RenderInstance, ViewFrustum};
use gana_core::{
    Affine, HeightField, Material, Scene, TerrainEdgeNormalSet, TerrainHeightSnapshot,
    TerrainLodView, TerrainRenderCache, TerrainSeamBake, TerrainSeamNormalSets,
    TerrainSeamPublisher, TerrainSeamSetup, TerrainSurface, TerrainSurfaceBake, TerrainSurfaceKey,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Weak};

#[path = "scene_terrain_auto.rs"]
mod automatic;

struct TerrainInstance {
    mesh: u64,
    field: HeightField,
    cache: TerrainRenderCache,
    dirty: Option<[[usize; 2]; 2]>,
    surface_changed: bool,
}

type SeamSignature = Vec<(u64, Option<u64>, Option<u64>, [u32; 9])>;

fn seam_signature_entry(
    object: &gana_core::SceneObject,
) -> (u64, Option<u64>, Option<u64>, [u32; 9]) {
    let transform = &object.transform;
    let components = [transform.position, transform.rotation, transform.scale];
    let bits = std::array::from_fn(|i| components[i / 3][i % 3].to_bits());
    (object.id, object.mesh, object.parent, bits)
}

struct SeamWork {
    signature: SeamSignature,
    fields: Vec<TerrainHeightSnapshot>,
    setup: Option<TerrainSeamSetup>,
    bake: Option<TerrainSeamBake>,
    publisher: Option<TerrainSeamPublisher>,
    normals: Option<TerrainSeamNormalSets>,
}

/// The prepared scene contains render assets only. Submit its batches through
/// the same renderer used for ordinary static scene geometry.
pub struct TerrainFrame {
    pub scene: Scene,
    pub batches: Vec<RenderBatch>,
    pub loaded_chunks: usize,
    pub rebuilt_chunks: usize,
    pub removed_chunks: usize,
}

/// Camera and work limits for preparing an integrated world frame.
#[derive(Clone, Copy, Debug)]
pub struct WorldTerrainView {
    pub camera: [f32; 3],
    pub view_projection: [f32; 16],
    pub radius: f32,
    pub lod: TerrainLodView,
    pub max_new_chunks: usize,
    pub max_instances: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldTerrainStats {
    pub loaded_chunks: usize,
    pub rebuilt_chunks: usize,
    pub removed_chunks: usize,
    pub visible_terrain_instances: usize,
}

pub struct WorldTerrainFrame {
    pub scene: Scene,
    pub batches: Vec<RenderBatch>,
    pub loaded_chunks: usize,
    pub rebuilt_chunks: usize,
    pub removed_chunks: usize,
    pub visible_terrain_instances: usize,
}

/// Prepared world geometry split into opaque and back-to-front passes.
pub struct OrderedWorldTerrainFrame {
    pub scene: Scene,
    pub passes: crate::RenderPassPlan,
    pub terrain: WorldTerrainStats,
}

/// Owns per-object terrain caches. Terrain edits are detected by comparing the
/// saved heightfield, and rebuild that object's cache.
pub struct SceneTerrain {
    cells: usize,
    build_budget: Option<usize>,
    surface_row_budget: Option<usize>,
    surface_rows_processed: usize,
    surface_deferred_objects: usize,
    seam_sample_budget: Option<usize>,
    seam_pair_budget: Option<usize>,
    seam_capture_budget: Option<usize>,
    seam_capture_tiles_processed: usize,
    seam_alignment_budget: Option<usize>,
    seam_alignment_tiles_processed: usize,
    seam_finalize_budget: Option<usize>,
    seam_finalize_pairs_processed: usize,
    seam_publish_budget: Option<usize>,
    seam_publish_tiles_processed: usize,
    border_comparison_budget: Option<usize>,
    border_comparisons_processed: usize,
    seam_samples_processed: usize,
    seam_pairs_processed: usize,
    seam_pending_objects: BTreeSet<u64>,
    seam_work: Vec<Option<SeamWork>>,
    instances: BTreeMap<u64, TerrainInstance>,
    surfaces: HashMap<TerrainSurfaceKey, Weak<TerrainSurface>>,
    surface_bakes: HashMap<TerrainSurfaceKey, TerrainSurfaceBake>,
    seam_groups: Vec<Vec<u64>>,
    automatic_seams: Option<automatic::AutomaticSeams>,
    seam_discovery: Option<automatic::DiscoveryWorker>,
    seam_indices: Vec<usize>,
    seam_field_indices: Vec<usize>,
    seam_signature: Option<SeamSignature>,
    seam_fields: Vec<TerrainHeightSnapshot>,
    seam_group_cache: Vec<
        Option<(
            SeamSignature,
            TerrainSeamNormalSets,
            Vec<TerrainHeightSnapshot>,
        )>,
    >,
    seam_normals: TerrainSeamNormalSets,
    seam_updates: BTreeSet<u64>,
}

fn norm_bound(transform: Affine) -> f32 {
    // sqrt of the matrix 1-norm times infinity-norm bounds the spectral norm.
    let columns = transform
        .basis
        .map(|c| c.iter().map(|v| v.abs()).sum::<f32>());
    let rows: [f32; 3] = std::array::from_fn(|r| transform.basis.iter().map(|c| c[r].abs()).sum());
    (columns.into_iter().fold(0., f32::max) * rows.into_iter().fold(0., f32::max)).sqrt()
}

// Match the chunk cache's local XZ distance test without reading height samples.
// This remains conservative for rotated, sheared and nonuniformly scaled fields
// because the world radius is expanded by the inverse transform's norm bound.
fn terrain_horizontal_distance(field: &HeightField, camera: [f32; 3]) -> f64 {
    let (width, depth, spacing) = field.dimensions();
    let half_x = (width - 1) as f64 * f64::from(spacing) * 0.5;
    let half_z = (depth - 1) as f64 * f64::from(spacing) * 0.5;
    let dx = (f64::from(camera[0]).abs() - half_x).max(0.);
    let dz = (f64::from(camera[2]).abs() - half_z).max(0.);
    dx.hypot(dz)
}

fn mirrored(a: Affine) -> bool {
    let [x, y, z] = a.basis;
    x[0] * (y[1] * z[2] - y[2] * z[1]) - x[1] * (y[0] * z[2] - y[2] * z[0])
        + x[2] * (y[0] * z[1] - y[1] * z[0])
        < 0.
}

impl SceneTerrain {
    /// Prepare static meshes and terrain with a shared transparent draw order.
    pub fn prepare_world_ordered(
        &mut self,
        batcher: &mut RenderBatcher,
        scene: &Scene,
        view: WorldTerrainView,
        forward: [f32; 3],
    ) -> Result<OrderedWorldTerrainFrame, String> {
        self.prepare_world_ordered_impl(batcher, scene, view, forward, false)
    }

    pub(crate) fn prepare_world_ordered_render(
        &mut self,
        batcher: &mut RenderBatcher,
        scene: &Scene,
        view: WorldTerrainView,
        forward: [f32; 3],
    ) -> Result<OrderedWorldTerrainFrame, String> {
        self.prepare_world_ordered_impl(batcher, scene, view, forward, true)
    }

    fn prepare_world_ordered_impl(
        &mut self,
        batcher: &mut RenderBatcher,
        scene: &Scene,
        view: WorldTerrainView,
        forward: [f32; 3],
        render_only: bool,
    ) -> Result<OrderedWorldTerrainFrame, String> {
        if !forward.iter().all(|v| v.is_finite()) || forward.iter().all(|v| *v == 0.) {
            return Err("Invalid render ordering camera".into());
        }
        let frame = self.prepare_world_impl(batcher, scene, view, render_only, &[])?;
        let terrain = WorldTerrainStats {
            loaded_chunks: frame.loaded_chunks,
            rebuilt_chunks: frame.rebuilt_chunks,
            removed_chunks: frame.removed_chunks,
            visible_terrain_instances: frame.visible_terrain_instances,
        };
        let passes = crate::plan_render_passes(&frame.scene, frame.batches, view.camera, forward)?;
        Ok(OrderedWorldTerrainFrame {
            scene: frame.scene,
            passes,
            terrain,
        })
    }

    pub fn new(cells: usize) -> Result<Self, String> {
        if !(4..=128).contains(&cells) || !cells.is_power_of_two() {
            return Err("Invalid terrain chunk size".into());
        }
        Ok(Self {
            cells,
            build_budget: None,
            surface_row_budget: None,
            surface_rows_processed: 0,
            surface_deferred_objects: 0,
            seam_sample_budget: None,
            seam_pair_budget: None,
            seam_capture_budget: None,
            seam_capture_tiles_processed: 0,
            seam_alignment_budget: None,
            seam_alignment_tiles_processed: 0,
            seam_finalize_budget: None,
            seam_finalize_pairs_processed: 0,
            seam_publish_budget: None,
            seam_publish_tiles_processed: 0,
            border_comparison_budget: None,
            border_comparisons_processed: 0,
            seam_samples_processed: 0,
            seam_pairs_processed: 0,
            seam_pending_objects: BTreeSet::new(),
            seam_work: Vec::new(),
            instances: BTreeMap::new(),
            surfaces: HashMap::new(),
            surface_bakes: HashMap::new(),
            seam_groups: Vec::new(),
            automatic_seams: None,
            seam_discovery: None,
            seam_indices: Vec::new(),
            seam_field_indices: Vec::new(),
            seam_signature: None,
            seam_fields: Vec::new(),
            seam_group_cache: Vec::new(),
            seam_normals: TerrainSeamNormalSets::new(),
            seam_updates: BTreeSet::new(),
        })
    }

    fn surface_for(
        &mut self,
        field: &HeightField,
        rows: &mut usize,
    ) -> Result<Option<Arc<TerrainSurface>>, String> {
        let key = TerrainSurfaceKey::of(field);
        if let Some(surface) = self.surfaces.get(&key).and_then(Weak::upgrade) {
            if surface.matches_field(field) {
                return Ok(Some(surface));
            }
        }
        let surface =
            if self.surface_row_budget.is_some() && TerrainSurfaceBake::requires_rows(field) {
                if *rows == 0 {
                    return Ok(None);
                }
                let bake = self
                    .surface_bakes
                    .entry(key)
                    .or_insert_with(|| TerrainSurfaceBake::new(field));
                let used = (*rows).min(bake.remaining_rows());
                let done = bake.step(used)?;
                *rows -= used;
                if !done {
                    return Ok(None);
                }
                self.surface_bakes.remove(&key).unwrap().finish()?
            } else {
                TerrainSurface::new(field)?
            };
        let surface = Arc::new(surface);
        self.surfaces.insert(key, Arc::downgrade(&surface));
        Ok(Some(surface))
    }

    /// Bound surface texture rows baked per prepare. Pending bakes survive frames.
    pub fn set_surface_row_budget(&mut self, budget: Option<usize>) -> Result<(), String> {
        if budget == Some(0) {
            return Err("Terrain surface row budget must be positive".into());
        }
        self.surface_row_budget = budget;
        if budget.is_none() {
            self.surface_bakes.clear();
        }
        Ok(())
    }

    pub fn surface_rows_processed(&self) -> usize {
        self.surface_rows_processed
    }

    pub fn pending_surface_bakes(&self) -> usize {
        self.surface_bakes.len()
    }

    pub fn surface_deferred_objects(&self) -> usize {
        self.surface_deferred_objects
    }

    pub fn with_frame_budgets(
        cells: usize,
        builds: usize,
        surface_rows: usize,
    ) -> Result<Self, String> {
        let mut terrain = Self::with_build_budget(cells, builds)?;
        terrain.set_surface_row_budget(Some(surface_rows))?;
        terrain.set_seam_sample_budget(Some(1024))?;
        terrain.set_seam_pair_budget(Some(4096))?;
        terrain.set_seam_capture_budget(Some(64))?;
        terrain.set_seam_alignment_budget(Some(64))?;
        terrain.set_seam_finalize_budget(Some(256))?;
        terrain.set_seam_publish_budget(Some(64))?;
        terrain.set_border_comparison_budget(Some(1024))?;
        Ok(terrain)
    }

    /// Bound candidate shared-border samples per prepare.
    pub fn set_seam_sample_budget(&mut self, budget: Option<usize>) -> Result<(), String> {
        if budget == Some(0) {
            return Err("Terrain seam sample budget must be positive".into());
        }
        self.seam_sample_budget = budget;
        Ok(())
    }

    pub fn seam_samples_processed(&self) -> usize {
        self.seam_samples_processed
    }

    /// Bound layout pair checks independently of the normal-sample budget.
    pub fn set_seam_pair_budget(&mut self, budget: Option<usize>) -> Result<(), String> {
        if budget == Some(0) {
            return Err("Terrain seam pair budget must be positive".into());
        }
        self.seam_pair_budget = budget;
        Ok(())
    }

    pub fn seam_pairs_processed(&self) -> usize {
        self.seam_pairs_processed
    }

    /// Bound immutable input capture across terrain groups.
    pub fn set_seam_capture_budget(&mut self, budget: Option<usize>) -> Result<(), String> {
        if budget == Some(0) {
            return Err("Terrain seam capture budget must be positive".into());
        }
        self.seam_capture_budget = budget;
        Ok(())
    }

    pub fn seam_capture_tiles_processed(&self) -> usize {
        self.seam_capture_tiles_processed
    }

    /// Bound alignment work across groups. A unit covers one alignment operation
    /// or up to 32 bounds-tree operations.
    pub fn set_seam_alignment_budget(&mut self, budget: Option<usize>) -> Result<(), String> {
        if budget == Some(0) {
            return Err("Terrain seam alignment budget must be positive".into());
        }
        self.seam_alignment_budget = budget;
        Ok(())
    }

    /// Alignment budget units consumed in the last preparation.
    pub fn seam_alignment_tiles_processed(&self) -> usize {
        self.seam_alignment_tiles_processed
    }

    /// Bound shared-border segment construction across groups.
    pub fn set_seam_finalize_budget(&mut self, budget: Option<usize>) -> Result<(), String> {
        if budget == Some(0) {
            return Err("Terrain seam finalization budget must be positive".into());
        }
        self.seam_finalize_budget = budget;
        Ok(())
    }

    pub fn seam_finalize_pairs_processed(&self) -> usize {
        self.seam_finalize_pairs_processed
    }

    /// Bound conversion of completed normal maps to shared sets across groups.
    pub fn set_seam_publish_budget(&mut self, budget: Option<usize>) -> Result<(), String> {
        if budget == Some(0) {
            return Err("Terrain seam publication budget must be positive".into());
        }
        self.seam_publish_budget = budget;
        Ok(())
    }

    pub fn seam_publish_tiles_processed(&self) -> usize {
        self.seam_publish_tiles_processed
    }

    /// Bound distinct border coordinates compared across all terrain caches.
    pub fn set_border_comparison_budget(&mut self, budget: Option<usize>) -> Result<(), String> {
        if budget == Some(0) {
            return Err("Terrain border comparison budget must be positive".into());
        }
        self.border_comparison_budget = budget;
        Ok(())
    }

    pub fn border_comparisons_processed(&self) -> usize {
        self.border_comparisons_processed
    }

    pub fn pending_seam_objects(&self) -> usize {
        self.seam_pending_objects.len()
    }

    /// Set a shared per-prepare budget for new, edited and LOD-changing chunks.
    /// Deferred chunks retain their previous meshes until a later prepare.
    pub fn set_build_budget(&mut self, budget: Option<usize>) -> Result<(), String> {
        if budget == Some(0) {
            return Err("Terrain build budget must be positive".into());
        }
        self.build_budget = budget;
        Ok(())
    }

    pub fn with_build_budget(cells: usize, budget: usize) -> Result<Self, String> {
        let mut terrain = Self::new(cells)?;
        terrain.set_build_budget(Some(budget))?;
        Ok(terrain)
    }

    /// Enable shared-border normals for explicitly selected aligned terrain groups.
    /// Each object may occur in only one group. Heights must already agree.
    pub fn set_seam_groups(&mut self, groups: Vec<Vec<u64>>) -> Result<(), String> {
        let mut seen = BTreeSet::new();
        for group in &groups {
            if group.len() < 2 || group.iter().any(|id| !seen.insert(*id)) {
                return Err("Invalid terrain seam groups".into());
            }
        }
        self.seam_groups = groups;
        self.automatic_seams = None;
        if let Some(worker) = &mut self.seam_discovery {
            worker.request(None);
        }
        self.seam_group_cache = vec![None; self.seam_groups.len()];
        self.seam_work = (0..self.seam_groups.len()).map(|_| None).collect();
        self.seam_pending_objects.clear();
        self.seam_indices.clear();
        self.seam_field_indices.clear();
        self.seam_signature = None;
        Ok(())
    }

    // Automatic discovery can add or remove unrelated neighborhoods. Keep work
    // for identical groups so a newly streamed tile does not rebake the world.
    fn replace_automatic_seam_groups(&mut self, groups: Vec<Vec<u64>>) -> Result<(), String> {
        let mut previous: HashMap<_, _> = self
            .seam_groups
            .iter()
            .cloned()
            .zip(
                self.seam_group_cache
                    .iter_mut()
                    .map(Option::take)
                    .zip(self.seam_work.iter_mut().map(Option::take)),
            )
            .collect();
        self.set_seam_groups(groups)?;
        for (index, group) in self.seam_groups.iter().enumerate() {
            if let Some((cache, work)) = previous.remove(group) {
                self.seam_group_cache[index] = cache;
                self.seam_work[index] = work;
            }
        }
        Ok(())
    }

    /// Discover matching aligned terrain neighborhoods for a runtime scene.
    /// Invalid, overlapping or mismatched neighborhoods retain local normals.
    /// Discovery runs on a worker. Unchanged scene inputs reuse its result.
    pub fn prepare_automatic_seams(&mut self, scene: &Scene) -> Result<bool, String> {
        let inputs_changed = !self
            .automatic_seams
            .as_ref()
            .is_some_and(|inputs| inputs.matches(scene));
        // Streaming can add tiles every frame. Let a still-valid snapshot finish
        // before requesting the expanded scene, otherwise discovery can starve.
        let deferred = inputs_changed
            && self
                .seam_discovery
                .as_ref()
                .is_some_and(|worker| worker.pending())
            && self
                .automatic_seams
                .as_ref()
                .is_some_and(|inputs| inputs.is_extended_by(scene));
        let changed = inputs_changed && !deferred;
        if changed {
            let inputs = automatic::AutomaticSeams::capture(scene);
            let snapshot = inputs.snapshot_scene(scene);
            // Retain safe published borders while discovery runs.
            let retained = self
                .automatic_seams
                .as_ref()
                .map_or_else(Vec::new, |previous| {
                    previous.retain_unchanged_groups(scene, &self.seam_groups)
                });
            if retained != self.seam_groups {
                self.replace_automatic_seam_groups(retained)?;
            }
            if self.seam_discovery.is_none() {
                self.seam_discovery = automatic::DiscoveryWorker::start().ok();
            }
            if let Some(worker) = &mut self.seam_discovery {
                worker.request(Some(snapshot));
            } else {
                // Keep rendering usable if the OS cannot start a worker.
                let groups =
                    automatic::AutomaticSeams::discover(&snapshot, &|| false).unwrap_or_default();
                self.set_seam_groups(groups)?;
            }
            self.automatic_seams = Some(inputs);
        }
        let result = self.seam_discovery.as_mut().map(|worker| worker.poll());
        match result {
            Some(Ok(Some(groups))) => {
                if groups != self.seam_groups {
                    let inputs = self.automatic_seams.take();
                    self.replace_automatic_seam_groups(groups)?;
                    self.automatic_seams = inputs;
                }
                Ok(true)
            }
            Some(Err(_)) => {
                self.seam_discovery = None;
                let inputs = automatic::AutomaticSeams::capture(scene);
                let groups =
                    automatic::AutomaticSeams::discover(scene, &|| false).unwrap_or_default();
                if groups != self.seam_groups {
                    self.replace_automatic_seam_groups(groups)?;
                }
                self.automatic_seams = Some(inputs);
                Ok(true)
            }
            _ => Ok(changed),
        }
    }

    /// Discover connected tiles in the supplied selection and enable their shared
    /// normals. Reject mismatched heights before replacing the current groups.
    pub fn discover_seam_groups(
        &mut self,
        scene: &Scene,
        objects: &[u64],
    ) -> Result<usize, String> {
        let groups = scene.terrain_seam_groups(objects)?;
        for group in &groups {
            if scene.inspect_terrain_seams(group)?.mismatched_samples != 0 {
                return Err("Repair terrain height seams before enabling shared normals".into());
            }
        }
        let count = groups.len();
        self.set_seam_groups(groups)?;
        Ok(count)
    }

    fn refresh_seam_normals(&mut self, scene: &Scene) -> Result<bool, String> {
        self.seam_samples_processed = 0;
        self.seam_pairs_processed = 0;
        self.seam_capture_tiles_processed = 0;
        self.seam_alignment_tiles_processed = 0;
        self.seam_finalize_pairs_processed = 0;
        self.seam_publish_tiles_processed = 0;
        // The common frame has unchanged bindings and height storage. Check
        // the cached indices directly before building temporary selection data.
        if self.seam_signature.as_ref().is_some_and(|signature| {
            signature.len() == self.seam_indices.len()
                && signature.len() == self.seam_field_indices.len()
                && signature.len() == self.seam_fields.len()
                && signature.iter().enumerate().all(|(i, entry)| {
                    let Some(object) = scene.objects.get(self.seam_indices[i]) else {
                        return false;
                    };
                    let Some(terrain) = scene.terrains.get(self.seam_field_indices[i]) else {
                        return false;
                    };
                    seam_signature_entry(object) == *entry
                        && Some(terrain.mesh) == object.mesh
                        && self.seam_fields[i].matches_field(&terrain.field)
                })
        }) {
            self.seam_pending_objects.clear();
            for work in &mut self.seam_work {
                *work = None;
            }
            return Ok(false);
        }
        // Reuse object indices while IDs remain in place. Reordering or removal
        // triggers a single scene scan, preserving the first matching index.
        let ids: Vec<_> = self.seam_groups.iter().flatten().copied().collect();
        if self.seam_indices.len() != ids.len()
            || self.seam_indices.iter().zip(&ids).any(|(&index, &id)| {
                scene
                    .objects
                    .get(index)
                    .is_none_or(|object| object.id != id)
            })
        {
            let wanted: HashSet<_> = ids.iter().copied().collect();
            let mut indices = HashMap::with_capacity(wanted.len());
            for (index, object) in scene.objects.iter().enumerate() {
                if wanted.contains(&object.id) {
                    indices.entry(object.id).or_insert(index);
                    if indices.len() == wanted.len() {
                        break;
                    }
                }
            }
            self.seam_indices = ids
                .iter()
                .map(|id| {
                    indices
                        .get(id)
                        .copied()
                        .ok_or("Missing terrain seam object")
                })
                .collect::<Result<_, _>>()?;
        }
        let mut signature = Vec::new();
        for (&id, &index) in ids.iter().zip(&self.seam_indices) {
            let object = &scene.objects[index];
            debug_assert_eq!(id, object.id);
            signature.push(seam_signature_entry(object));
        }
        if self.seam_field_indices.len() != signature.len()
            || self
                .seam_field_indices
                .iter()
                .zip(&signature)
                .any(|(&index, (_, mesh, _, _))| {
                    scene
                        .terrains
                        .get(index)
                        .is_none_or(|terrain| Some(terrain.mesh) != *mesh)
                })
        {
            let mut terrain_fields = HashMap::with_capacity(scene.terrains.len());
            for (index, terrain) in scene.terrains.iter().enumerate() {
                terrain_fields.entry(terrain.mesh).or_insert(index);
            }
            self.seam_field_indices = signature
                .iter()
                .map(|(_, mesh, _, _)| {
                    mesh.and_then(|id| terrain_fields.get(&id).copied())
                        .ok_or("Object is not terrain")
                })
                .collect::<Result<_, _>>()?;
        }
        let fields: Vec<_> = self
            .seam_field_indices
            .iter()
            .map(|&index| &scene.terrains[index].field)
            .collect();
        let same_fields = self.seam_fields.len() == fields.len()
            && self
                .seam_fields
                .iter()
                .zip(&fields)
                .all(|(a, b)| a.matches_field(b));
        if self.seam_signature.as_ref() == Some(&signature) && same_fields {
            self.seam_pending_objects.clear();
            for work in &mut self.seam_work {
                *work = None;
            }
            return Ok(false);
        }
        // Stage all changed groups before publishing any normals.
        self.seam_pending_objects.clear();
        let mut needed = Vec::new();
        let mut offset = 0;
        for (index, group) in self.seam_groups.iter().enumerate() {
            let group_signature = &signature[offset..offset + group.len()];
            let group_fields = &fields[offset..offset + group.len()];
            let same_group_fields =
                self.seam_group_cache[index]
                    .as_ref()
                    .is_some_and(|(_, _, cached)| {
                        cached.len() == group_fields.len()
                            && cached
                                .iter()
                                .zip(group_fields)
                                .all(|(a, b)| a.matches_field(b))
                    });
            offset += group.len();
            if !same_group_fields
                || self.seam_group_cache[index]
                    .as_ref()
                    .is_none_or(|(cached, _, _)| cached != group_signature)
            {
                let start = offset - group.len();
                let work_matches = self.seam_work[index].as_ref().is_some_and(|work| {
                    work.signature == group_signature
                        && work
                            .fields
                            .iter()
                            .zip(group_fields)
                            .all(|(a, b)| a.matches_field(b))
                });
                if !work_matches {
                    self.seam_work[index] = None;
                }
                needed.push((index, start, offset));
                self.seam_pending_objects.extend(group.iter().copied());
            } else {
                self.seam_work[index] = None;
            }
        }
        let mut remaining = self.seam_sample_budget.unwrap_or(usize::MAX);
        let mut pairs_remaining = self.seam_pair_budget.unwrap_or(usize::MAX);
        let mut capture_remaining = self.seam_capture_budget.unwrap_or(usize::MAX);
        let mut alignment_remaining = self.seam_alignment_budget.unwrap_or(usize::MAX);
        let mut finalize_remaining = self.seam_finalize_budget.unwrap_or(usize::MAX);
        let mut publish_remaining = self.seam_publish_budget.unwrap_or(usize::MAX);
        for &(index, start, end) in &needed {
            if self.seam_work[index].is_none() {
                if capture_remaining == 0 || pairs_remaining == 0 || alignment_remaining == 0 {
                    continue;
                }
                self.seam_work[index] = Some(SeamWork {
                    signature: signature[start..end].to_vec(),
                    fields: Vec::with_capacity(end - start),
                    setup: Some(TerrainSeamSetup::begin_capture(end - start)?),
                    bake: None,
                    publisher: None,
                    normals: None,
                });
            }
            let work = self.seam_work[index].as_mut().unwrap();
            if let Some(setup) = &mut work.setup {
                while capture_remaining > 0 && work.fields.len() < end - start {
                    let i = start + work.fields.len();
                    setup.capture_tile(
                        &scene.objects[self.seam_indices[i]],
                        &scene.terrains[self.seam_field_indices[i]],
                    )?;
                    work.fields.push(fields[i].height_snapshot());
                    capture_remaining -= 1;
                }
                if setup.remaining_capture_tiles() != 0 {
                    continue;
                }
                let before = setup.remaining_alignment_tiles();
                if before > 0 {
                    let (aligned, used) = setup.alignment_step_with_work(alignment_remaining)?;
                    alignment_remaining -= used;
                    if !aligned {
                        continue;
                    }
                }
                let used = pairs_remaining.min(setup.remaining_pairs());
                let complete = setup.step(used)?;
                pairs_remaining -= used;
                if complete {
                    let before = setup.remaining_finalize_pairs();
                    if finalize_remaining > 0 || before == 0 {
                        let finalized = setup.finalize_step(finalize_remaining)?;
                        finalize_remaining -= before - setup.remaining_finalize_pairs();
                        if finalized {
                            work.bake = Some(work.setup.take().unwrap().finish()?);
                        }
                    }
                }
            }
            if let Some(bake) = &mut work.bake {
                let used = remaining.min(bake.remaining_samples());
                let complete = bake.step(used)?;
                remaining -= used;
                if complete {
                    work.publisher = Some(work.bake.take().unwrap().into_shared_publisher()?);
                }
            }
            if let Some(publisher) = &mut work.publisher {
                let used = publish_remaining.min(publisher.remaining_tiles());
                let complete = publisher.step(used);
                publish_remaining -= used;
                if complete {
                    work.normals = Some(work.publisher.take().unwrap().finish()?);
                }
            }
        }
        self.seam_samples_processed = self.seam_sample_budget.unwrap_or(usize::MAX) - remaining;
        self.seam_pairs_processed = self.seam_pair_budget.unwrap_or(usize::MAX) - pairs_remaining;
        self.seam_capture_tiles_processed =
            self.seam_capture_budget.unwrap_or(usize::MAX) - capture_remaining;
        self.seam_alignment_tiles_processed =
            self.seam_alignment_budget.unwrap_or(usize::MAX) - alignment_remaining;
        self.seam_finalize_pairs_processed =
            self.seam_finalize_budget.unwrap_or(usize::MAX) - finalize_remaining;
        self.seam_publish_tiles_processed =
            self.seam_publish_budget.unwrap_or(usize::MAX) - publish_remaining;
        if needed.iter().any(|&(index, _, _)| {
            self.seam_work[index]
                .as_ref()
                .is_none_or(|work| work.normals.is_none())
        }) {
            return Ok(false);
        }
        for &(index, _, _) in &needed {
            let work = self.seam_work[index].take().unwrap();
            self.seam_group_cache[index] =
                Some((work.signature, work.normals.unwrap(), work.fields));
        }
        self.seam_pending_objects.clear();
        // Keep unchanged groups in place. Only changed groups need new map
        // entries, and objects removed from the selection need clearing.
        let selected: HashSet<_> = ids.into_iter().collect();
        self.seam_normals.retain(|id, _| {
            if selected.contains(id) {
                true
            } else {
                self.seam_updates.insert(*id);
                false
            }
        });
        for (index, _, _) in needed {
            let group_normals = &self.seam_group_cache[index].as_ref().unwrap().1;
            for &id in &self.seam_groups[index] {
                let old = self.seam_normals.get(&id);
                let new = group_normals.get(&id);
                let unchanged = match (old, new) {
                    (Some(old), Some(new)) => old.shares_storage(new),
                    (None, None) => true,
                    _ => false,
                };
                if !unchanged {
                    self.seam_updates.insert(id);
                    if let Some(new) = new {
                        self.seam_normals.insert(id, new.clone());
                    } else {
                        self.seam_normals.remove(&id);
                    }
                }
            }
        }
        self.seam_signature = Some(signature);
        self.seam_fields = fields
            .into_iter()
            .map(HeightField::height_snapshot)
            .collect();
        Ok(true)
    }

    /// Mark an edited heightfield region for the next prepare call. The caller
    /// must include every changed sample. Surface changes rebuild all chunks.
    /// Returns false when the object has no resident cache yet.
    pub fn invalidate(
        &mut self,
        object: u64,
        bounds: [[usize; 2]; 2],
        surface_changed: bool,
    ) -> Result<bool, String> {
        let Some(instance) = self.instances.get_mut(&object) else {
            return Ok(false);
        };
        let (width, depth, _) = instance.field.dimensions();
        if (0..2).any(|axis| bounds[0][axis] > bounds[1][axis])
            || bounds[1][0] >= width
            || bounds[1][1] >= depth
        {
            return Err("Invalid terrain edit bounds".into());
        }
        instance.dirty = Some(match instance.dirty {
            Some(old) => [
                std::array::from_fn(|i| old[0][i].min(bounds[0][i])),
                std::array::from_fn(|i| old[1][i].max(bounds[1][i])),
            ],
            None => bounds,
        });
        instance.surface_changed |= surface_changed;
        // The next refresh compares the current height storage and transforms.
        // Surface-only edits can retain both completed and in-flight seams.
        self.seam_signature = None;
        Ok(true)
    }

    /// Combine ordinary static meshes and frustum-filtered terrain in one
    /// submission. The source scene remains unchanged.
    pub fn prepare_world(
        &mut self,
        batcher: &mut RenderBatcher,
        scene: &Scene,
        view: WorldTerrainView,
    ) -> Result<WorldTerrainFrame, String> {
        self.prepare_world_impl(batcher, scene, view, false, &[])
    }

    /// Internal render snapshot containing assets and generated terrain only.
    /// Draw batches already carry object transforms and material overrides.
    pub(crate) fn prepare_world_render(
        &mut self,
        batcher: &mut RenderBatcher,
        scene: &Scene,
        view: WorldTerrainView,
    ) -> Result<WorldTerrainFrame, String> {
        self.prepare_world_impl(batcher, scene, view, true, &[])
    }

    /// Include additional meshes needed by a subsequent HLOD selection.
    pub(crate) fn prepare_world_render_with_assets(
        &mut self,
        batcher: &mut RenderBatcher,
        scene: &Scene,
        view: WorldTerrainView,
        extra_assets: &[u64],
    ) -> Result<WorldTerrainFrame, String> {
        self.prepare_world_impl(batcher, scene, view, true, extra_assets)
    }

    fn prepare_world_impl(
        &mut self,
        batcher: &mut RenderBatcher,
        scene: &Scene,
        view: WorldTerrainView,
        render_only: bool,
        extra_assets: &[u64],
    ) -> Result<WorldTerrainFrame, String> {
        if view.max_instances == 0 {
            return Err("Invalid world instance limit".into());
        }
        let frustum = ViewFrustum::from_view_projection(view.view_projection)?;
        let mut batches =
            batcher.build_in_frustum(scene, view.camera, &frustum, view.max_instances)?;
        let terrain = self.prepare(
            scene,
            view.camera,
            view.radius,
            view.lod,
            view.max_new_chunks,
        )?;
        let assets: BTreeMap<_, _> = terrain.scene.assets.iter().map(|a| (a.id, a)).collect();
        let mut visible_terrain_instances = 0;
        for batch in terrain.batches {
            let asset = assets
                .get(&batch.mesh)
                .ok_or("Missing prepared terrain mesh")?;
            let instances: Vec<_> = batch
                .instances
                .into_iter()
                .filter(|instance| frustum.intersects_bounds(asset.mesh.bounds(), instance.world))
                .collect();
            visible_terrain_instances += instances.len();
            for chunk in instances.chunks(view.max_instances) {
                batches.push(RenderBatch {
                    mesh: batch.mesh,
                    material: batch.material,
                    mirrored: batch.mirrored,
                    instances: chunk.to_vec(),
                });
            }
        }
        let needed: BTreeSet<_> = if render_only {
            batches
                .iter()
                .map(|b| b.mesh)
                .chain(extra_assets.iter().copied())
                .collect()
        } else {
            BTreeSet::new()
        };
        let mut output = if render_only {
            Scene {
                assets: scene
                    .assets
                    .iter()
                    .filter(|a| needed.contains(&a.id))
                    .cloned()
                    .collect(),
                lighting: scene.lighting,
                water_waves: scene.water_waves.clone(),
                ..Scene::default()
            }
        } else {
            scene.clone()
        };
        let cube = gana_core::builtin_cube_asset();
        if batches.iter().any(|batch| batch.mesh == cube.id) && output.asset(cube.id).is_none() {
            output.assets.push(cube.clone());
        }
        let mut ids: HashMap<_, _> = output
            .assets
            .iter()
            .enumerate()
            .map(|(i, a)| (a.id, i))
            .collect();
        let source_assets: HashMap<_, _> = if render_only {
            scene.assets.iter().map(|a| (a.id, a)).collect()
        } else {
            HashMap::new()
        };
        for asset in terrain.scene.assets {
            if source_assets
                .get(&asset.id)
                .is_some_and(|old| old.mesh != asset.mesh)
            {
                return Err("Terrain mesh ID collision".into());
            }
            if render_only && !needed.contains(&asset.id) {
                continue;
            }
            if let Some(&index) = ids.get(&asset.id) {
                if output.assets[index].mesh != asset.mesh {
                    return Err("Terrain mesh ID collision".into());
                }
            } else {
                ids.insert(asset.id, output.assets.len());
                output.assets.push(asset);
            }
        }
        Ok(WorldTerrainFrame {
            scene: output,
            batches,
            loaded_chunks: terrain.loaded_chunks,
            rebuilt_chunks: terrain.rebuilt_chunks,
            removed_chunks: terrain.removed_chunks,
            visible_terrain_instances,
        })
    }

    /// The load and optional build budgets are shared across terrain objects,
    /// ordered by distance to their origins.
    pub fn prepare(
        &mut self,
        scene: &Scene,
        camera: [f32; 3],
        radius: f32,
        view: TerrainLodView,
        max_new_chunks: usize,
    ) -> Result<TerrainFrame, String> {
        if !camera.iter().all(|v| v.is_finite())
            || !radius.is_finite()
            || radius <= 0.
            || !view.vertical_fov.is_finite()
            || !(0.001..std::f32::consts::PI).contains(&view.vertical_fov)
            || view.viewport_height == 0
            || !view.max_pixels.is_finite()
            || view.max_pixels <= 0.
        {
            return Err("Invalid terrain view".into());
        }
        self.refresh_seam_normals(scene)?;
        let transforms = scene.world_transforms()?;
        // Scene::terrain searches linearly. Index once for large streamed worlds.
        let fields: HashMap<_, _> = scene.terrains.iter().map(|t| (t.mesh, &t.field)).collect();
        let mut objects = Vec::new();
        for (object, world) in scene.objects.iter().zip(transforms) {
            let Some(mesh) = object.mesh else { continue };
            let Some(&field) = fields.get(&mesh) else {
                continue;
            };
            if let Some(material) = object.material {
                material.validate()?;
            }
            let inverse = world.inverse().ok_or("Invalid terrain transform")?;
            let local = inverse.point(camera);
            let inverse_scale = norm_bound(inverse);
            let local_radius = radius * inverse_scale;
            let vertical_scale = world.basis[1].iter().map(|v| v * v).sum::<f32>().sqrt();
            let error_scale = vertical_scale * norm_bound(inverse);
            if !local.iter().all(|v| v.is_finite())
                || !local_radius.is_finite()
                || !error_scale.is_finite()
                || error_scale <= 0.
            {
                return Err("Terrain transform exceeds render range".into());
            }
            let local_distance = terrain_horizontal_distance(field, local);
            let admission_radius = f64::from(local_radius)
                * if self.instances.contains_key(&object.id) {
                    1.1
                } else {
                    1.
                };
            if local_distance > admission_radius * (1. + 4. * f64::from(f32::EPSILON)) {
                continue;
            }
            // Compare distance to the field footprint in world units. A large
            // field can overlap the camera even when its origin is far away.
            let distance = local_distance / f64::from(inverse_scale);
            objects.push((
                distance,
                object.id,
                mesh,
                field,
                world,
                local,
                local_radius,
                error_scale,
                object.material,
            ));
        }
        objects.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let live: BTreeSet<_> = objects.iter().map(|o| o.1).collect();
        self.seam_updates.retain(|id| live.contains(id));
        let mut removed = 0;
        self.instances.retain(|id, instance| {
            if live.contains(id) {
                true
            } else {
                removed += instance.cache.assets().count();
                false
            }
        });
        self.surfaces
            .retain(|_, surface| surface.strong_count() > 0);
        if !self.surface_bakes.is_empty() {
            let live_surfaces: HashSet<_> = objects
                .iter()
                .map(|object| TerrainSurfaceKey::of(object.3))
                .collect();
            self.surface_bakes
                .retain(|key, _| live_surfaces.contains(key));
        }
        let mut surface_rows = self.surface_row_budget.unwrap_or(usize::MAX);
        let mut border_budget = self.border_comparison_budget.unwrap_or(usize::MAX);
        self.border_comparisons_processed = 0;
        self.surface_rows_processed = 0;
        self.surface_deferred_objects = 0;
        let mut output = Scene::default();
        let mut output_ids = BTreeSet::new();
        let mut groups = BTreeMap::<(u64, Option<[u32; 9]>, bool), RenderBatch>::new();
        let mut frame = TerrainFrame {
            scene: Scene::default(),
            batches: Vec::new(),
            loaded_chunks: 0,
            rebuilt_chunks: 0,
            removed_chunks: removed,
        };
        for (_, id, mesh, field, world, local, local_radius, error_scale, material) in objects {
            let seam_waiting = self.seam_pending_objects.contains(&id);
            if seam_waiting && !self.instances.contains_key(&id) {
                continue;
            }
            let needs_new = !seam_waiting
                && self.instances.get(&id).is_none_or(|old| {
                    let compatible = old.field.dimensions() == field.dimensions();
                    let has_edit = old.dirty.is_some() || old.surface_changed;
                    !compatible
                        || (!has_edit && (old.mesh != mesh || !old.field.shares_storage(field)))
                });
            // Compatible replacements retain resident geometry until the
            // scheduled height and surface rebuilds have completed.
            let reuse_for_edit = needs_new
                && self
                    .instances
                    .get(&id)
                    .is_some_and(|old| old.field.dimensions() == field.dimensions());
            if reuse_for_edit {
                let old = self.instances.get_mut(&id).unwrap();
                let (width, depth, _) = field.dimensions();
                old.dirty = Some([[0, 0], [width - 1, depth - 1]]);
                old.surface_changed = !old.cache.shared_surface().matches_field(field);
            }
            let mut ready = !seam_waiting;
            if needs_new && !reuse_for_edit {
                if let Some(surface) = self.surface_for(field, &mut surface_rows)? {
                    let cache = TerrainRenderCache::with_surface(field, self.cells, surface)?;
                    if let Some(old) = self.instances.get(&id) {
                        frame.removed_chunks += old.cache.assets().count();
                    }
                    self.instances.insert(
                        id,
                        TerrainInstance {
                            mesh,
                            field: field.clone(),
                            cache,
                            dirty: None,
                            surface_changed: false,
                        },
                    );
                } else {
                    ready = false;
                    if !self.instances.contains_key(&id) {
                        self.surface_deferred_objects += 1;
                        continue;
                    }
                }
            }
            let surface = if ready && self.instances[&id].surface_changed {
                let surface = self.surface_for(field, &mut surface_rows)?;
                ready = surface.is_some();
                surface
            } else {
                None
            };
            if !ready {
                self.surface_deferred_objects += 1;
            }
            let instance = self.instances.get_mut(&id).unwrap();
            if ready {
                let cache = &mut instance.cache;
                if self.seam_updates.contains(&id) || needs_new {
                    let normals = if let Some(normals) = self.seam_normals.get(&id) {
                        normals.clone()
                    } else {
                        let (width, depth, _) = field.dimensions();
                        TerrainEdgeNormalSet::new(width, depth, Default::default())?
                    };
                    let (complete, used) =
                        cache.set_shared_edge_normals_budgeted(normals, border_budget)?;
                    border_budget -= used;
                    if complete {
                        self.seam_updates.remove(&id);
                    } else {
                        self.seam_updates.insert(id);
                    }
                }
                let before = cache.assets().count();
                let local_view = TerrainLodView {
                    max_pixels: view.max_pixels / error_scale,
                    ..view
                };
                let stream_view = gana_core::TerrainStreamView {
                    camera: local,
                    radius: local_radius,
                    lod: local_view,
                    max_new_chunks: max_new_chunks.saturating_sub(frame.loaded_chunks),
                };
                let update = cache.update_screen_work_budgeted_with_surface(
                    field,
                    instance.dirty,
                    surface,
                    stream_view,
                    self.build_budget.map_or(usize::MAX, |budget| {
                        budget.saturating_sub(frame.rebuilt_chunks)
                    }),
                )?;
                let after = cache.assets().count();
                instance.mesh = mesh;
                instance.field = field.clone();
                instance.dirty = None;
                instance.surface_changed = false;
                frame.loaded_chunks += after - (before - update.removed);
                frame.rebuilt_chunks += update.built;
                frame.removed_chunks += update.removed;
            }
            for (_, asset) in instance.cache.assets() {
                if output_ids.insert(asset.id) {
                    output.assets.push(asset.clone());
                }
                let key = (
                    asset.id,
                    material.map(|m: Material| m.all_factors().map(f32::to_bits)),
                    mirrored(world),
                );
                let batch = groups.entry(key).or_insert_with(|| RenderBatch {
                    mesh: asset.id,
                    material,
                    mirrored: key.2,
                    instances: Vec::new(),
                });
                batch.instances.push(RenderInstance { object: id, world });
            }
        }
        if let Some(budget) = self.surface_row_budget {
            self.surface_rows_processed = budget - surface_rows;
        }
        self.border_comparisons_processed =
            self.border_comparison_budget.unwrap_or(usize::MAX) - border_budget;
        frame.scene = output;
        frame.batches = groups.into_values().collect();
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{MeshAsset, SceneObject, Transform};

    fn scene() -> Scene {
        let field = HeightField::flat(17, 17, 1., 0.).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(gana_core::TerrainAsset { mesh, field });
        for (id, x, scale) in [(1, 0., 1.), (2, 40., -2.)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: format!("Terrain {id}"),
                transform: Transform {
                    position: [x, 3., 0.],
                    scale: [scale, 1., 1.],
                    ..Transform::default()
                },
            });
        }
        scene
    }

    fn view() -> TerrainLodView {
        TerrainLodView {
            vertical_fov: 1.,
            viewport_height: 1080,
            max_pixels: 2.,
        }
    }

    #[test]
    fn distant_terrain_does_not_bake_or_reside_until_approached() {
        let mut scene = scene();
        scene.objects[1].transform.position[0] = 10_000.;
        let mut terrain = SceneTerrain::with_frame_budgets(8, 16, 3).unwrap();
        let frame = terrain.prepare(&scene, [0.; 3], 30., view(), 16).unwrap();
        assert!(frame
            .batches
            .iter()
            .flat_map(|b| &b.instances)
            .all(|i| i.object == 1));
        assert!(!terrain.instances.contains_key(&2));
        let frame = terrain
            .prepare(&scene, [10_000., 0., 0.], 30., view(), 16)
            .unwrap();
        assert!(!terrain.instances.contains_key(&1));
        assert!(!frame.batches.is_empty());
        assert!(frame
            .batches
            .iter()
            .flat_map(|b| &b.instances)
            .all(|i| i.object == 2));
        assert!(frame.removed_chunks > 0);
    }

    #[test]
    fn streaming_prioritizes_footprints_and_handles_transformed_fields() {
        let mut scene = scene();
        scene.objects[0].transform.position = [70., 0., 0.];
        scene.objects[0].transform.scale = [-10., 1., 1.];
        scene.objects[1].transform.position = [10., 0., 0.];
        scene.objects[1].transform.scale = [0.1, 1., 1.];
        let mut terrain = SceneTerrain::new(8).unwrap();
        let frame = terrain.prepare(&scene, [0.; 3], 15., view(), 1).unwrap();
        let objects: Vec<_> = frame
            .batches
            .iter()
            .flat_map(|b| &b.instances)
            .map(|i| i.object)
            .collect();
        assert_eq!(objects, vec![1]);
        // Rotation must use the camera in field-local coordinates.
        scene.objects[0].transform.rotation[1] = 90.;
        let frame = terrain
            .prepare(&scene, [70., 0., 0.], 15., view(), 16)
            .unwrap();
        assert!(frame
            .batches
            .iter()
            .flat_map(|b| &b.instances)
            .any(|i| i.object == 1));
    }

    #[test]
    #[ignore = "manual large-world terrain admission benchmark"]
    fn benchmark_distant_terrain_admission() {
        let mut scene = scene();
        let template = scene.objects[0].clone();
        scene.objects.truncate(1);
        for id in 2..=10_001 {
            let mut object = template.clone();
            object.id = id;
            object.transform.position[0] = 1000. + id as f32 * 32.;
            scene.objects.push(object);
        }
        let mut terrain = SceneTerrain::new(8).unwrap();
        let start = std::time::Instant::now();
        for _ in 0..10 {
            let frame = terrain.prepare(&scene, [0.; 3], 30., view(), 16).unwrap();
            assert!(frame
                .batches
                .iter()
                .flat_map(|b| &b.instances)
                .all(|i| i.object == 1));
            assert_eq!(terrain.instances.len(), 1);
            std::hint::black_box(frame);
        }
        eprintln!(
            "10000 distant terrain objects, mean preparation {:?}",
            start.elapsed() / 10
        );
    }

    fn settle_automatic_seams(terrain: &mut SceneTerrain, scene: &Scene) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            terrain.prepare_automatic_seams(scene).unwrap();
            if terrain
                .automatic_seams
                .as_ref()
                .is_some_and(|inputs| inputs.matches(scene))
                && !terrain
                    .seam_discovery
                    .as_ref()
                    .is_some_and(|worker| worker.pending())
            {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "terrain discovery timed out"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    #[test]
    fn terrain_instances_share_surfaces_and_replace_them_after_paint() {
        let mut scene = scene();
        let mut terrain = SceneTerrain::new(8).unwrap();
        terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
        let original = terrain.instances[&1].cache.shared_surface();
        assert!(Arc::ptr_eq(
            &original,
            &terrain.instances[&2].cache.shared_surface()
        ));
        scene.terrains[0].field.paint([0., 0.], 3., 1., 1).unwrap();
        terrain.invalidate(1, [[0, 0], [16, 16]], true).unwrap();
        terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
        let updated = terrain.instances[&1].cache.shared_surface();
        assert!(!Arc::ptr_eq(&original, &updated));
        assert!(Arc::ptr_eq(
            &updated,
            &terrain.instances[&2].cache.shared_surface()
        ));
        scene.objects.clear();
        drop(original);
        drop(updated);
        terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
        assert!(terrain.surfaces.is_empty());
    }

    #[test]
    fn surface_rows_are_shared_and_old_terrain_survives_pending_edits() {
        let mut scene = scene();
        scene.terrains[0].field.paint([0., 0.], 3., 1., 1).unwrap();
        let mut terrain = SceneTerrain::with_frame_budgets(8, 16, 3).unwrap();
        assert!(terrain.set_surface_row_budget(Some(0)).is_err());
        for _ in 0..11 {
            let frame = terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
            assert_eq!(terrain.surface_rows_processed(), 3);
            assert_eq!(terrain.surface_deferred_objects(), 2);
            assert_eq!(frame.loaded_chunks, 0);
            assert_eq!(terrain.pending_surface_bakes(), 1);
        }
        terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
        assert_eq!(terrain.surface_rows_processed(), 1);
        assert_eq!(terrain.surface_deferred_objects(), 0);
        let old = terrain.instances[&1].cache.shared_surface();
        assert!(Arc::ptr_eq(
            &old,
            &terrain.instances[&2].cache.shared_surface()
        ));
        terrain.set_build_budget(Some(1)).unwrap();
        scene.terrains[0].field.paint([0., 0.], 3., 1., 2).unwrap();
        terrain.invalidate(1, [[0, 0], [16, 16]], true).unwrap();
        let frame = terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
        assert!(!frame.batches.is_empty());
        assert!(Arc::ptr_eq(
            &old,
            &terrain.instances[&1].cache.shared_surface()
        ));
        assert_eq!(terrain.pending_surface_bakes(), 1);
        let obsolete = TerrainSurfaceKey::of(&scene.terrains[0].field);
        scene.terrains[0].field.paint([0., 0.], 3., 1., 3).unwrap();
        for _ in 0..12 {
            terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
            assert!(terrain.surface_rows_processed() <= 3);
        }
        assert!(!terrain.surface_bakes.contains_key(&obsolete));
        assert_eq!(terrain.pending_surface_bakes(), 0);
        let new = terrain.instances[&1].cache.shared_surface();
        assert!(!Arc::ptr_eq(&old, &new));
        assert!(Arc::ptr_eq(
            &new,
            &terrain.instances[&2].cache.shared_surface()
        ));
        assert_eq!(terrain.instances[&1].cache.assets().count(), 4);
        assert_eq!(terrain.instances[&2].cache.assets().count(), 4);
    }

    #[test]
    fn surface_budget_covers_distinct_inputs_and_cancels_removed_objects() {
        let mut scene = scene();
        scene.terrains[0].field.paint([0., 0.], 3., 1., 1).unwrap();
        let mut second = scene.terrains[0].field.clone();
        second.paint([0., 0.], 3., 1., 2).unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("Second".into(), second.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(gana_core::TerrainAsset {
            mesh,
            field: second,
        });
        scene.objects[1].mesh = Some(mesh);
        let mut terrain = SceneTerrain::with_frame_budgets(8, 16, 20).unwrap();
        terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
        assert_eq!(terrain.surface_rows_processed(), 20);
        assert_eq!(terrain.pending_surface_bakes(), 1);
        let removed_key = TerrainSurfaceKey::of(&scene.terrains[0].field);
        scene.objects.remove(1);
        scene.objects[0].mesh = Some(mesh);
        terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
        assert!(terrain.surface_rows_processed() <= 20);
        assert!(!terrain.surface_bakes.contains_key(&removed_key));
        assert_eq!(terrain.pending_surface_bakes(), 1);
        terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
        assert_eq!(terrain.surface_rows_processed(), 14);
        assert!(terrain.surface_bakes.is_empty());
        assert!(terrain.instances.contains_key(&1));
        terrain.set_surface_row_budget(None).unwrap();
    }

    #[test]
    fn sculpted_terrain_with_new_mesh_reuses_surface_inputs() {
        let mut scene = scene();
        let mut field = scene.terrains[0].field.clone();
        field
            .sculpt(
                [0., 0.],
                gana_core::Brush {
                    mode: gana_core::BrushMode::Raise,
                    radius: 3.,
                    strength: 1.,
                },
            )
            .unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("Sculpted".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(gana_core::TerrainAsset { mesh, field });
        scene.objects[1].mesh = Some(mesh);
        let mut terrain = SceneTerrain::new(8).unwrap();
        terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
        assert!(Arc::ptr_eq(
            &terrain.instances[&1].cache.shared_surface(),
            &terrain.instances[&2].cache.shared_surface()
        ));
    }

    #[test]
    fn shared_build_budget_converges_after_surface_edits() {
        let mut scene = scene();
        let mut terrain = SceneTerrain::with_build_budget(4, 3).unwrap();
        assert!(terrain.set_build_budget(Some(0)).is_err());
        let mut loaded = 0;
        for _ in 0..20 {
            let frame = terrain.prepare(&scene, [0.; 3], 200., view(), 32).unwrap();
            assert!(frame.rebuilt_chunks <= 3);
            loaded += frame.loaded_chunks;
        }
        assert_eq!(loaded, 32);
        for id in [1, 2] {
            assert!(terrain.invalidate(id, [[0, 0], [16, 16]], true).unwrap());
        }
        let mut field = scene.terrains[0].field.clone();
        field
            .set_paint_weights(vec![[0, 255, 0, 0]; 17 * 17])
            .unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("Painted".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains[0] = gana_core::TerrainAsset { mesh, field };
        for object in &mut scene.objects {
            object.mesh = Some(mesh);
        }
        let mut rebuilt = 0;
        for _ in 0..20 {
            let frame = terrain.prepare(&scene, [0.; 3], 200., view(), 0).unwrap();
            assert!(frame.rebuilt_chunks <= 3);
            assert_eq!(frame.loaded_chunks, 0);
            rebuilt += frame.rebuilt_chunks;
        }
        assert_eq!(rebuilt, 32);
        let final_frame = terrain.prepare(&scene, [0.; 3], 200., view(), 0).unwrap();
        assert_eq!(final_frame.rebuilt_chunks, 0);
        assert!(final_frame
            .scene
            .assets
            .iter()
            .all(|asset| !asset.mesh.textures().is_empty()));
    }

    #[test]
    fn render_snapshot_keeps_draw_and_proxy_assets_without_scene_metadata() {
        let mut scene = scene();
        scene.visual_graph = Some("authoring document".repeat(100));
        let mesh = |size: f32| {
            gana_core::Mesh::new(
                vec![[0., 0., 0.], [size, 0., 0.], [0., size, 0.]],
                vec![[0, 1, 2]],
            )
            .unwrap()
        };
        let visible = scene
            .add_asset(MeshAsset::new("Visible".into(), mesh(0.2)).unwrap())
            .unwrap();
        let proxy = scene
            .add_asset(MeshAsset::new("Proxy".into(), mesh(0.3)).unwrap())
            .unwrap();
        let unused = scene
            .add_asset(MeshAsset::new("Unused".into(), mesh(0.4)).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 3,
            parent: None,
            mesh: Some(visible),
            material: None,
            name: "Visible".into(),
            transform: Transform::default(),
        });
        let world_view = WorldTerrainView {
            camera: [0.; 3],
            view_projection: [
                1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
            ],
            radius: 30.,
            lod: view(),
            max_new_chunks: 16,
            max_instances: 8,
        };
        let mut full = SceneTerrain::new(8).unwrap();
        let mut compact = SceneTerrain::new(8).unwrap();
        let full_frame = full
            .prepare_world(&mut RenderBatcher::default(), &scene, world_view)
            .unwrap();
        let compact_frame = compact
            .prepare_world_render_with_assets(
                &mut RenderBatcher::default(),
                &scene,
                world_view,
                &[proxy],
            )
            .unwrap();
        let signature = |frame: &WorldTerrainFrame| {
            frame
                .batches
                .iter()
                .map(|b| (b.mesh, b.material, b.mirrored, b.instances.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(signature(&full_frame), signature(&compact_frame));
        assert!(full_frame.scene.visual_graph.is_some());
        assert!(compact_frame.scene.visual_graph.is_none());
        assert!(compact_frame.scene.objects.is_empty());
        assert!(compact_frame.scene.asset(visible).is_some());
        assert!(compact_frame.scene.asset(proxy).is_some());
        assert!(compact_frame.scene.asset(unused).is_none());
        for batch in &compact_frame.batches {
            assert!(compact_frame.scene.asset(batch.mesh).is_some());
        }
    }

    #[test]
    #[ignore = "synthetic frame preparation timing benchmark"]
    fn render_snapshot_preparation_benchmark() {
        use std::hint::black_box;
        use std::time::Instant;
        let mut scene = scene();
        scene.visual_graph = Some("graph node metadata ".repeat(50_000));
        for id in 3..4003 {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Object {id} {}", "metadata ".repeat(12)),
                transform: Transform::default(),
            });
        }
        let view = WorldTerrainView {
            camera: [0.; 3],
            view_projection: [
                1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
            ],
            radius: 30.,
            lod: self::view(),
            max_new_chunks: 16,
            max_instances: 8,
        };
        let mut full = SceneTerrain::new(8).unwrap();
        let mut compact = SceneTerrain::new(8).unwrap();
        let mut full_batcher = RenderBatcher::default();
        let mut compact_batcher = RenderBatcher::default();
        black_box(full.prepare_world(&mut full_batcher, &scene, view).unwrap());
        black_box(
            compact
                .prepare_world_render(&mut compact_batcher, &scene, view)
                .unwrap(),
        );
        let start = Instant::now();
        for _ in 0..20 {
            black_box(full.prepare_world(&mut full_batcher, &scene, view).unwrap());
        }
        let full_time = start.elapsed();
        let start = Instant::now();
        for _ in 0..20 {
            black_box(
                compact
                    .prepare_world_render(&mut compact_batcher, &scene, view)
                    .unwrap(),
            );
        }
        println!(
            "20 frames, 4000 metadata objects and {} graph bytes: full {:?}, render snapshot {:?}",
            scene.visual_graph.as_ref().unwrap().len(),
            full_time,
            start.elapsed()
        );
    }

    #[test]
    #[ignore = "synthetic terrain discovery timing"]
    fn benchmark_automatic_seam_discovery() {
        use std::{hint::black_box, time::Instant};
        let mut bytes = b"P5\n65 65\n255\n".to_vec();
        bytes.resize(bytes.len() + 65 * 65, 0);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut terrain = SceneTerrain::new(4).unwrap();
        let start = Instant::now();
        terrain.prepare_automatic_seams(&scene).unwrap();
        let scheduled = start.elapsed();
        settle_automatic_seams(&mut terrain, &scene);
        let completed = start.elapsed();
        assert_eq!(terrain.seam_groups[0].len(), ids.len());
        let mut idle = Vec::new();
        for _ in 0..100 {
            let start = Instant::now();
            assert!(!black_box(terrain.prepare_automatic_seams(&scene).unwrap()));
            idle.push(start.elapsed());
        }
        idle.sort_unstable();
        eprintln!(
            "{} tiles, scheduling {scheduled:?}, completion {completed:?}, idle p50 {:?}, p95 {:?}",
            ids.len(),
            idle[50],
            idle[95]
        );
    }

    #[test]
    fn automatic_seams_finish_snapshots_when_streaming_only_adds_tiles() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        bytes.extend(0..15);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let first = scene.append_tiled_heightmap("First", &map, 3).unwrap();
        let original = scene.clone();
        let mut terrain = SceneTerrain::new(4).unwrap();
        terrain.prepare_automatic_seams(&scene).unwrap();

        let second = scene.append_tiled_heightmap("Second", &map, 3).unwrap();
        for object in &mut scene.objects {
            if second.contains(&object.id) {
                object.transform.position[0] += 100.;
            }
        }
        // The pending request must keep its original snapshot, even if the
        // worker has already completed and its result is waiting in the queue.
        terrain.prepare_automatic_seams(&scene).unwrap();
        assert!(terrain.automatic_seams.as_ref().unwrap().matches(&original));
        settle_automatic_seams(&mut terrain, &scene);
        assert_eq!(terrain.seam_groups, vec![first.clone(), second]);
        terrain.prepare(&scene, [0.; 3], 500., view(), 20).unwrap();
        let normal = terrain.seam_normals[&first[0]].clone();

        let third = scene.append_tiled_heightmap("Third", &map, 3).unwrap();
        for object in &mut scene.objects {
            if third.contains(&object.id) {
                object.transform.position[0] += 200.;
            }
        }
        settle_automatic_seams(&mut terrain, &scene);
        terrain.prepare(&scene, [0.; 3], 500., view(), 20).unwrap();
        assert!(normal.shares_storage(&terrain.seam_normals[&first[0]]));
    }

    #[test]
    fn automatic_seams_discard_obsolete_requests_and_keep_published_groups() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        bytes.extend(0..15);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut terrain = SceneTerrain::new(4).unwrap();
        terrain.prepare_automatic_seams(&scene).unwrap();
        // Replace the request before consuming its result.
        scene.objects[1].transform.rotation[1] = 20.;
        terrain.prepare_automatic_seams(&scene).unwrap();
        settle_automatic_seams(&mut terrain, &scene);
        assert!(terrain.seam_groups.is_empty());
        scene.objects[1].transform.rotation[1] = 0.;
        terrain.prepare_automatic_seams(&scene).unwrap();
        settle_automatic_seams(&mut terrain, &scene);
        assert_eq!(terrain.seam_groups, vec![ids.clone()]);
        terrain.prepare(&scene, [0.; 3], 100., view(), 10).unwrap();
        let normals = terrain.seam_normals[&ids[0]].clone();

        // An unrelated terrain addition leaves the existing group usable.
        let mut extra = b"P5\n3 3\n255\n".to_vec();
        extra.extend(20..29);
        let extra = gana_core::TiledHeightmap::decode(&extra).unwrap();
        let added = scene.append_tiled_heightmap("Other", &extra, 3).unwrap();
        scene
            .objects
            .iter_mut()
            .find(|o| o.id == added[0])
            .unwrap()
            .transform
            .position[0] += 100.;
        terrain.prepare_automatic_seams(&scene).unwrap();
        assert_eq!(terrain.seam_groups, vec![ids.clone()]);
        settle_automatic_seams(&mut terrain, &scene);
        terrain.prepare(&scene, [0.; 3], 100., view(), 10).unwrap();
        assert!(normals.shares_storage(&terrain.seam_normals[&ids[0]]));
    }

    #[test]
    fn automatic_seams_isolate_a_bad_border_in_a_connected_world() {
        let mut bytes = b"P5\n13 3\n255\n".to_vec();
        bytes.extend((0..39).map(|i| i as u8));
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mesh = scene
            .objects
            .iter()
            .find(|o| o.id == ids[0])
            .unwrap()
            .mesh
            .unwrap();
        scene
            .terrains
            .iter_mut()
            .find(|t| t.mesh == mesh)
            .unwrap()
            .field
            .sculpt(
                [1., 0.],
                gana_core::Brush {
                    mode: gana_core::BrushMode::Raise,
                    radius: 1.5,
                    strength: 2.,
                },
            )
            .unwrap();
        let mut terrain = SceneTerrain::new(4).unwrap();
        terrain.prepare_automatic_seams(&scene).unwrap();
        settle_automatic_seams(&mut terrain, &scene);
        settle_automatic_seams(&mut terrain, &scene);
        assert_eq!(terrain.seam_groups, vec![ids[2..].to_vec()]);
        terrain.prepare(&scene, [0.; 3], 100., view(), 20).unwrap();
        assert_eq!(terrain.seam_normals.len(), 4);
    }

    #[test]
    fn automatic_seams_keep_independent_valid_neighborhoods() {
        let mut scene = Scene::default();
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        bytes.extend(0..15);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let valid = scene.append_tiled_heightmap("Valid", &map, 3).unwrap();
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        bytes.extend((0..15).map(|i| (i * i) as u8));
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let invalid = scene.append_tiled_heightmap("Invalid", &map, 3).unwrap();
        for object in &mut scene.objects {
            if invalid.contains(&object.id) {
                object.transform.position[0] += 100.;
            }
        }
        let mesh = scene
            .objects
            .iter()
            .find(|o| o.id == invalid[0])
            .unwrap()
            .mesh
            .unwrap();
        scene
            .terrains
            .iter_mut()
            .find(|t| t.mesh == mesh)
            .unwrap()
            .field
            .sculpt(
                [1., 0.],
                gana_core::Brush {
                    mode: gana_core::BrushMode::Raise,
                    radius: 1.5,
                    strength: 2.,
                },
            )
            .unwrap();
        let mut terrain = SceneTerrain::new(4).unwrap();
        terrain.prepare_automatic_seams(&scene).unwrap();
        settle_automatic_seams(&mut terrain, &scene);
        settle_automatic_seams(&mut terrain, &scene);
        assert_eq!(terrain.seam_groups, vec![valid.clone()]);
        terrain.prepare(&scene, [0.; 3], 200., view(), 10).unwrap();
        assert!(valid.iter().all(|id| terrain.seam_normals.contains_key(id)));
        assert!(invalid
            .iter()
            .all(|id| !terrain.seam_normals.contains_key(id)));
    }

    #[test]
    fn automatic_seams_publish_reuse_and_recover_after_edits() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        bytes.extend((0..15).map(|i| (i * i) as u8));
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut terrain = SceneTerrain::new(4).unwrap();
        assert!(terrain.prepare_automatic_seams(&scene).unwrap());
        settle_automatic_seams(&mut terrain, &scene);
        settle_automatic_seams(&mut terrain, &scene);
        settle_automatic_seams(&mut terrain, &scene);
        settle_automatic_seams(&mut terrain, &scene);
        assert_eq!(terrain.seam_groups, vec![ids.clone()]);
        terrain.prepare(&scene, [0.; 3], 100., view(), 10).unwrap();
        assert_eq!(
            terrain.seam_normals[&ids[0]][&[2, 1]],
            terrain.seam_normals[&ids[1]][&[0, 1]]
        );
        assert!(!terrain.prepare_automatic_seams(&scene).unwrap());
        settle_automatic_seams(&mut terrain, &scene);

        let mesh = scene
            .objects
            .iter()
            .find(|o| o.id == ids[0])
            .unwrap()
            .mesh
            .unwrap();
        let field = &mut scene
            .terrains
            .iter_mut()
            .find(|t| t.mesh == mesh)
            .unwrap()
            .field;
        let original = field.clone();
        field
            .sculpt(
                [1., 0.],
                gana_core::Brush {
                    mode: gana_core::BrushMode::Raise,
                    radius: 1.5,
                    strength: 2.,
                },
            )
            .unwrap();
        assert!(terrain.prepare_automatic_seams(&scene).unwrap());
        settle_automatic_seams(&mut terrain, &scene);
        settle_automatic_seams(&mut terrain, &scene);
        settle_automatic_seams(&mut terrain, &scene);
        settle_automatic_seams(&mut terrain, &scene);
        assert!(terrain.seam_groups.is_empty());
        terrain.prepare(&scene, [0.; 3], 100., view(), 10).unwrap();
        assert!(terrain.seam_normals.is_empty());

        scene
            .terrains
            .iter_mut()
            .find(|t| t.mesh == mesh)
            .unwrap()
            .field = original;
        assert!(terrain.prepare_automatic_seams(&scene).unwrap());
        settle_automatic_seams(&mut terrain, &scene);
        settle_automatic_seams(&mut terrain, &scene);
        settle_automatic_seams(&mut terrain, &scene);
        settle_automatic_seams(&mut terrain, &scene);
        assert_eq!(terrain.seam_groups, vec![ids.clone()]);
        terrain.prepare(&scene, [0.; 3], 100., view(), 10).unwrap();
        assert_eq!(terrain.seam_normals.len(), 2);
        scene
            .objects
            .iter_mut()
            .find(|o| o.id == ids[1])
            .unwrap()
            .transform
            .rotation[1] = 15.;
        assert!(terrain.prepare_automatic_seams(&scene).unwrap());
        settle_automatic_seams(&mut terrain, &scene);
        settle_automatic_seams(&mut terrain, &scene);
        settle_automatic_seams(&mut terrain, &scene);
        settle_automatic_seams(&mut terrain, &scene);
        assert!(terrain.seam_groups.is_empty());
    }

    #[test]
    fn shared_normals_publish_for_more_than_256_terrain_tiles() {
        let mut bytes = b"P5\n35 35\n255\n".to_vec();
        bytes.extend((0..35 * 35).map(|i| ((i / 35 + i % 35) % 255) as u8));
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut terrain = SceneTerrain::new(4).unwrap();
        assert_eq!(terrain.discover_seam_groups(&scene, &ids).unwrap(), 1);
        assert!(terrain.refresh_seam_normals(&scene).unwrap());
        assert_eq!(terrain.seam_normals.len(), 289);
        assert!(!terrain.refresh_seam_normals(&scene).unwrap());
    }

    #[test]
    fn configured_seam_groups_refresh_and_can_be_removed() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        for z in 0..3 {
            for x in 0..5 {
                bytes.push((x * x * 5 + z * 3) as u8);
            }
        }
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut terrain = SceneTerrain::new(4).unwrap();
        assert!(terrain.set_seam_groups(vec![vec![ids[0], ids[0]]]).is_err());
        terrain.set_seam_groups(vec![ids.clone()]).unwrap();
        let first = terrain.prepare(&scene, [0.; 3], 100., view(), 10).unwrap();
        assert!(first.rebuilt_chunks > 0);
        let a = terrain.seam_normals[&ids[0]][&[2, 1]];
        let b = terrain.seam_normals[&ids[1]][&[0, 1]];
        assert_eq!(a, b);
        assert_eq!(
            terrain
                .prepare(&scene, [0.; 3], 100., view(), 0)
                .unwrap()
                .rebuilt_chunks,
            0
        );
        let before = terrain.seam_normals.clone();
        scene
            .sculpt_terrain_tiles(
                &ids,
                [0.5, 0.5],
                gana_core::Brush {
                    mode: gana_core::BrushMode::Raise,
                    radius: 2.,
                    strength: 2.,
                },
            )
            .unwrap();
        terrain.prepare(&scene, [0.; 3], 100., view(), 10).unwrap();
        assert_ne!(terrain.seam_normals, before);
        scene.objects[1].transform.position[0] += 0.25;
        assert!(terrain.prepare(&scene, [0.; 3], 100., view(), 0).is_err());
        scene.objects[1].transform.position[0] -= 0.25;
        terrain.set_seam_groups(vec![]).unwrap();
        let frame = terrain.prepare(&scene, [0.; 3], 100., view(), 10).unwrap();
        assert!(frame.rebuilt_chunks > 0);
        assert!(terrain.seam_normals.is_empty());
    }

    #[test]
    fn discovered_groups_are_enabled_atomically() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        bytes.extend([0; 15]);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut terrain = SceneTerrain::new(4).unwrap();
        assert_eq!(terrain.discover_seam_groups(&scene, &ids).unwrap(), 1);
        terrain.prepare(&scene, [0.; 3], 100., view(), 10).unwrap();
        scene
            .sculpt_terrain_tiles(
                &ids[..1],
                [0., 0.],
                gana_core::Brush {
                    mode: gana_core::BrushMode::Raise,
                    radius: 1.,
                    strength: 2.,
                },
            )
            .unwrap();
        assert!(terrain.discover_seam_groups(&scene, &ids).is_err());
        assert_eq!(terrain.seam_groups, vec![ids]);
    }

    #[test]
    fn seam_refresh_resolves_ids_after_scene_reordering() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        bytes.extend([0; 15]);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut terrain = SceneTerrain::new(4).unwrap();
        terrain.discover_seam_groups(&scene, &ids).unwrap();
        assert!(terrain.refresh_seam_normals(&scene).unwrap());
        let expected = terrain.seam_normals.clone();
        scene.objects.reverse();
        assert!(!terrain.refresh_seam_normals(&scene).unwrap());
        let removed = scene.objects.pop().unwrap();
        assert!(terrain.refresh_seam_normals(&scene).is_err());
        scene.objects.push(removed);
        assert!(!terrain.refresh_seam_normals(&scene).unwrap());
        assert_eq!(terrain.seam_normals, expected);
    }

    #[test]
    fn seam_refresh_reuses_unaffected_groups_and_is_atomic_on_error() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        bytes.extend([0; 15]);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let first = scene.append_tiled_heightmap("First", &map, 3).unwrap();
        let second = scene.append_tiled_heightmap("Second", &map, 3).unwrap();
        for object in &mut scene.objects {
            if second.contains(&object.id) {
                object.transform.position[0] += 100.;
            }
        }
        let mut terrain = SceneTerrain::new(4).unwrap();
        terrain
            .set_seam_groups(vec![first.clone(), second.clone()])
            .unwrap();
        terrain.prepare(&scene, [0.; 3], 200., view(), 16).unwrap();
        let expected = terrain.seam_normals.clone();
        let unchanged = &terrain.seam_group_cache[1].as_ref().unwrap().1[&second[0]] as *const _;
        assert!(terrain
            .invalidate(first[0], [[0, 0], [0, 0]], false)
            .unwrap());
        assert!(terrain.seam_group_cache[0].is_some());
        assert!(terrain.seam_group_cache[1].is_some());
        let object = scene.objects.iter_mut().find(|o| o.id == first[0]).unwrap();
        object.transform.position[0] += 0.25;
        assert!(terrain.refresh_seam_normals(&scene).is_err());
        assert_eq!(terrain.seam_normals, expected);
        assert!(terrain.seam_group_cache[0].is_some());
        scene
            .objects
            .iter_mut()
            .find(|o| o.id == first[0])
            .unwrap()
            .transform
            .position[0] -= 0.25;
        assert!(terrain.refresh_seam_normals(&scene).unwrap());
        assert_eq!(terrain.seam_normals, expected);
        for &id in &second {
            assert!(terrain.seam_normals[&id].shares_storage(&expected[&id]));
        }
        assert_eq!(
            unchanged,
            &terrain.seam_group_cache[1].as_ref().unwrap().1[&second[0]] as *const _
        );
        assert!(!terrain.refresh_seam_normals(&scene).unwrap());
    }

    #[test]
    fn seam_pair_budget_is_shared_across_groups() {
        let mut bytes = b"P5\n7 7\n255\n".to_vec();
        bytes.extend(0..49);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let first = scene.append_tiled_heightmap("First", &map, 3).unwrap();
        let second = scene.append_tiled_heightmap("Second", &map, 3).unwrap();
        for object in &mut scene.objects {
            if second.contains(&object.id) {
                object.transform.position[0] += 100.;
            }
        }
        let mut terrain = SceneTerrain::new(4).unwrap();
        terrain.set_seam_sample_budget(Some(3)).unwrap();
        assert!(terrain.set_seam_pair_budget(Some(0)).is_err());
        terrain.set_seam_pair_budget(Some(3)).unwrap();
        assert!(terrain.set_seam_finalize_budget(Some(0)).is_err());
        terrain.set_seam_finalize_budget(Some(2)).unwrap();
        assert!(terrain.set_seam_alignment_budget(Some(0)).is_err());
        terrain.set_seam_alignment_budget(Some(2)).unwrap();
        assert!(terrain.set_seam_capture_budget(Some(0)).is_err());
        terrain.set_seam_capture_budget(Some(2)).unwrap();
        assert!(terrain.set_seam_publish_budget(Some(0)).is_err());
        terrain.set_seam_publish_budget(Some(2)).unwrap();
        terrain
            .set_seam_groups(vec![first.clone(), second.clone()])
            .unwrap();
        let mut pairs = 0;
        let mut finalized = 0;
        let mut aligned = 0;
        let mut captured = 0;
        let mut published = 0;
        for _ in 0..1000 {
            terrain.refresh_seam_normals(&scene).unwrap();
            assert!(terrain.seam_pairs_processed() <= 3);
            assert!(terrain.seam_samples_processed() <= 3);
            assert!(terrain.seam_finalize_pairs_processed() <= 2);
            assert!(terrain.seam_alignment_tiles_processed() <= 2);
            assert!(terrain.seam_capture_tiles_processed() <= 2);
            assert!(terrain.seam_publish_tiles_processed() <= 2);
            pairs += terrain.seam_pairs_processed();
            finalized += terrain.seam_finalize_pairs_processed();
            aligned += terrain.seam_alignment_tiles_processed();
            captured += terrain.seam_capture_tiles_processed();
            published += terrain.seam_publish_tiles_processed();
            if terrain.pending_seam_objects() == 0 {
                break;
            }
            assert!(terrain.seam_normals.is_empty());
        }
        // Each 3 by 3 group has 20 touching edge or corner pairs.
        assert_eq!(pairs, 40);
        assert_eq!(finalized, 40);
        // Alignment counts tile operations and batches of tree work.
        assert!(aligned > 36);
        assert_eq!(captured, 18);
        assert_eq!(published, 18);
        assert_eq!(terrain.pending_seam_objects(), 0);
        assert_eq!(terrain.seam_normals.len(), first.len() + second.len());
    }

    #[test]
    fn partial_seam_capture_restarts_when_captured_height_changes() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        bytes.extend(0..15);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut terrain = SceneTerrain::new(4).unwrap();
        terrain.set_seam_capture_budget(Some(1)).unwrap();
        terrain.set_seam_groups(vec![ids.clone()]).unwrap();
        terrain.refresh_seam_normals(&scene).unwrap();
        assert_eq!(terrain.seam_work[0].as_ref().unwrap().fields.len(), 1);
        let mesh = scene
            .objects
            .iter()
            .find(|o| o.id == ids[0])
            .unwrap()
            .mesh
            .unwrap();
        let field = &mut scene
            .terrains
            .iter_mut()
            .find(|t| t.mesh == mesh)
            .unwrap()
            .field;
        let (width, depth, spacing) = field.dimensions();
        let mut heights = field.heights().to_vec();
        heights[width + 1] += 2.;
        *field = HeightField::new(width, depth, spacing, heights).unwrap();
        terrain.refresh_seam_normals(&scene).unwrap();
        let work = terrain.seam_work[0].as_ref().unwrap();
        assert_eq!(work.fields.len(), 1);
        assert!(work.fields[0].matches_field(scene.terrain(mesh).unwrap()));
        for _ in 0..10 {
            terrain.refresh_seam_normals(&scene).unwrap();
            if terrain.pending_seam_objects() == 0 {
                break;
            }
        }
        let plain: gana_core::TerrainSeamNormals = terrain
            .seam_normals
            .iter()
            .map(|(&id, set)| (id, (**set).clone()))
            .collect();
        assert_eq!(plain, scene.terrain_seam_normals(&ids).unwrap());
    }

    #[test]
    fn paint_edits_preserve_completed_and_pending_seam_work() {
        let mut bytes = b"P5\n5 5\n255\n".to_vec();
        bytes.extend(0..25);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut terrain = SceneTerrain::new(4).unwrap();
        terrain.set_seam_groups(vec![ids.clone()]).unwrap();
        terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
        let previous = terrain.seam_normals.clone();
        let mesh = scene
            .objects
            .iter()
            .find(|o| o.id == ids[0])
            .unwrap()
            .mesh
            .unwrap();
        scene
            .terrains
            .iter_mut()
            .find(|t| t.mesh == mesh)
            .unwrap()
            .field
            .paint([0., 0.], 1., 1., 1)
            .unwrap();
        terrain.invalidate(ids[0], [[0, 0], [2, 2]], true).unwrap();
        terrain.refresh_seam_normals(&scene).unwrap();
        assert_eq!(terrain.seam_samples_processed(), 0);
        for (id, old) in previous {
            assert!(old.shares_storage(&terrain.seam_normals[&id]));
        }

        terrain.set_seam_sample_budget(Some(1)).unwrap();
        terrain.seam_group_cache[0] = None;
        terrain.seam_signature = None;
        for _ in 0..10 {
            terrain.refresh_seam_normals(&scene).unwrap();
            if terrain.seam_work[0]
                .as_ref()
                .is_some_and(|work| work.bake.is_some())
            {
                break;
            }
        }
        let remaining = terrain.seam_work[0]
            .as_ref()
            .unwrap()
            .bake
            .as_ref()
            .unwrap()
            .remaining_samples();
        scene
            .terrains
            .iter_mut()
            .find(|t| t.mesh == mesh)
            .unwrap()
            .field
            .paint([0., 0.], 1., 1., 2)
            .unwrap();
        terrain.invalidate(ids[0], [[0, 0], [2, 2]], true).unwrap();
        terrain.refresh_seam_normals(&scene).unwrap();
        let after = terrain.seam_work[0]
            .as_ref()
            .unwrap()
            .bake
            .as_ref()
            .unwrap()
            .remaining_samples();
        assert_eq!(after, remaining - 1);
    }

    #[test]
    fn identical_rebaked_normals_do_not_rebuild_resident_chunks() {
        let mut bytes = b"P5\n5 5\n255\n".to_vec();
        bytes.extend(0..25);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut terrain = SceneTerrain::new(4).unwrap();
        terrain.set_seam_groups(vec![ids.clone()]).unwrap();
        terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
        let previous = terrain.seam_normals.clone();
        terrain.seam_group_cache[0] = None;
        terrain.seam_signature = None;
        assert!(terrain.refresh_seam_normals(&scene).unwrap());
        assert_eq!(terrain.seam_normals, previous);
        let frame = terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
        assert_eq!(frame.rebuilt_chunks, 0);
        assert!(terrain.seam_updates.is_empty());
        terrain.set_seam_groups(Vec::new()).unwrap();
        let frame = terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
        assert!(frame.rebuilt_chunks > 0);
        assert!(terrain.seam_normals.is_empty());
    }

    #[test]
    fn seam_sample_budget_retains_previous_normals_until_all_groups_finish() {
        let mut bytes = b"P5\n5 5\n255\n".to_vec();
        bytes.extend(0..25);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut terrain = SceneTerrain::with_frame_budgets(4, 16, 64).unwrap();
        assert!(terrain.set_seam_sample_budget(Some(0)).is_err());
        terrain.set_seam_sample_budget(Some(2)).unwrap();
        terrain.set_seam_pair_budget(Some(2)).unwrap();
        terrain.set_seam_groups(vec![ids.clone()]).unwrap();
        for _ in 0..100 {
            terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
            assert!(terrain.seam_samples_processed() <= 2);
            assert!(terrain.seam_pairs_processed() <= 2);
            if terrain.pending_seam_objects() == 0 {
                break;
            }
            assert!(terrain.seam_normals.is_empty());
        }
        assert_eq!(terrain.pending_seam_objects(), 0);
        let previous = terrain.seam_normals.clone();
        let plain = |sets: &TerrainSeamNormalSets| -> gana_core::TerrainSeamNormals {
            sets.iter()
                .map(|(&id, normals)| (id, (**normals).clone()))
                .collect()
        };
        assert_eq!(plain(&previous), scene.terrain_seam_normals(&ids).unwrap());
        terrain.set_build_budget(Some(1)).unwrap();
        scene
            .sculpt_terrain_tiles(
                &ids,
                [0.5, 0.5],
                gana_core::Brush {
                    mode: gana_core::BrushMode::Raise,
                    radius: 2.,
                    strength: 2.,
                },
            )
            .unwrap();
        terrain.invalidate(ids[0], [[0, 0], [2, 2]], false).unwrap();
        let frame = terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
        assert!(!frame.batches.is_empty());
        assert_eq!(terrain.pending_seam_objects(), ids.len());
        assert_eq!(terrain.seam_normals, previous);
        // A second edit must replace the in-flight snapshot even without an
        // explicit invalidation for every affected tile.
        scene
            .sculpt_terrain_tiles(
                &ids,
                [1., 0.],
                gana_core::Brush {
                    mode: gana_core::BrushMode::Raise,
                    radius: 1.5,
                    strength: 1.,
                },
            )
            .unwrap();
        for _ in 0..100 {
            terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
            assert!(terrain.seam_samples_processed() <= 2);
            assert!(terrain.seam_pairs_processed() <= 2);
            if terrain.pending_seam_objects() == 0 {
                break;
            }
            assert_eq!(terrain.seam_normals, previous);
        }
        assert_eq!(terrain.pending_seam_objects(), 0);
        assert_eq!(
            plain(&terrain.seam_normals),
            scene.terrain_seam_normals(&ids).unwrap()
        );
        assert_ne!(terrain.seam_normals, previous);
        for id in ids {
            assert_eq!(terrain.instances[&id].cache.assets().count(), 1);
        }
    }

    #[test]
    fn border_comparison_budget_is_shared_and_eventually_clears_updates() {
        let mut bytes = b"P5\n5 5\n255\n".to_vec();
        bytes.extend(0..25);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut terrain = SceneTerrain::new(4).unwrap();
        assert!(terrain.set_border_comparison_budget(Some(0)).is_err());
        terrain.set_border_comparison_budget(Some(1)).unwrap();
        terrain.set_seam_groups(vec![ids]).unwrap();
        let mut compared = 0;
        for _ in 0..100 {
            terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
            let used = terrain.border_comparisons_processed();
            assert!(used <= 1);
            compared += used;
            if terrain.seam_updates.is_empty() && terrain.instances.len() == 4 {
                break;
            }
        }
        assert!(compared > 1);
        assert!(terrain.seam_updates.is_empty());
        terrain.set_seam_groups(Vec::new()).unwrap();
        for _ in 0..100 {
            terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
            assert!(terrain.border_comparisons_processed() <= 1);
            if terrain.seam_updates.is_empty() {
                break;
            }
        }
        assert!(terrain.seam_updates.is_empty());
    }

    #[test]
    fn seam_refresh_detects_replaced_field_with_same_mesh_id() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        bytes.extend(0..15);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut terrain = SceneTerrain::new(4).unwrap();
        terrain.set_seam_groups(vec![ids.clone()]).unwrap();
        terrain.refresh_seam_normals(&scene).unwrap();
        let before = terrain.seam_normals.clone();
        scene.terrains.reverse();
        assert!(!terrain.refresh_seam_normals(&scene).unwrap());
        let mesh = scene
            .objects
            .iter()
            .find(|o| o.id == ids[0])
            .unwrap()
            .mesh
            .unwrap();
        let asset = scene.terrains.iter_mut().find(|t| t.mesh == mesh).unwrap();
        let (width, depth, spacing) = asset.field.dimensions();
        let mut heights = asset.field.heights().to_vec();
        heights[width + 1] += 2.;
        asset.field = HeightField::new(width, depth, spacing, heights).unwrap();
        assert!(terrain.refresh_seam_normals(&scene).unwrap());
        assert_ne!(terrain.seam_normals, before);
    }

    #[test]
    #[ignore = "synthetic terrain normal publication benchmark"]
    fn benchmark_shared_seam_publication() {
        use std::{hint::black_box, time::Instant};
        let mut bytes = b"P5\n257 257\n255\n".to_vec();
        bytes.extend((0..257 * 257).map(|i| (i % 251) as u8));
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 17).unwrap();
        let mut bake = TerrainSeamBake::new(&scene, &ids).unwrap();
        bake.step(usize::MAX).unwrap();
        let sets = bake.finish_shared().unwrap();
        for shared in [false, true] {
            let start = Instant::now();
            for _ in 0..20 {
                if shared {
                    black_box(sets.clone());
                } else {
                    let copied: Vec<_> = sets
                        .values()
                        .map(|set| {
                            let [width, depth] = set.dimensions();
                            gana_core::TerrainEdgeNormalSet::new(width, depth, (**set).clone())
                                .unwrap()
                        })
                        .collect();
                    black_box(copied);
                }
            }
            eprintln!(
                "{} tiles, 20 publications, shared={shared}: {:?}",
                sets.len(),
                start.elapsed()
            );
        }
    }

    #[test]
    #[ignore = "synthetic terrain seam refresh benchmark"]
    fn benchmark_incremental_seam_groups() {
        use std::time::Instant;
        let mut bytes = b"P5\n33 33\n255\n".to_vec();
        bytes.extend((0..1089).map(|i| (i % 251) as u8));
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let mut groups = Vec::new();
        for index in 0..12 {
            let ids = scene.append_tiled_heightmap("Ground", &map, 17).unwrap();
            for object in &mut scene.objects {
                if ids.contains(&object.id) {
                    object.transform.position[0] += index as f32 * 100.;
                }
            }
            groups.push(ids);
        }
        let mut terrain = SceneTerrain::new(8).unwrap();
        terrain.set_seam_groups(groups).unwrap();
        terrain.refresh_seam_normals(&scene).unwrap();
        for full in [true, false] {
            let start = Instant::now();
            for _ in 0..10 {
                terrain.seam_signature = None;
                if full {
                    terrain.seam_group_cache.fill(None);
                } else {
                    terrain.seam_group_cache[0] = None;
                }
                assert!(terrain.refresh_seam_normals(&scene).unwrap());
            }
            eprintln!(
                "12 groups, 10 refreshes, full={full}: {:?}",
                start.elapsed()
            );
        }
    }

    #[test]
    fn unchanged_seam_fast_path_cancels_reverted_work() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        bytes.extend(0..15);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut terrain = SceneTerrain::new(4).unwrap();
        terrain.set_seam_groups(vec![ids.clone()]).unwrap();
        terrain.refresh_seam_normals(&scene).unwrap();
        let previous = terrain.seam_normals.clone();
        let mesh = scene
            .objects
            .iter()
            .find(|o| o.id == ids[0])
            .unwrap()
            .mesh
            .unwrap();
        let field = &mut scene
            .terrains
            .iter_mut()
            .find(|t| t.mesh == mesh)
            .unwrap()
            .field;
        let original = field.clone();
        let (width, depth, spacing) = field.dimensions();
        let mut heights = field.heights().to_vec();
        heights[width + 1] += 2.;
        *field = HeightField::new(width, depth, spacing, heights).unwrap();
        terrain.set_seam_capture_budget(Some(1)).unwrap();
        assert!(!terrain.refresh_seam_normals(&scene).unwrap());
        assert!(terrain.pending_seam_objects() > 0);
        scene
            .terrains
            .iter_mut()
            .find(|t| t.mesh == mesh)
            .unwrap()
            .field = original;
        assert!(!terrain.refresh_seam_normals(&scene).unwrap());
        assert_eq!(terrain.pending_seam_objects(), 0);
        assert!(terrain.seam_work.iter().all(Option::is_none));
        assert_eq!(terrain.seam_normals, previous);
    }

    #[test]
    #[ignore = "synthetic unchanged terrain selection benchmark"]
    fn benchmark_unchanged_seam_refresh() {
        use std::{hint::black_box, time::Instant};
        let mut bytes = b"P5\n257 257\n255\n".to_vec();
        bytes.extend(vec![0; 257 * 257]);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 17).unwrap();
        let mut terrain = SceneTerrain::new(4).unwrap();
        terrain.set_seam_groups(vec![ids.clone()]).unwrap();
        terrain.refresh_seam_normals(&scene).unwrap();
        let mut samples = Vec::new();
        let start = Instant::now();
        for _ in 0..1000 {
            let step = Instant::now();
            assert!(!black_box(terrain.refresh_seam_normals(&scene).unwrap()));
            samples.push(step.elapsed());
        }
        let elapsed = start.elapsed();
        samples.sort_unstable();
        eprintln!(
            "{} unchanged tiles, 1,000 refreshes: total={elapsed:?}, p95={:?}, peak={:?}",
            ids.len(),
            samples[950],
            samples.last().unwrap()
        );
    }

    #[test]
    #[ignore = "synthetic terrain lookup benchmark"]
    fn benchmark_seam_signature_with_many_unrelated_objects() {
        use std::{hint::black_box, time::Instant};
        let mut bytes = b"P5\n17 17\n255\n".to_vec();
        bytes.extend([0; 289]);
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut unrelated = scene.objects[0].clone();
        unrelated.mesh = None;
        let others: Vec<_> = (10_000..30_000)
            .map(|id| {
                let mut object = unrelated.clone();
                object.id = id;
                object
            })
            .collect();
        scene.objects.splice(0..0, others);
        let mut terrain = SceneTerrain::new(4).unwrap();
        terrain.set_seam_groups(vec![ids.clone()]).unwrap();
        terrain.refresh_seam_normals(&scene).unwrap();
        let start = Instant::now();
        for _ in 0..20 {
            for id in &ids {
                black_box(scene.objects.iter().find(|o| o.id == *id).unwrap());
            }
        }
        let linear = start.elapsed();
        let start = Instant::now();
        for _ in 0..20 {
            assert!(!black_box(terrain.refresh_seam_normals(&scene).unwrap()));
        }
        eprintln!(
            "{} terrain IDs among {} objects: repeated lookup {:?}, full indexed signature {:?}",
            ids.len(),
            scene.objects.len(),
            linear,
            start.elapsed()
        );
    }

    #[test]
    fn surface_edits_refresh_all_resident_chunks_without_loading_more() {
        let mut scene = scene();
        scene.objects.truncate(1);
        let mut terrain = SceneTerrain::new(4).unwrap();
        terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
        terrain.invalidate(1, [[0, 0], [0, 0]], true).unwrap();
        let mut field = scene.terrains[0].field.clone();
        field
            .set_layer_texture(
                1,
                Some(gana_core::Texture::new(1, 1, vec![20, 80, 30, 255]).unwrap()),
            )
            .unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("Painted terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains[0] = gana_core::TerrainAsset { mesh, field };
        scene.objects[0].mesh = Some(mesh);
        let frame = terrain.prepare(&scene, [0.; 3], 100., view(), 0).unwrap();
        assert_eq!(frame.loaded_chunks, 0);
        assert_eq!(frame.rebuilt_chunks, 16);
        assert!(frame
            .scene
            .assets
            .iter()
            .all(|asset| !asset.mesh.textures().is_empty()));
    }

    #[test]
    fn localized_edits_rebuild_only_affected_terrain_chunks() {
        let mut scene = scene();
        scene.objects.truncate(1);
        let mut terrain = SceneTerrain::new(4).unwrap();
        terrain.prepare(&scene, [0.; 3], 100., view(), 16).unwrap();
        assert!(!terrain.invalidate(99, [[0, 0], [1, 1]], false).unwrap());
        assert!(terrain.invalidate(1, [[17, 0], [17, 0]], false).is_err());
        assert!(terrain.invalidate(1, [[1, 1], [1, 1]], false).unwrap());
        assert!(terrain.invalidate(1, [[2, 2], [2, 2]], false).unwrap());
        let mut heights = vec![0.; 17 * 17];
        heights[17 + 1] = 1.;
        let field = HeightField::new(17, 17, 1., heights).unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("Edited terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains[0] = gana_core::TerrainAsset { mesh, field };
        scene.objects[0].mesh = Some(mesh);
        let frame = terrain.prepare(&scene, [0.; 3], 100., view(), 0).unwrap();
        assert_eq!(frame.loaded_chunks, 0);
        assert_eq!(frame.removed_chunks, 0);
        assert!(frame.rebuilt_chunks > 0 && frame.rebuilt_chunks < 16);
        assert_eq!(
            terrain
                .prepare(&scene, [0.; 3], 100., view(), 0)
                .unwrap()
                .rebuilt_chunks,
            0
        );
    }

    #[test]
    fn ordered_world_combines_terrain_and_sorts_transparent_instances() {
        let mut scene = scene();
        scene.objects[0].transform.position = [0.; 3];
        scene.objects[1].transform.position = [1000., 0., 0.];
        let mesh = gana_core::Mesh::new(
            vec![[-0.2, -0.2, 0.], [0.2, -0.2, 0.], [0., 0.2, 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let id = scene
            .add_asset(MeshAsset::new("Glass".into(), mesh).unwrap())
            .unwrap();
        for (object, z) in [(3, -0.5), (4, 0.5)] {
            scene.objects.push(SceneObject {
                id: object,
                parent: None,
                mesh: Some(id),
                name: "Glass".into(),
                material: Some(Material {
                    base_color: [1., 1., 1., 0.5],
                    ..Default::default()
                }),
                transform: Transform {
                    position: [0., 0., z],
                    ..Default::default()
                },
            });
        }
        let view = WorldTerrainView {
            camera: [0.; 3],
            view_projection: [
                1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
            ],
            radius: 30.,
            lod: view(),
            max_new_chunks: 16,
            max_instances: 8,
        };
        let mut terrain = SceneTerrain::new(8).unwrap();
        let mut batcher = RenderBatcher::default();
        assert!(terrain
            .prepare_world_ordered(&mut batcher, &scene, view, [0.; 3])
            .is_err());
        let frame = terrain
            .prepare_world_ordered(&mut batcher, &scene, view, [0., 0., 1.])
            .unwrap();
        assert!(frame.terrain.loaded_chunks > 0);
        assert!(frame.terrain.visible_terrain_instances > 0);
        assert!(!frame.passes.opaque.is_empty());
        let objects: Vec<_> = frame
            .passes
            .transparent
            .iter()
            .flat_map(|b| b.instances.iter().map(|i| i.object))
            .collect();
        assert_eq!(objects, vec![4, 3]);
    }

    #[test]
    fn render_snapshots_keep_water_metadata_without_copying_the_binding_catalog() {
        let mut scene = scene();
        scene.water_waves = gana_core::WaterWaves::new(vec![gana_core::WaterWave {
            direction: [1., 0.],
            amplitude: 0.1,
            wavelength: 2.,
            speed: 1.,
            phase: 0.,
        }])
        .unwrap();
        scene
            .virtual_texture_bindings
            .push(gana_core::VirtualTextureBinding {
                mesh: scene.assets[0].id,
                material: 0,
                channel: gana_core::MaterialTextureChannel::BaseColor,
                manifest: "textures/ground.gvt".into(),
            });
        let view = WorldTerrainView {
            camera: [0.; 3],
            view_projection: [
                1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
            ],
            radius: 30.,
            lod: view(),
            max_new_chunks: 16,
            max_instances: 8,
        };
        let mut terrain = SceneTerrain::new(8).unwrap();
        let frame = terrain
            .prepare_world_render(&mut RenderBatcher::default(), &scene, view)
            .unwrap();
        assert!(frame.scene.virtual_texture_bindings.is_empty());
        assert_eq!(frame.scene.water_waves, scene.water_waves);
        assert_eq!(frame.scene.lighting, scene.lighting);
    }

    #[test]
    fn world_preparation_combines_static_and_culled_terrain_batches() {
        let mut scene = scene();
        scene.objects[0].transform.position = [0.; 3];
        scene.objects[1].transform.position = [1000., 0., 0.];
        let mesh = gana_core::Mesh::new(
            vec![[-0.5, -0.5, 0.], [0.5, -0.5, 0.], [0., 0.5, 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let id = scene
            .add_asset(MeshAsset::new("Static".into(), mesh).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 3,
            parent: None,
            mesh: Some(id),
            material: None,
            name: "Static".into(),
            transform: Transform::default(),
        });
        let matrix = [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ];
        let view = WorldTerrainView {
            camera: [0.; 3],
            view_projection: matrix,
            radius: 30.,
            lod: view(),
            max_new_chunks: 16,
            max_instances: 1,
        };
        let mut terrain = SceneTerrain::new(8).unwrap();
        let mut batcher = RenderBatcher::default();
        let frame = terrain.prepare_world(&mut batcher, &scene, view).unwrap();
        assert!(frame.batches.iter().any(|b| b.mesh == id));
        assert!(frame.visible_terrain_instances > 0);
        assert!(frame.batches.iter().all(|b| b.instances.len() <= 1));
        assert!(frame
            .batches
            .iter()
            .flat_map(|b| &b.instances)
            .all(|i| i.object != 2));
        assert_eq!(scene.assets.len(), 2);
        assert!(terrain
            .prepare_world(
                &mut batcher,
                &scene,
                WorldTerrainView {
                    max_instances: 0,
                    ..view
                }
            )
            .is_err());
    }

    #[test]
    fn shared_budget_prepares_transformed_and_mirrored_terrain() {
        let scene = scene();
        let mut terrain = SceneTerrain::new(8).unwrap();
        let first = terrain
            .prepare(&scene, [0., 10., 0.], 100., view(), 1)
            .unwrap();
        assert_eq!(first.loaded_chunks, 1);
        assert!(first.batches.iter().all(|b| !b.mirrored));
        let mut total = 1;
        for _ in 0..7 {
            let frame = terrain
                .prepare(&scene, [0., 10., 0.], 100., view(), 1)
                .unwrap();
            assert!(frame.loaded_chunks <= 1);
            total += frame.loaded_chunks;
        }
        assert_eq!(total, 8);
        let frame = terrain
            .prepare(&scene, [0., 10., 0.], 100., view(), 0)
            .unwrap();
        assert_eq!(frame.rebuilt_chunks, 0);
        assert!(frame
            .batches
            .iter()
            .any(|b| b.mirrored && b.instances[0].world.translation[0] == 40.));
        assert!(frame
            .batches
            .iter()
            .all(|b| frame.scene.asset(b.mesh).is_some()));
    }

    #[test]
    fn edits_and_removed_objects_release_cached_terrain() {
        let mut scene = scene();
        let mut terrain = SceneTerrain::new(8).unwrap();
        terrain.prepare(&scene, [0.; 3], 100., view(), 8).unwrap();
        scene.objects.pop();
        let mut heights = vec![0.; 17 * 17];
        heights[8 * 17 + 7] = 2.;
        scene.terrains[0].field = HeightField::new(17, 17, 1., heights).unwrap();
        let frame = terrain.prepare(&scene, [0.; 3], 100., view(), 4).unwrap();
        assert_eq!(frame.loaded_chunks, 0);
        assert_eq!(frame.rebuilt_chunks, 4);
        assert_eq!(frame.removed_chunks, 4);
        assert_eq!(terrain.instances.len(), 1);
        assert!(frame.batches.iter().all(|b| !b.mirrored));
        assert!(terrain
            .prepare(
                &scene,
                [0.; 3],
                100.,
                TerrainLodView {
                    max_pixels: f32::NAN,
                    ..view()
                },
                1
            )
            .is_err());
    }
}
