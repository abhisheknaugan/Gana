//! Inspect, repair and paint shared weights on aligned terrain tiles.
use super::{boundaries, install_fields, layout, TerrainSeamPolicy, Tile};
use crate::terrain::{blend_paint_weights, HeightField};
use std::{collections::BTreeSet, sync::Arc};

const BASE: [u8; 4] = [255, 0, 0, 0];

fn paint_layout<'a>(scene: &'a crate::Scene, objects: &[u64]) -> Result<Vec<Tile<'a>>, String> {
    let tiles = layout(scene, objects)?;
    let first = tiles[0].field;
    for tile in &tiles[1..] {
        let field = tile.field;
        if field.layers != first.layers
            || field.normal_layers != first.normal_layers
            || field.roughness_layers != first.roughness_layers
            || (field.has_layer_maps() && field.layer_tiles != first.layer_tiles)
        {
            return Err(format!(
                "Terrain object {} has different layer maps or tiling",
                tile.id
            ));
        }
    }
    Ok(tiles)
}

#[derive(Debug, Default, PartialEq)]
pub struct TerrainPaintSeamReport {
    pub shared_samples: usize,
    pub mismatched_samples: usize,
    pub affected_objects: Vec<u64>,
}

#[derive(Debug, Default, PartialEq)]
pub struct TerrainPaintResult {
    pub before: TerrainPaintSeamReport,
    pub changed_objects: Vec<u64>,
    /// Includes duplicated samples on shared borders.
    pub changed_tile_samples: usize,
    pub previous_meshes: Vec<u64>,
    pub removed_meshes: Vec<u64>,
}

fn weight(field: &HeightField, index: usize) -> [u8; 4] {
    field.paint_weights().map_or(BASE, |weights| weights[index])
}

fn set_weight(field: &mut HeightField, index: usize, value: [u8; 4]) {
    let count = field.width * field.depth;
    let weights = field.paint.get_or_insert_with(|| vec![BASE; count].into());
    Arc::make_mut(weights)[index] = value;
}

