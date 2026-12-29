//! World-space brushes over a selected, seam-consistent terrain grid.
use super::{boundaries, install_fields, layout, report, Tile};
use crate::{Brush, BrushMode};
use std::{collections::BTreeSet, sync::Arc};

#[derive(Debug, Default, PartialEq)]
pub struct TerrainSculptResult {
    pub changed_objects: Vec<u64>,
    /// Counts samples in each changed tile, including duplicated border samples.
    pub changed_tile_samples: usize,
    pub previous_meshes: Vec<u64>,
    pub removed_meshes: Vec<u64>,
}

fn height_at(tiles: &[Tile<'_>], preferred: usize, x: i64, z: i64) -> Option<f32> {
    let sample = |tile: &Tile<'_>| {
        let (width, depth, _) = tile.field.dimensions();
        let lx = x - tile.grid[0];
        let lz = z - tile.grid[1];
        if lx >= 0 && lz >= 0 && lx < width as i64 && lz < depth as i64 {
            Some(tile.field.heights()[lz as usize * width + lx as usize])
        } else {
            None
        }
    };
    sample(&tiles[preferred]).or_else(|| tiles.iter().find_map(sample))
}

impl crate::Scene {
    /// Apply one world-space brush stroke to aligned tiles as a single transaction.
    /// Shared samples stay identical. Existing seams must be repaired first.
    pub fn sculpt_terrain_tiles(
        &mut self,
        objects: &[u64],
        center: [f32; 2],
        brush: Brush,
    ) -> Result<TerrainSculptResult, String> {
        self.sculpt_terrain_tiles_inner(objects, center, brush, None)
    }

    /// Apply a stroke and remove replaced assets with no remaining references.
    /// Supply IDs used by external documents in `protected_meshes`.
    pub fn sculpt_terrain_tiles_with_cleanup(
        &mut self,
        objects: &[u64],
        center: [f32; 2],
        brush: Brush,
        protected_meshes: &[u64],
    ) -> Result<TerrainSculptResult, String> {
        self.sculpt_terrain_tiles_inner(objects, center, brush, Some(protected_meshes))
    }

