//! Thermal erosion over an explicitly selected aligned terrain region.
use super::{install_fields, layout_with_pairs, seam_heights_match};
use crate::{
    terrain::generation::THERMAL_NEIGHBORS, HeightField, ThermalErosionReport,
    ThermalErosionSettings,
};
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};

#[derive(Debug, Default, PartialEq)]
pub struct TerrainErosionResult {
    /// Counts unique world samples, including shared borders only once.
    pub report: ThermalErosionReport,
    pub changed_objects: Vec<u64>,
    pub previous_meshes: Vec<u64>,
    pub removed_meshes: Vec<u64>,
}

impl crate::Scene {
    /// Erode aligned tiles as one region. Only the region's exterior is fixed.
    /// Shared samples are solved once and published identically to every tile.
    pub fn erode_terrain_tiles(
        &mut self,
        objects: &[u64],
        settings: ThermalErosionSettings,
    ) -> Result<TerrainErosionResult, String> {
        self.erode_terrain_tiles_inner(objects, settings, None, || false)
    }

    /// Erode and remove unreferenced replaced meshes, retaining protected IDs.
    pub fn erode_terrain_tiles_with_cleanup(
        &mut self,
        objects: &[u64],
        settings: ThermalErosionSettings,
        protected_meshes: &[u64],
    ) -> Result<TerrainErosionResult, String> {
        self.erode_terrain_tiles_inner(objects, settings, Some(protected_meshes), || false)
    }

    /// Cancel between processing stages and iterations. Cancellation leaves the scene unchanged.
    pub fn erode_terrain_tiles_cancellable(
        &mut self,
        objects: &[u64],
        settings: ThermalErosionSettings,
        cancelled: impl Fn() -> bool,
    ) -> Result<TerrainErosionResult, String> {
        self.erode_terrain_tiles_inner(objects, settings, None, cancelled)
    }

