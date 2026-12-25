//! Shared height-gradient normals for aligned terrain tiles.
use super::{boundaries, layout, report, Tile};
use std::collections::BTreeMap;

/// Local sample coordinates and normals for one terrain object.
pub type TerrainEdgeNormals = BTreeMap<[usize; 2], [f32; 3]>;
/// Object IDs mapped to their shared-border normal overrides.
pub type TerrainSeamNormals = BTreeMap<u64, TerrainEdgeNormals>;

impl crate::Scene {
    /// Compute matching normals on shared borders without changing scene assets.
    /// Height seams must already be repaired. Unshared outer edges use one-sided
    /// differences, while shared edges sample both sides of the border.
    pub fn terrain_seam_normals(&self, objects: &[u64]) -> Result<TerrainSeamNormals, String> {
        let tiles = layout(self, objects)?;
        let points = boundaries(&tiles);
        if report(&tiles, &points).mismatched_samples != 0 {
            return Err("Repair terrain height seams before calculating normals".into());
        }
        let spacing = f64::from(tiles[0].field.dimensions().2);
        let mut result = TerrainSeamNormals::new();
        for (&(gx, gz), members) in &points {
            // Each neighbor lies in at least one tile containing the shared sample.
            let height = |x: i64, z: i64| -> Option<f64> {
                members.iter().find_map(|&(index, _)| {
                    let tile: &Tile<'_> = &tiles[index];
                    let (width, depth, _) = tile.field.dimensions();
                    let (lx, lz) = (x - tile.grid[0], z - tile.grid[1]);
                    if lx < 0 || lz < 0 || lx >= width as i64 || lz >= depth as i64 {
                        None
                    } else {
                        Some(f64::from(
                            tile.field.heights()[lz as usize * width + lx as usize],
                        ))
                    }
                })
            };
            let center = height(gx, gz).ok_or("Missing shared terrain sample")?;
            let derivative = |minus: Option<f64>, plus: Option<f64>| match (minus, plus) {
                (Some(a), Some(b)) => (b - a) / (2. * spacing),
                (Some(a), None) => (center - a) / spacing,
                (None, Some(b)) => (b - center) / spacing,
                (None, None) => 0.,
            };
            let dx = derivative(height(gx - 1, gz), height(gx + 1, gz));
            let dz = derivative(height(gx, gz - 1), height(gx, gz + 1));
            let length = (dx * dx + 1. + dz * dz).sqrt();
            let normal = [
                (-dx / length) as f32,
                (1. / length) as f32,
                (-dz / length) as f32,
            ];
            for &(index, sample) in members {
                let tile = &tiles[index];
                let width = tile.field.dimensions().0;
                result
                    .entry(tile.id)
                    .or_default()
                    .insert([sample % width, sample / width], normal);
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn shared_normals_match_a_single_heightfield() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        for z in 0..3 {
            for x in 0..5 {
                bytes.push((x * x * 5 + z * z * 3) as u8);
            }
        }
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let whole = map.tiles(5).unwrap().remove(0).field.to_mesh().unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let normals = scene.terrain_seam_normals(&ids).unwrap();
        let mut reversed = ids.clone();
        reversed.reverse();
        assert_eq!(normals, scene.terrain_seam_normals(&reversed).unwrap());
        for z in 0..3 {
            let a = normals[&ids[0]][&[2, z]];
            let b = normals[&ids[1]][&[0, z]];
            assert_eq!(a, b);
            let expected = whole.vertex_normals()[z * 5 + 2];
            for axis in 0..3 {
                assert!((a[axis] - expected[axis]).abs() < 0.00001);
            }
        }
    }

    #[test]
    fn shared_corner_normals_include_both_axes() {
        let mut bytes = b"P5\n5 5\n255\n".to_vec();
        for z in 0..5 {
            for x in 0..5 {
                bytes.push((x * x * 4 + z * z * 3) as u8);
            }
        }
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let whole = map.tiles(5).unwrap().remove(0).field.to_mesh().unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let normals = scene.terrain_seam_normals(&ids).unwrap();
        let expected = whole.vertex_normals()[2 * 5 + 2];
        for (&id, point) in ids.iter().zip([[2, 2], [0, 2], [2, 0], [0, 0]]) {
            let actual = normals[&id][&point];
            for axis in 0..3 {
                assert!((actual[axis] - expected[axis]).abs() < 0.00001);
            }
        }
    }
}