    fn sculpt_terrain_tiles_inner(
        &mut self,
        objects: &[u64],
        center: [f32; 2],
        brush: Brush,
        cleanup: Option<&[u64]>,
    ) -> Result<TerrainSculptResult, String> {
        if !center.iter().all(|v| v.is_finite())
            || !(0.01..=10000.).contains(&brush.radius)
            || !(0.0..=1000.).contains(&brush.strength)
            || (matches!(brush.mode, BrushMode::Smooth | BrushMode::Flatten) && brush.strength > 1.)
        {
            return Err("Invalid terrain brush".into());
        }
        let tiles = layout(self, objects)?;
        if report(&tiles, &boundaries(&tiles)).mismatched_samples != 0 {
            return Err("Repair terrain seams before sculpting".into());
        }
        let target = if brush.mode == BrushMode::Flatten {
            tiles
                .iter()
                .find_map(|tile| {
                    let (width, depth, step) = tile.field.dimensions();
                    let x = f64::from(center[0]) - tile.origin[0];
                    let z = f64::from(center[1]) - tile.origin[1];
                    tile.field.sample(
                        (x - (width - 1) as f64 * f64::from(step) * 0.5) as f32,
                        (z - (depth - 1) as f64 * f64::from(step) * 0.5) as f32,
                    )
                })
                .ok_or("Flatten center is outside selected terrain")?
        } else {
            0.
        };
        let step = f64::from(tiles[0].field.dimensions().2);
        let base = [
            tiles[0].origin[0] - tiles[0].grid[0] as f64 * step,
            tiles[0].origin[1] - tiles[0].grid[1] as f64 * step,
        ];
        let mut fields: Vec<_> = tiles.iter().map(|tile| tile.field.clone()).collect();
        let mut changed = BTreeSet::new();
        let mut changed_tile_samples = 0;
        for (i, tile) in tiles.iter().enumerate() {
            let (width, depth, _) = tile.field.dimensions();
            let axis = |a: usize, count| {
                super::super::brush_axis_range(
                    count,
                    |n| base[a] + (tile.grid[a] + n as i64) as f64 * step - f64::from(center[a]),
                    f64::from(brush.radius),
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
                    if distance >= f64::from(brush.radius) {
                        continue;
                    }
                    let t = 1. - (distance / f64::from(brush.radius)) as f32;
                    let weight = t * t * (3. - 2. * t) * brush.strength;
                    let index = z * width + x;
                    let old = tile.field.heights()[index];
                    let value = match brush.mode {
                        BrushMode::Raise => old + weight,
                        BrushMode::Lower => old - weight,
                        BrushMode::Flatten => old + (target - old) * weight,
                        BrushMode::Smooth => {
                            let mut sum = 0.;
                            let mut count = 0.;
                            for nz in gz - 1..=gz + 1 {
                                for nx in gx - 1..=gx + 1 {
                                    if let Some(h) = height_at(&tiles, i, nx, nz) {
                                        sum += h;
                                        count += 1.;
                                    }
                                }
                            }
                            old + (sum / count - old) * weight
                        }
                    }
                    .clamp(-10000., 10000.);
                    if value != old {
                        Arc::make_mut(&mut fields[i].heights)[index] = value;
                        changed.insert(i);
                        changed_tile_samples += 1;
                    }
                }
            }
        }
        let (next, update) = install_fields(self, &tiles, &fields, changed, cleanup)?;
        *self = next;
        Ok(TerrainSculptResult {
            changed_objects: update.changed_objects,
            changed_tile_samples,
            previous_meshes: update.previous_meshes,
            removed_meshes: update.removed_meshes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (crate::Scene, Vec<u64>, crate::HeightField) {
        let mut bytes = b"P5\n#gana-height-range 0 25\n5 5\n25\n".to_vec();
        bytes.extend(0..25);
        let reference = crate::HeightField::decode_pgm(&bytes).unwrap();
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        (scene, ids, reference)
    }

    #[test]
    fn strokes_match_a_single_field_across_edges_and_corners() {
        for mode in [
            BrushMode::Raise,
            BrushMode::Lower,
            BrushMode::Smooth,
            BrushMode::Flatten,
        ] {
            let (mut scene, ids, mut reference) = fixture();
            let brush = Brush {
                mode,
                radius: 2.4,
                strength: 0.7,
            };
            reference.sculpt([0., 0.], brush).unwrap();
            let mut reversed = ids.clone();
            reversed.reverse();
            let result = scene
                .sculpt_terrain_tiles(&reversed, [0., 0.], brush)
                .unwrap();
            assert_eq!(result.changed_objects.len(), 4);
            assert!(result.changed_tile_samples > 0);
            assert_eq!(
                scene
                    .inspect_terrain_seams(&ids)
                    .unwrap()
                    .mismatched_samples,
                0
            );
            for object in &scene.objects {
                let field = scene.terrain(object.mesh.unwrap()).unwrap();
                let (width, depth, step) = field.dimensions();
                for z in 0..depth {
                    for x in 0..width {
                        let wx = object.transform.position[0]
                            + (x as f32 - (width - 1) as f32 * 0.5) * step;
                        let wz = object.transform.position[2]
                            + (z as f32 - (depth - 1) as f32 * 0.5) * step;
                        let expected = reference.sample(wx, wz).unwrap();
                        assert!((field.heights()[z * width + x] - expected).abs() < 0.0001);
                    }
                }
            }
        }
    }

    #[test]
    fn invalid_strokes_and_unrepaired_seams_leave_scene_unchanged() {
        let (mut scene, ids, _) = fixture();
        let before = crate::scene_io::encode(&scene).unwrap();
        let brush = Brush {
            mode: BrushMode::Flatten,
            radius: 1.,
            strength: 1.,
        };
        assert!(scene.sculpt_terrain_tiles(&ids, [99., 0.], brush).is_err());
        assert!(scene
            .sculpt_terrain_tiles(&ids, [f32::NAN, 0.], brush)
            .is_err());
        assert_eq!(crate::scene_io::encode(&scene).unwrap(), before);
        scene
            .sculpt_terrain_tiles(
                &ids[..1],
                [0., 0.],
                Brush {
                    mode: BrushMode::Raise,
                    radius: 1.,
                    strength: 1.,
                },
            )
            .unwrap();
        let before = crate::scene_io::encode(&scene).unwrap();
        assert!(scene.sculpt_terrain_tiles(&ids, [0., 0.], brush).is_err());
        assert_eq!(crate::scene_io::encode(&scene).unwrap(), before);
    }
}