fn report(tiles: &[Tile<'_>], points: &super::Boundary) -> TerrainPaintSeamReport {
    let mut result = TerrainPaintSeamReport {
        shared_samples: points.len(),
        ..Default::default()
    };
    let mut affected = BTreeSet::new();
    for members in points.values() {
        let first = weight(tiles[members[0].0].field, members[0].1);
        if members
            .iter()
            .any(|&(i, s)| weight(tiles[i].field, s) != first)
        {
            result.mismatched_samples += 1;
            affected.extend(members.iter().map(|&(i, _)| tiles[i].id));
        }
    }
    result.affected_objects = affected.into_iter().collect();
    result
}

// Average integer weights and assign rounding remainders deterministically.
fn average(tiles: &[Tile<'_>], members: &[(usize, usize)]) -> [u8; 4] {
    let mut sums = [0u32; 4];
    for &(i, s) in members {
        let value = weight(tiles[i].field, s);
        for channel in 0..4 {
            sums[channel] += u32::from(value[channel]);
        }
    }
    let count = members.len() as u32;
    let mut result = sums.map(|v| (v / count) as u8);
    let remaining = 255 - result.iter().map(|&v| u16::from(v)).sum::<u16>();
    let mut order = [0, 1, 2, 3];
    order.sort_by_key(|&i| (std::cmp::Reverse(sums[i] % count), i));
    for &i in order.iter().take(usize::from(remaining)) {
        result[i] += 1;
    }
    result
}

impl crate::Scene {
    /// Compare effective layer weights at shared border samples.
    pub fn inspect_terrain_paint_seams(
        &self,
        objects: &[u64],
    ) -> Result<TerrainPaintSeamReport, String> {
        let tiles = paint_layout(self, objects)?;
        Ok(report(&tiles, &boundaries(&tiles)))
    }

    /// Repair shared layer weights. Layer slot meanings must agree across tiles.
    pub fn stitch_terrain_paint_seams(
        &mut self,
        objects: &[u64],
        policy: TerrainSeamPolicy,
    ) -> Result<TerrainPaintResult, String> {
        self.stitch_terrain_paint_inner(objects, policy, None)
    }

    /// Repair paint seams and prune replaced assets without scene references.
    pub fn stitch_terrain_paint_seams_with_cleanup(
        &mut self,
        objects: &[u64],
        policy: TerrainSeamPolicy,
        protected_meshes: &[u64],
    ) -> Result<TerrainPaintResult, String> {
        self.stitch_terrain_paint_inner(objects, policy, Some(protected_meshes))
    }

    fn stitch_terrain_paint_inner(
        &mut self,
        objects: &[u64],
        policy: TerrainSeamPolicy,
        cleanup: Option<&[u64]>,
    ) -> Result<TerrainPaintResult, String> {
        let tiles = paint_layout(self, objects)?;
        let points = boundaries(&tiles);
        let before = report(&tiles, &points);
        if before.mismatched_samples == 0 {
            return Ok(TerrainPaintResult {
                before,
                ..Default::default()
            });
        }
        let mut fields: Vec<_> = tiles.iter().map(|t| t.field.clone()).collect();
        let mut changed = BTreeSet::new();
        let mut count = 0;
        for members in points.values() {
            let value = match policy {
                TerrainSeamPolicy::Average => average(&tiles, members),
                TerrainSeamPolicy::LowestObjectId => {
                    weight(tiles[members[0].0].field, members[0].1)
                }
            };
            for &(i, s) in members {
                if weight(tiles[i].field, s) != value {
                    set_weight(&mut fields[i], s, value);
                    changed.insert(i);
                    count += 1;
                }
            }
        }
        let (next, update) = install_fields(self, &tiles, &fields, changed, cleanup)?;
        *self = next;
        Ok(TerrainPaintResult {
            before,
            changed_objects: update.changed_objects,
            changed_tile_samples: count,
            previous_meshes: update.previous_meshes,
            removed_meshes: update.removed_meshes,
        })
    }

    /// Paint aligned tiles with a world-space brush, preserving shared weights.
    /// Repair mismatched paint first. Replaced assets remain available by default.
    pub fn paint_terrain_tiles(
        &mut self,
        objects: &[u64],
        center: [f32; 2],
        radius: f32,
        strength: f32,
        layer: usize,
    ) -> Result<TerrainPaintResult, String> {
        self.paint_terrain_tiles_inner(objects, center, radius, strength, layer, None)
    }

    /// Paint tiles and remove unreferenced replaced assets, preserving external IDs.
    pub fn paint_terrain_tiles_with_cleanup(
        &mut self,
        objects: &[u64],
        center: [f32; 2],
        radius: f32,
        strength: f32,
        layer: usize,
        protected_meshes: &[u64],
    ) -> Result<TerrainPaintResult, String> {
        self.paint_terrain_tiles_inner(
            objects,
            center,
            radius,
            strength,
            layer,
            Some(protected_meshes),
        )
    }

    fn paint_terrain_tiles_inner(
        &mut self,
        objects: &[u64],
        center: [f32; 2],
        radius: f32,
        strength: f32,
        layer: usize,
        cleanup: Option<&[u64]>,
    ) -> Result<TerrainPaintResult, String> {
        if layer >= 4
            || !center.iter().all(|v| v.is_finite())
            || !(0.01..=10000.).contains(&radius)
            || !(0.0..=1.).contains(&strength)
        {
            return Err("Invalid terrain paint brush".into());
        }
        let tiles = paint_layout(self, objects)?;
        let before = report(&tiles, &boundaries(&tiles));
        if before.mismatched_samples != 0 {
            return Err("Repair terrain paint seams before painting".into());
        }
        let step = f64::from(tiles[0].field.dimensions().2);
        let base = [
            tiles[0].origin[0] - tiles[0].grid[0] as f64 * step,
            tiles[0].origin[1] - tiles[0].grid[1] as f64 * step,
        ];
        let mut fields: Vec<_> = tiles.iter().map(|t| t.field.clone()).collect();
        let mut changed = BTreeSet::new();
        let mut count = 0;
        for (i, tile) in tiles.iter().enumerate() {
            let (width, depth, _) = tile.field.dimensions();
            let axis = |a: usize, count| {
                super::super::brush_axis_range(
                    count,
                    |n| base[a] + (tile.grid[a] + n as i64) as f64 * step - f64::from(center[a]),
                    f64::from(radius),
                )
            };
            let xs = axis(0, width);
            let zs = axis(1, depth);
            for z in zs {
                for x in xs.clone() {
                    let gx = tile.grid[0] + x as i64;
                    let gz = tile.grid[1] + z as i64;
                    let dx = base[0] + gx as f64 * step - f64::from(center[0]);
                    let dz = base[1] + gz as f64 * step - f64::from(center[1]);
                    let distance = dx.hypot(dz);
                    if distance >= f64::from(radius) {
                        continue;
                    }
                    let t = 1. - (distance / f64::from(radius)) as f32;
                    let alpha = t * t * (3. - 2. * t) * strength;
                    let index = z * width + x;
                    let old = weight(tile.field, index);
                    let value = blend_paint_weights(old, layer, alpha);
                    if value != old {
                        set_weight(&mut fields[i], index, value);
                        changed.insert(i);
                        count += 1;
                    }
                }
            }
        }
        let (next, update) = install_fields(self, &tiles, &fields, changed, cleanup)?;
        *self = next;
        Ok(TerrainPaintResult {
            before,
            changed_objects: update.changed_objects,
            changed_tile_samples: count,
            previous_meshes: update.previous_meshes,
            removed_meshes: update.removed_meshes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "manual complete terrain paint stroke timing"]
    fn benchmark_complete_paint_stroke() {
        use std::time::Instant;
        let mut field = HeightField::flat(257, 257, 1., 0.).unwrap();
        field
            .set_layer_texture(0, Some(crate::Texture::new(2, 2, vec![128; 16]).unwrap()))
            .unwrap();
        let mesh = crate::MeshAsset::new("Ground".into(), field.to_mesh().unwrap()).unwrap();
        let id = mesh.id;
        let mut scene = crate::Scene::default();
        scene.add_asset(mesh).unwrap();
        scene.terrains.push(crate::TerrainAsset { mesh: id, field });
        scene.objects.push(crate::SceneObject {
            id: 1,
            parent: None,
            mesh: Some(id),
            material: None,
            name: "Ground".into(),
            transform: Default::default(),
        });
        for _ in 0..3 {
            let mut edited = scene.clone();
            let start = Instant::now();
            let result = edited
                .paint_terrain_tiles(&[1], [0., 0.], 4., 1., 1)
                .unwrap();
            let elapsed = start.elapsed();
            assert_eq!(result.changed_objects, vec![1]);
            eprintln!("257 by 257 textured tile, complete paint stroke {elapsed:?}");
        }
    }

    #[test]
    fn paint_shares_geometry_with_previous_mesh() {
        let (mut scene, ids, _) = fixture();
        let old = scene
            .asset(scene.objects[0].mesh.unwrap())
            .unwrap()
            .mesh
            .clone();
        scene
            .paint_terrain_tiles(&ids, [0., 0.], 2., 1., 2)
            .unwrap();
        let new = &scene.asset(scene.objects[0].mesh.unwrap()).unwrap().mesh;
        assert_eq!(old.vertices().as_ptr(), new.vertices().as_ptr());
        assert_eq!(old.triangles().as_ptr(), new.triangles().as_ptr());
        assert_eq!(old.vertex_normals().as_ptr(), new.vertex_normals().as_ptr());
    }

    fn fixture() -> (crate::Scene, Vec<u64>, HeightField) {
        let mut bytes = b"P5\n5 5\n255\n".to_vec();
        bytes.extend([0; 25]);
        let reference = HeightField::decode_pgm(&bytes).unwrap();
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        (scene, ids, reference)
    }

    #[test]
    fn paint_matches_single_field_at_shared_edges_and_corners() {
        let (mut scene, ids, mut reference) = fixture();
        reference.paint([0., 0.], 2., 1., 2).unwrap();
        let result = scene
            .paint_terrain_tiles(&ids, [0., 0.], 2., 1., 2)
            .unwrap();
        assert_eq!(result.changed_objects.len(), 4);
        assert_eq!(
            scene
                .inspect_terrain_paint_seams(&ids)
                .unwrap()
                .mismatched_samples,
            0
        );
        for object in &scene.objects {
            let field = scene.terrain(object.mesh.unwrap()).unwrap();
            let (width, depth, step) = field.dimensions();
            for z in 0..depth {
                for x in 0..width {
                    let wx =
                        object.transform.position[0] + (x as f32 - (width - 1) as f32 * 0.5) * step;
                    let wz =
                        object.transform.position[2] + (z as f32 - (depth - 1) as f32 * 0.5) * step;
                    let rx = (wx + 2.) as usize;
                    let rz = (wz + 2.) as usize;
                    let expected = reference.paint_weights().unwrap()[rz * 5 + rx];
                    assert_eq!(weight(field, z * width + x), expected);
                }
            }
        }
        let restored = crate::scene_io::decode(&crate::scene_io::encode(&scene).unwrap()).unwrap();
        assert_eq!(
            restored
                .inspect_terrain_paint_seams(&ids)
                .unwrap()
                .mismatched_samples,
            0
        );
    }

    #[test]
    fn repair_normalizes_weights_and_rejects_invalid_strokes_atomically() {
        let (mut scene, ids, _) = fixture();
        let original_mesh = scene.objects[1].mesh.unwrap();
        let mut field = scene.terrain(original_mesh).unwrap().clone();
        field.paint([1., 1.], 1., 1., 3).unwrap();
        let mesh = scene
            .add_asset(crate::MeshAsset::new("Painted".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(crate::TerrainAsset { mesh, field });
        scene.objects[0].mesh = Some(mesh);
        assert!(
            scene
                .inspect_terrain_paint_seams(&ids)
                .unwrap()
                .mismatched_samples
                > 0
        );
        let before = scene.clone();
        assert!(scene
            .paint_terrain_tiles(&ids, [0., 0.], 1., 1., 1)
            .is_err());
        assert!(scene
            .paint_terrain_tiles(&ids, [0., 0.], 1., f32::NAN, 1)
            .is_err());
        assert_eq!(scene, before);
        let result = scene
            .stitch_terrain_paint_seams(&ids, TerrainSeamPolicy::Average)
            .unwrap();
        assert!(!result.changed_objects.is_empty());
        assert_eq!(
            scene
                .inspect_terrain_paint_seams(&ids)
                .unwrap()
                .mismatched_samples,
            0
        );
        for terrain in &scene.terrains {
            if let Some(weights) = terrain.field.paint_weights() {
                assert!(weights
                    .iter()
                    .all(|w| w.iter().map(|&v| u16::from(v)).sum::<u16>() == 255));
            }
        }
        assert!(scene.terrain(original_mesh).is_some());
    }

    #[test]
    fn rejects_different_layer_definitions_before_editing() {
        let (mut scene, ids, _) = fixture();
        let old = scene.objects[0].mesh.unwrap();
        let mut field = scene.terrain(old).unwrap().clone();
        let texture = crate::Texture::new(1, 1, vec![12, 34, 56, 255]).unwrap();
        field.set_layer_texture(1, Some(texture)).unwrap();
        let mesh = scene
            .add_asset(crate::MeshAsset::new("Layered".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(crate::TerrainAsset { mesh, field });
        scene.objects[0].mesh = Some(mesh);
        let before = scene.clone();
        assert!(scene.inspect_terrain_paint_seams(&ids).is_err());
        assert!(scene
            .paint_terrain_tiles(&ids, [0., 0.], 2., 1., 1)
            .is_err());
        assert!(scene
            .stitch_terrain_paint_seams(&ids, TerrainSeamPolicy::Average)
            .is_err());
        assert_eq!(scene, before);
    }
}
