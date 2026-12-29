//! Shared border normals for aligned terrain instances in the editor.
use gana_core::{Scene, TerrainEdgeNormalSet, TerrainHeightSnapshot, TerrainSeamSetup};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, PartialEq, Eq)]
struct Placement {
    position: [u32; 3],
    dimensions: [usize; 2],
    spacing: u32,
}

#[derive(Default)]
pub struct TerrainSeamPreview {
    placements: BTreeMap<u64, Placement>,
    heights: BTreeMap<u64, TerrainHeightSnapshot>,
    neighbors: BTreeMap<u64, Vec<u64>>,
    normals: BTreeMap<u64, TerrainEdgeNormalSet>,
    pending: BTreeSet<u64>,
}

impl TerrainSeamPreview {
    pub fn normals(&self, id: u64) -> Option<&TerrainEdgeNormalSet> {
        self.normals.get(&id)
    }

    pub fn update(&mut self, scene: &Scene, visible: &BTreeSet<u64>) {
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
                self.normals.remove(&affected);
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
            self.pending.remove(&id);
            let mut ids = self.neighbors[&id].clone();
            ids.push(id);
            let selected: Vec<_> = ids.iter().filter_map(|id| tiles.get(id).copied()).collect();
            let result = (|| {
                let mut setup = TerrainSeamSetup::from_assets(&selected)?;
                setup.step(usize::MAX)?;
                let mut bake = setup.finish()?;
                bake.step(usize::MAX)?;
                bake.finish_shared()
            })();
            if let Ok(sets) = result {
                if let Some(set) = sets.get(&id) {
                    self.normals.insert(id, set.clone());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