    fn erode_terrain_tiles_inner(
        &mut self,
        objects: &[u64],
        settings: ThermalErosionSettings,
        cleanup: Option<&[u64]>,
        cancelled: impl Fn() -> bool,
    ) -> Result<TerrainErosionResult, String> {
        settings.validate()?;
        if cancelled() {
            return Err("Terrain erosion cancelled".into());
        }
        let (tiles, pairs) = layout_with_pairs(self, objects)?;
        if !seam_heights_match(&tiles, &pairs)? {
            return Err("Repair terrain seams before erosion".into());
        }
        let count = tiles
            .iter()
            .try_fold(0usize, |sum, tile| {
                let (w, d, _) = tile.field.dimensions();
                sum.checked_add(w.checked_mul(d)?)
            })
            .ok_or("Terrain erosion sample count overflow")?;
        let mut indices = HashMap::new();
        indices
            .try_reserve(count)
            .map_err(|_| "Insufficient erosion memory")?;
        let mut samples = Vec::new();
        samples
            .try_reserve_exact(count)
            .map_err(|_| "Insufficient erosion memory")?;
        for tile in &tiles {
            if cancelled() {
                return Err("Terrain erosion cancelled".into());
            }
            let (width, depth, _) = tile.field.dimensions();
            for z in 0..depth {
                for x in 0..width {
                    let position = (tile.grid[1] + z as i64, tile.grid[0] + x as i64);
                    if let std::collections::hash_map::Entry::Vacant(entry) =
                        indices.entry(position)
                    {
                        entry.insert(samples.len());
                        samples.push((position, f64::from(tile.field.heights()[z * width + x])));
                    }
                }
            }
        }
        // Stable world order gives the same transfer ordering regardless of selection order.
        samples.sort_unstable_by_key(|s| s.0);
        for (index, &(position, _)) in samples.iter().enumerate() {
            indices.insert(position, index);
        }
        let missing = usize::MAX;
        let mut adjacent = Vec::new();
        adjacent
            .try_reserve_exact(samples.len())
            .map_err(|_| "Insufficient erosion memory")?;
        for (index, &((z, x), _)) in samples.iter().enumerate() {
            if index % 4096 == 0 && cancelled() {
                return Err("Terrain erosion cancelled".into());
            }
            let neighbors = THERMAL_NEIGHBORS
                .map(|(dx, dz)| indices.get(&(z + dz, x + dx)).copied().unwrap_or(missing));
            // Freeze the exterior ring, including holes and disconnected boundaries.
            adjacent.push(if neighbors.contains(&missing) {
                [missing; 8]
            } else {
                neighbors
            });
        }
        let interior: Vec<_> = adjacent.iter().map(|a| a[0] != missing).collect();
        let spacing = f64::from(tiles[0].field.dimensions().2);
        let slope = f64::from(settings.talus_degrees).to_radians().tan();
        let thresholds = THERMAL_NEIGHBORS.map(|(dx, dz)| {
            slope
                * spacing
                * if dx != 0 && dz != 0 {
                    std::f64::consts::SQRT_2
                } else {
                    1.
                }
        });
        let mut delta = Vec::new();
        delta
            .try_reserve_exact(samples.len())
            .map_err(|_| "Insufficient erosion memory")?;
        delta.resize(samples.len(), 0.);
        let mut report = ThermalErosionReport::default();
        for _ in 0..settings.iterations {
            if cancelled() {
                return Err("Terrain erosion cancelled".into());
            }
            delta.fill(0.);
            let mut moved = 0.;
            for (i, neighbors) in adjacent.iter().enumerate() {
                if !interior[i] {
                    continue;
                }
                let mut best = 0.;
                let mut destination = i;
                for (direction, &j) in neighbors.iter().enumerate() {
                    if !interior[j] {
                        continue;
                    }
                    let excess = samples[i].1 - samples[j].1 - thresholds[direction];
                    if excess > best {
                        best = excess;
                        destination = j;
                    }
                }
                if best > 0. {
                    let amount = best * f64::from(settings.strength) * 0.125;
                    delta[i] -= amount;
                    delta[destination] += amount;
                    moved += amount;
                }
            }
            report.iterations += 1;
            report.transported_volume += moved * spacing * spacing;
            if moved == 0. {
                break;
            }
            for ((_, height), change) in samples.iter_mut().zip(&delta) {
                *height += change;
            }
        }
        let mut fields: Vec<HeightField> = tiles.iter().map(|t| t.field.clone()).collect();
        let mut changed = BTreeSet::new();
        // Count each shared sample once, while copying it to every owning tile.
        let mut changed_samples = vec![false; samples.len()];
        for (i, tile) in tiles.iter().enumerate() {
            if cancelled() {
                return Err("Terrain erosion cancelled".into());
            }
            let (width, depth, _) = tile.field.dimensions();
            for z in 0..depth {
                for x in 0..width {
                    let position = (tile.grid[1] + z as i64, tile.grid[0] + x as i64);
                    let index = indices[&position];
                    let height = samples[index].1 as f32;
                    if !height.is_finite() || height.abs() > 10000. {
                        return Err("Erosion produced invalid heights".into());
                    }
                    let sample = z * width + x;
                    if height.to_bits() != tile.field.heights()[sample].to_bits() {
                        Arc::make_mut(&mut fields[i].heights)[sample] = height;
                        changed.insert(i);
                        changed_samples[index] = true;
                    }
                }
            }
        }
        report.changed_samples = changed_samples.iter().filter(|&&changed| changed).count();
        if cancelled() {
            return Err("Terrain erosion cancelled".into());
        }
        let (next, update) = install_fields(self, &tiles, &fields, changed, cleanup)?;
        *self = next;
        Ok(TerrainErosionResult {
            report,
            changed_objects: update.changed_objects,
            previous_meshes: update.previous_meshes,
            removed_meshes: update.removed_meshes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (crate::Scene, Vec<u64>, HeightField) {
        let mut bytes = b"P5\n#gana-height-range 0 25\n5 5\n25\n".to_vec();
        bytes.extend(0..25);
        let field = HeightField::decode_pgm(&bytes).unwrap();
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        (scene, ids, field)
    }

    #[test]
    fn tiled_thermal_erosion_matches_single_field_and_round_trips() {
        let (mut scene, ids, mut reference) = fixture();
        assert_eq!(scene.connected_terrain_tiles(ids[0]).unwrap(), ids);
        let settings = ThermalErosionSettings::default();
        let expected = reference.erode_thermal(settings).unwrap();
        let mut reversed = ids.clone();
        reversed.reverse();
        let result = scene.erode_terrain_tiles(&reversed, settings).unwrap();
        assert_eq!(result.report.changed_samples, expected.changed_samples);
        assert!(result.report.changed_samples > 0);
        assert_eq!(
            scene
                .inspect_terrain_seams(&ids)
                .unwrap()
                .mismatched_samples,
            0
        );
        let loaded = crate::scene_io::decode(&crate::scene_io::encode(&scene).unwrap()).unwrap();
        for object in &loaded.objects {
            let field = loaded.terrain(object.mesh.unwrap()).unwrap();
            let (width, depth, step) = field.dimensions();
            for z in 0..depth {
                for x in 0..width {
                    let wx =
                        object.transform.position[0] + (x as f32 - (width - 1) as f32 * 0.5) * step;
                    let wz =
                        object.transform.position[2] + (z as f32 - (depth - 1) as f32 * 0.5) * step;
                    assert!(
                        (field.heights()[z * width + x] - reference.sample(wx, wz).unwrap()).abs()
                            < 0.0001
                    );
                }
            }
        }
    }

    #[test]
    fn tiled_thermal_erosion_rejects_cancellation_and_broken_seams_atomically() {
        let (mut scene, ids, _) = fixture();
        let before = crate::scene_io::encode(&scene).unwrap();
        assert!(scene
            .erode_terrain_tiles_cancellable(&ids, Default::default(), || true)
            .is_err());
        assert_eq!(crate::scene_io::encode(&scene).unwrap(), before);
        scene
            .sculpt_terrain_tiles(
                &ids[..1],
                [0., 0.],
                crate::Brush {
                    mode: crate::BrushMode::Raise,
                    radius: 2.,
                    strength: 1.,
                },
            )
            .unwrap();
        let broken = crate::scene_io::encode(&scene).unwrap();
        assert!(scene.erode_terrain_tiles(&ids, Default::default()).is_err());
        assert_eq!(crate::scene_io::encode(&scene).unwrap(), broken);
    }

    #[test]
    fn connected_tiles_exclude_distant_objects_and_reject_overlaps() {
        let (mut scene, ids, _) = fixture();
        let mut other = scene.objects[0].clone();
        other.id = 10000;
        other.transform.position[0] += 100.;
        scene.objects.push(other.clone());
        assert_eq!(scene.connected_terrain_tiles(ids[0]).unwrap(), ids);
        assert_eq!(
            scene.connected_terrain_tiles(other.id).unwrap(),
            vec![other.id]
        );
        other.id += 1;
        other.transform.position[0] -= 100.;
        scene.objects.push(other);
        assert!(scene.connected_terrain_tiles(ids[0]).is_err());
    }

    #[test]
    fn tiled_thermal_erosion_cleanup_keeps_protected_meshes() {
        let (mut scene, ids, _) = fixture();
        let protected = scene.objects[0].mesh.unwrap();
        let result = scene
            .erode_terrain_tiles_with_cleanup(&ids, Default::default(), &[protected])
            .unwrap();
        assert!(!result.removed_meshes.contains(&protected));
        assert!(scene.asset(protected).is_some());
        for id in result.changed_objects {
            let object = scene.objects.iter().find(|o| o.id == id).unwrap();
            assert!(scene.terrain(object.mesh.unwrap()).is_some());
        }
    }

    #[test]
    #[ignore = "synthetic release benchmark"]
    fn benchmark_tiled_thermal_erosion() {
        let mut bytes = b"P5\n#gana-height-range 0 100\n257 257\n255\n".to_vec();
        for z in 0..257usize {
            for x in 0..257usize {
                bytes.push(((x * 31 + z * 17 + x * z) % 256) as u8);
            }
        }
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Benchmark", &map, 65).unwrap();
        let mut times = Vec::new();
        for _ in 0..5 {
            let mut copy = scene.clone();
            let start = std::time::Instant::now();
            let result = copy.erode_terrain_tiles(&ids, Default::default()).unwrap();
            std::hint::black_box(result);
            times.push(start.elapsed());
        }
        times.sort_unstable();
        eprintln!(
            "16 tiles, 257x257 samples, 24 iterations, median {:?}",
            times[2]
        );
    }
}
