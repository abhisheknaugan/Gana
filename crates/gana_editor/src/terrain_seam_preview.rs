//! Shared border normals for aligned terrain instances in the editor.
use gana_core::{
    Scene, SceneObject, TerrainAsset, TerrainEdgeNormalSet, TerrainHeightSnapshot, TerrainSeamBake,
    TerrainSeamNormalSets, TerrainSeamPublisher, TerrainSeamSetup,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, PartialEq, Eq)]
struct Placement {
    position: [u32; 3],
    dimensions: [usize; 2],
    spacing: u32,
}

struct SeamBudget {
    capture: usize,
    alignment: usize,
    pairs: usize,
    finalize: usize,
    samples: usize,
    publish: usize,
}

impl Default for SeamBudget {
    fn default() -> Self {
        Self {
            capture: 16,
            alignment: 32,
            pairs: 128,
            finalize: 128,
            samples: 1024,
            publish: 16,
        }
    }
}

struct SeamJob {
    ids: Vec<u64>,
    captured: usize,
    setup: Option<TerrainSeamSetup>,
    bake: Option<TerrainSeamBake>,
    publisher: Option<TerrainSeamPublisher>,
}

impl SeamJob {
    fn new(ids: Vec<u64>) -> Result<Self, String> {
        let setup = TerrainSeamSetup::begin_capture(ids.len())?;
        Ok(Self {
            ids,
            captured: 0,
            setup: Some(setup),
            bake: None,
            publisher: None,
        })
    }

    fn advance(
        &mut self,
        tiles: &BTreeMap<u64, (&SceneObject, &TerrainAsset)>,
        budget: &mut SeamBudget,
    ) -> Result<Option<TerrainSeamNormalSets>, String> {
        if let Some(setup) = &mut self.setup {
            while self.captured < self.ids.len() && budget.capture > 0 {
                let &(object, asset) = tiles
                    .get(&self.ids[self.captured])
                    .ok_or("Terrain removed")?;
                setup.capture_tile(object, asset)?;
                self.captured += 1;
                budget.capture -= 1;
            }
            if self.captured < self.ids.len() {
                return Ok(None);
            }
            let before = setup.remaining_alignment_tiles();
            let done = setup.alignment_step(budget.alignment)?;
            budget.alignment -= before - setup.remaining_alignment_tiles();
            if !done {
                return Ok(None);
            }
            let before = setup.remaining_pairs();
            let done = setup.step(budget.pairs)?;
            budget.pairs -= before - setup.remaining_pairs();
            if !done {
                return Ok(None);
            }
            let before = setup.remaining_finalize_pairs();
            let done = setup.finalize_step(budget.finalize)?;
            budget.finalize -= before - setup.remaining_finalize_pairs();
            if !done {
                return Ok(None);
            }
            self.bake = Some(self.setup.take().unwrap().finish()?);
        }
        if let Some(bake) = &mut self.bake {
            let before = bake.remaining_samples();
            let done = bake.step(budget.samples)?;
            budget.samples -= before - bake.remaining_samples();
            if !done {
                return Ok(None);
            }
            self.publisher = Some(self.bake.take().unwrap().into_shared_publisher()?);
        }
        if let Some(publisher) = &mut self.publisher {
            let before = publisher.remaining_tiles();
            let done = publisher.step(budget.publish);
            budget.publish -= before - publisher.remaining_tiles();
            if !done {
                return Ok(None);
            }
            return self.publisher.take().unwrap().finish().map(Some);
        }
        Ok(None)
    }
}

#[derive(Default)]
pub struct TerrainSeamPreview {
    placements: BTreeMap<u64, Placement>,
    heights: BTreeMap<u64, TerrainHeightSnapshot>,
    neighbors: BTreeMap<u64, Vec<u64>>,
    normals: BTreeMap<u64, TerrainEdgeNormalSet>,
    pending: BTreeSet<u64>,
    jobs: BTreeMap<u64, SeamJob>,
}

impl TerrainSeamPreview {
    pub fn normals(&self, id: u64) -> Option<&TerrainEdgeNormalSet> {
        self.normals.get(&id)
    }

    pub fn update(&mut self, scene: &Scene, visible: &BTreeSet<u64>) {
        self.update_with_budget(scene, visible, &mut SeamBudget::default());
    }

    fn update_with_budget(
        &mut self,
        scene: &Scene,
        visible: &BTreeSet<u64>,
        budget: &mut SeamBudget,
    ) {
        let fields: HashMap<_, _> = scene.terrains.iter().map(|t| (t.mesh, t)).collect();
        let mut tiles = BTreeMap::new();
        let mut placements = BTreeMap::new();
        for object in &scene.objects {
            let t = &object.transform;
            if object.parent.is_some()
                || t.rotation != [0.; 3]
                || t.scale != [1.; 3]
                || t.position[1] != 0.
                || !t.position.iter().all(|v| v.is_finite())
            {
                continue;
            }
            let Some(field) = object.mesh.and_then(|m| fields.get(&m)).copied() else {
                continue;
            };
            let (w, d, spacing) = field.field.dimensions();
            placements.insert(
                object.id,
                Placement {
                    position: t.position.map(f32::to_bits),
                    dimensions: [w, d],
                    spacing: spacing.to_bits(),
                },
            );
            tiles.insert(object.id, (object, field));
        }
        if placements != self.placements {
            self.neighbors.clear();
            self.normals.clear();
            self.pending.clear();
            self.jobs.clear();
            self.heights.clear();
            let mut bounds: Vec<_> = placements
                .iter()
                .map(|(&id, p)| {
                    let s = f64::from(f32::from_bits(p.spacing));
                    let x = f64::from(f32::from_bits(p.position[0]))
                        - (p.dimensions[0] - 1) as f64 * s * 0.5;
                    let z = f64::from(f32::from_bits(p.position[2]))
                        - (p.dimensions[1] - 1) as f64 * s * 0.5;
                    (
                        id,
                        x,
                        z,
                        x + (p.dimensions[0] - 1) as f64 * s,
                        z + (p.dimensions[1] - 1) as f64 * s,
                        s,
                    )
                })
                .collect();
            bounds.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
            for (i, &(id, x, z, right, bottom, s)) in bounds.iter().enumerate() {
                for &(other, ox, oz, oright, obottom, os) in &bounds[i + 1..] {
                    let epsilon = s * 0.001;
                    if ox > right + epsilon {
                        break;
                    }
                    if s != os || oz > bottom + epsilon || obottom < z - epsilon {
                        continue;
                    }
                    let aligned =
                        |a: f64, b: f64| (((a - b) / s).round() - (a - b) / s).abs() <= 0.001;
                    if !aligned(x, ox) || !aligned(z, oz) {
                        continue;
                    }
                    let overlap_x = right.min(oright) - x.max(ox);
                    let overlap_z = bottom.min(obottom) - z.max(oz);
                    if overlap_x < -epsilon
                        || overlap_z < -epsilon
                        || (overlap_x > epsilon && overlap_z > epsilon)
                    {
                        continue;
                    }
                    self.neighbors.entry(id).or_default().push(other);
                    self.neighbors.entry(other).or_default().push(id);
                }
            }
            self.pending.extend(self.neighbors.keys().copied());
            self.placements = placements;
        }
        let changed: Vec<_> = tiles
            .iter()
            .filter_map(|(&id, (_, t))| {
                (!self
                    .heights
                    .get(&id)
                    .is_some_and(|h| h.matches_field(&t.field)))
                .then_some(id)
            })
            .collect();
        for id in changed {
            self.heights
                .insert(id, tiles[&id].1.field.height_snapshot());
            for affected in
                std::iter::once(id).chain(self.neighbors.get(&id).into_iter().flatten().copied())
            {
                // Keep the last published border while a new height snapshot is baked.
                // Placement changes clear all published sets above.
                self.jobs.remove(&affected);
                if self.neighbors.contains_key(&affected) {
                    self.pending.insert(affected);
                }
            }
        }
        let mut work: Vec<_> = self
            .pending
            .iter()
            .filter(|id| visible.contains(id))
            .copied()
            .take(8)
            .collect();
        if work.len() < 8 {
            work.extend(
                self.pending
                    .iter()
                    .filter(|id| !visible.contains(id))
                    .copied()
                    .take(8 - work.len()),
            );
        }
        for id in work {
            if !self.jobs.contains_key(&id) {
                let mut ids = self.neighbors[&id].clone();
                ids.push(id);
                match SeamJob::new(ids) {
                    Ok(job) => {
                        self.jobs.insert(id, job);
                    }
                    Err(_) => {
                        self.normals.remove(&id);
                        self.pending.remove(&id);
                        continue;
                    }
                }
            }
            match self.jobs.get_mut(&id).unwrap().advance(&tiles, budget) {
                Ok(Some(sets)) => {
                    if let Some(set) = sets.get(&id) {
                        self.normals.insert(id, set.clone());
                    } else {
                        self.normals.remove(&id);
                    }
                    self.jobs.remove(&id);
                    self.pending.remove(&id);
                }
                Ok(None) => {}
                Err(_) => {
                    self.normals.remove(&id);
                    self.jobs.remove(&id);
                    self.pending.remove(&id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "manual terrain seam preview timing"]
    fn benchmark_seam_preview_frame_budget() {
        use std::time::{Duration, Instant};
        let mut bytes = b"P5\n257 257\n255\n".to_vec();
        bytes.extend((0..257 * 257).map(|i| ((i / 257 + i % 257) % 256) as u8));
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 129).unwrap();
        let visible = ids.into_iter().collect();
        for bounded in [false, true] {
            let mut preview = TerrainSeamPreview::default();
            let start = Instant::now();
            let mut longest = Duration::ZERO;
            let mut frames = 0;
            loop {
                let mut budget = if bounded {
                    SeamBudget::default()
                } else {
                    SeamBudget {
                        capture: usize::MAX,
                        alignment: usize::MAX,
                        pairs: usize::MAX,
                        finalize: usize::MAX,
                        samples: usize::MAX,
                        publish: usize::MAX,
                    }
                };
                let frame = Instant::now();
                preview.update_with_budget(&scene, &visible, &mut budget);
                longest = longest.max(frame.elapsed());
                frames += 1;
                if preview.pending.is_empty() {
                    break;
                }
                assert!(frames < 1000);
            }
            eprintln!(
                "bounded={bounded} frames={frames} longest={longest:?} total={:?}",
                start.elapsed()
            );
            assert_eq!(preview.normals.len(), visible.len());
        }
    }

    #[test]
    fn seam_work_is_budgeted_and_restarts_after_height_edits() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        bytes.extend((0..15).map(|v| v * 3));
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let visible = ids.iter().copied().collect();
        let mut preview = TerrainSeamPreview::default();
        let tiny = || SeamBudget {
            capture: 1,
            alignment: 1,
            pairs: 1,
            finalize: 1,
            samples: 1,
            publish: 1,
        };
        preview.update_with_budget(&scene, &visible, &mut tiny());
        assert!(!preview.jobs.is_empty());
        assert!(preview.normals(ids[0]).is_none());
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
        for _ in 0..100 {
            let mut budget = tiny();
            preview.update_with_budget(&scene, &visible, &mut budget);
            assert!(budget.capture <= 1 && budget.samples <= 1);
            if preview.pending.is_empty() {
                break;
            }
        }
        assert!(preview.pending.is_empty());
        let mut baseline = TerrainSeamPreview::default();
        baseline.update(&scene, &visible);
        let published = preview.normals(ids[0]).unwrap().clone();
        scene
            .sculpt_terrain_tiles(
                &ids,
                [0.5, 0.5],
                gana_core::Brush {
                    mode: gana_core::BrushMode::Raise,
                    radius: 2.,
                    strength: 1.,
                },
            )
            .unwrap();
        preview.update_with_budget(&scene, &visible, &mut tiny());
        assert!(published.shares_storage(preview.normals(ids[0]).unwrap()));
        for id in ids {
            assert_eq!(baseline.normals(id), preview.normals(id));
        }
    }

    #[test]
    fn shared_normals_follow_edits_and_placement() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        for z in 0..3 {
            for x in 0..5 {
                bytes.push((x * x * 5 + z * 3) as u8);
            }
        }
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let visible = ids.iter().copied().collect();
        let mut preview = TerrainSeamPreview::default();
        preview.update(&scene, &visible);
        let a = preview.normals(ids[0]).unwrap().clone();
        let b = preview.normals(ids[1]).unwrap().clone();
        assert_eq!(a[&[2, 1]], b[&[0, 1]]);
        preview.update(&scene, &visible);
        assert!(a.shares_storage(preview.normals(ids[0]).unwrap()));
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
        preview.update(&scene, &visible);
        assert!(!a.shares_storage(preview.normals(ids[0]).unwrap()));
        assert_eq!(
            preview.normals(ids[0]).unwrap()[&[2, 1]],
            preview.normals(ids[1]).unwrap()[&[0, 1]]
        );
        scene.objects[1].transform.position[0] += 0.25;
        preview.update(&scene, &visible);
        assert!(preview.normals(ids[0]).is_none());
        assert!(preview.normals(ids[1]).is_none());
    }
}
