//! A finite planar water surface for scene authoring and volume queries.
use crate::{Affine, Material, Mesh, Scene, WaterWaves};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterHit {
    pub object: u64,
    pub surface: [f32; 3],
    pub normal: [f32; 3],
    /// Perpendicular distance below the surface in world units.
    pub depth: f32,
}

/// The unit surface spans XZ from -0.5 to 0.5. Its volume extends one unit down.
pub fn water_mesh() -> Result<Mesh, String> {
    Mesh::new(
        vec![
            [-0.5, 0., -0.5],
            [0.5, 0., -0.5],
            [-0.5, 0., 0.5],
            [0.5, 0., 0.5],
        ],
        vec![[0, 2, 1], [1, 2, 3]],
    )?
    .with_vertex_normals(vec![[0., 1., 0.]; 4])?
    .with_materials(
        vec![Material {
            base_color: [0.025, 0.19, 0.28, 1.],
            roughness: 0.14,
            metallic: 0.05,
            ..Material::default()
        }],
        vec![0, 0],
    )
}

/// Build a sampled water surface for rendering at a given time.
/// The returned mesh is a transient preview and does not carry the water identity.
pub fn water_wave_mesh(waves: &WaterWaves, seconds: f64, segments: usize) -> Result<Mesh, String> {
    if !(1..=128).contains(&segments) {
        return Err("Water mesh segments must be between 1 and 128".into());
    }
    let side = segments + 1;
    let mut vertices = Vec::with_capacity(side * side);
    let mut normals = Vec::with_capacity(side * side);
    let mut triangles = Vec::with_capacity(segments * segments * 2);
    for z in 0..side {
        for x in 0..side {
            let px = x as f32 / segments as f32 - 0.5;
            let pz = z as f32 / segments as f32 - 0.5;
            let (height, normal) = waves.sample(px, pz, seconds)?;
            vertices.push([px, height, pz]);
            normals.push(normal);
            if x < segments && z < segments {
                let a = (z * side + x) as u32;
                let c = a + side as u32;
                triangles.extend([[a, c, a + 1], [a + 1, c, c + 1]]);
            }
        }
    }
    let count = triangles.len();
    let material = water_mesh()?.materials()[0];
    Mesh::new(vertices, triangles)?
        .with_vertex_normals(normals)?
        .with_materials(vec![material], vec![0; count])
}

pub fn water_mesh_id() -> u64 {
    static ID: OnceLock<u64> = OnceLock::new();
    *ID.get_or_init(|| water_mesh().expect("Valid water mesh").content_id())
}

/// A snapshot of water transforms for repeated world-space queries.
/// Rebuild after moving water objects or their parents.
#[derive(Clone, Debug, Default)]
pub struct WaterSurfaceIndex {
    surfaces: Vec<WaterSurface>,
}

#[derive(Clone, Debug)]
struct WaterSurface {
    object: u64,
    world: Affine,
    inverse: Affine,
    normal_transform: Affine,
}

impl WaterSurfaceIndex {
    pub fn new(scene: &Scene) -> Result<Self, String> {
        let transforms = scene.world_transforms()?;
        let mut surfaces = Vec::new();
        for (object, world) in scene.objects.iter().zip(transforms) {
            if object.mesh != Some(water_mesh_id()) {
                continue;
            }
            if let (Some(inverse), Some(normal_transform)) =
                (world.inverse(), world.normal_transform())
            {
                surfaces.push(WaterSurface {
                    object: object.id,
                    world,
                    inverse,
                    normal_transform,
                });
            }
        }
        Ok(Self { surfaces })
    }

    pub fn water_at(&self, point: [f32; 3]) -> Result<Option<WaterHit>, String> {
        self.query(point, None)
    }

    pub fn water_wave_at(
        &self,
        point: [f32; 3],
        seconds: f64,
        waves: &WaterWaves,
    ) -> Result<Option<WaterHit>, String> {
        if !seconds.is_finite() {
            return Err("Invalid water wave time".into());
        }
        self.query(point, Some((seconds, waves)))
    }

    /// Fraction of a world-space segment inside the union of water volumes.
    /// Wave crossings are approximated with bounded subdivision and bisection.
    pub fn submerged_fraction(
        &self,
        start: [f32; 3],
        end: [f32; 3],
        seconds: f64,
        waves: &WaterWaves,
    ) -> Result<f32, String> {
        if !start.iter().chain(&end).all(|v| v.is_finite()) || !seconds.is_finite() {
            return Err("Invalid water segment".into());
        }
        let mut intervals = Vec::new();
        for surface in &self.surfaces {
            let a = surface.inverse.point(start);
            let b = surface.inverse.point(end);
            let delta: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
            let (mut lo, mut hi) = (0_f32, 1_f32);
            // Clip against the finite local footprint and the volume bottom.
            for (axis, min, max) in [(0, -0.5, 0.5), (1, -1., f32::INFINITY), (2, -0.5, 0.5)] {
                if delta[axis] == 0. {
                    if a[axis] < min || a[axis] > max {
                        hi = -1.;
                        break;
                    }
                } else {
                    let t0 = (min - a[axis]) / delta[axis];
                    let t1 = (max - a[axis]) / delta[axis];
                    lo = lo.max(t0.min(t1));
                    hi = hi.min(t0.max(t1));
                }
            }
            if lo >= hi {
                continue;
            }
            // Vertical local columns have one wave height and can be clipped exactly.
            if delta[0] == 0. && delta[2] == 0. {
                let height = waves.sample(a[0], a[2], seconds)?.0;
                if delta[1] == 0. {
                    if a[1] <= height {
                        intervals.push((lo, hi));
                    }
                } else {
                    let crossing = (height - a[1]) / delta[1];
                    if delta[1] > 0. {
                        hi = hi.min(crossing);
                    } else {
                        lo = lo.max(crossing);
                    }
                    if lo < hi {
                        intervals.push((lo, hi));
                    }
                }
                continue;
            }
            let inside = |t: f32| -> Result<bool, String> {
                let x = a[0] + delta[0] * t;
                let y = a[1] + delta[1] * t;
                let z = a[2] + delta[2] * t;
                Ok(y <= waves.sample(x, z, seconds)?.0)
            };
            let mut previous = lo;
            let mut was_inside = inside(lo)?;
            let mut entry = was_inside.then_some(lo);
            for step in 1..=16 {
                let current = lo + (hi - lo) * (step as f32 / 16.);
                let is_inside = inside(current)?;
                if is_inside != was_inside {
                    let (mut left, mut right) = (previous, current);
                    for _ in 0..16 {
                        let mid = (left + right) * 0.5;
                        if inside(mid)? == was_inside {
                            left = mid;
                        } else {
                            right = mid;
                        }
                    }
                    let crossing = (left + right) * 0.5;
                    if is_inside {
                        entry = Some(crossing);
                    } else if let Some(from) = entry.take() {
                        intervals.push((from, crossing));
                    }
                }
                previous = current;
                was_inside = is_inside;
            }
            if let Some(from) = entry {
                intervals.push((from, hi));
            }
        }
        intervals.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let (mut total, mut covered_to) = (0., 0_f32);
        for (from, to) in intervals {
            total += (to - from.max(covered_to)).max(0.);
            covered_to = covered_to.max(to);
        }
        Ok(total.clamp(0., 1.))
    }

    fn query(
        &self,
        point: [f32; 3],
        waves: Option<(f64, &WaterWaves)>,
    ) -> Result<Option<WaterHit>, String> {
        if !point.iter().all(|v| v.is_finite()) {
            return Err("Invalid water query point".into());
        }
        let mut best: Option<WaterHit> = None;
        for surface in &self.surfaces {
            let p = surface.inverse.point(point);
            if !(-0.5..=0.5).contains(&p[0]) || p[1] < -1. || !(-0.5..=0.5).contains(&p[2]) {
                continue;
            }
            let (height, local_normal) = match waves {
                Some((seconds, waves)) => waves.sample(p[0], p[2], seconds)?,
                None => (0., [0., 1., 0.]),
            };
            if p[1] > height {
                continue;
            }
            let point_on_surface = surface.world.point([p[0], height, p[2]]);
            let normal = surface.normal_transform.vector(local_normal);
            let length = normal.iter().map(|v| v * v).sum::<f32>().sqrt();
            if !length.is_finite() || length < 1e-8 {
                continue;
            }
            let normal = normal.map(|v| v / length);
            let depth = (0..3)
                .map(|i| (point_on_surface[i] - point[i]) * normal[i])
                .sum::<f32>()
                .max(0.);
            if best.is_none_or(|hit| depth < hit.depth) {
                best = Some(WaterHit {
                    object: surface.object,
                    surface: point_on_surface,
                    normal,
                    depth,
                });
            }
        }
        Ok(best)
    }
}

impl Scene {
    /// Query the nearest water surface containing a world-space point.
    pub fn water_at(&self, point: [f32; 3]) -> Result<Option<WaterHit>, String> {
        WaterSurfaceIndex::new(self)?.water_at(point)
    }

    /// Query a wave-displaced surface. The volume bottom remains at local Y = -1.
    pub fn water_wave_at(
        &self,
        point: [f32; 3],
        seconds: f64,
        waves: &WaterWaves,
    ) -> Result<Option<WaterHit>, String> {
        WaterSurfaceIndex::new(self)?.water_wave_at(point, seconds, waves)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MeshAsset, SceneObject, Transform};

    #[test]
    fn submerged_segments_clip_bottom_and_merge_overlapping_water() {
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Water".into(), water_mesh().unwrap()).unwrap())
            .unwrap();
        for id in 1..=2 {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: "Water".into(),
                transform: Transform::default(),
            });
        }
        let index = WaterSurfaceIndex::new(&scene).unwrap();
        let flat = WaterWaves::new(vec![]).unwrap();
        let fraction = index
            .submerged_fraction([0., -2., 0.], [0., 2., 0.], 0., &flat)
            .unwrap();
        assert!((fraction - 0.25).abs() < 1e-5);
        assert_eq!(
            index
                .submerged_fraction([2., -2., 0.], [2., 2., 0.], 0., &flat)
                .unwrap(),
            0.
        );
        assert!(index
            .submerged_fraction([f32::NAN, 0., 0.], [0.; 3], 0., &flat)
            .is_err());
        scene.objects[1].transform.position[1] = -0.5;
        let overlap = WaterSurfaceIndex::new(&scene).unwrap();
        assert!(
            (overlap
                .submerged_fraction([0., -2., 0.], [0., 2., 0.], 0., &flat)
                .unwrap()
                - 0.375)
                .abs()
                < 1e-5
        );
        scene.objects.pop();
        scene.objects[0].transform.rotation[2] = 90.;
        let rotated = WaterSurfaceIndex::new(&scene).unwrap();
        assert!(
            (rotated
                .submerged_fraction([0.5, -2., 0.], [0.5, 2., 0.], 0., &flat)
                .unwrap()
                - 0.25)
                .abs()
                < 1e-4
        );
    }

    #[test]
    fn water_index_is_a_transform_snapshot() {
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Water".into(), water_mesh().unwrap()).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Water".into(),
            transform: Transform::default(),
        });
        let index = WaterSurfaceIndex::new(&scene).unwrap();
        let waves = WaterWaves::gentle();
        for point in [[0., -0.5, 0.], [0.6, -0.5, 0.], [0., 0.5, 0.]] {
            assert_eq!(
                index.water_at(point).unwrap(),
                scene.water_at(point).unwrap()
            );
            assert_eq!(
                index.water_wave_at(point, 0.7, &waves).unwrap(),
                scene.water_wave_at(point, 0.7, &waves).unwrap()
            );
        }
        scene.objects[0].transform.position[0] = 10.;
        assert!(index.water_at([0., -0.5, 0.]).unwrap().is_some());
        let updated = WaterSurfaceIndex::new(&scene).unwrap();
        assert!(updated.water_at([0., -0.5, 0.]).unwrap().is_none());
        assert!(updated.water_at([10., -0.5, 0.]).unwrap().is_some());
        assert!(index.water_at([f32::NAN, 0., 0.]).is_err());
        assert!(index.water_wave_at([0.; 3], f64::NAN, &waves).is_err());
    }

    #[test]
    fn wave_mesh_matches_queries_and_winds_upward() {
        let waves = WaterWaves::new(vec![crate::WaterWave {
            direction: [1., 0.],
            amplitude: 0.1,
            wavelength: 1.,
            speed: 0.25,
            phase: 0.,
        }])
        .unwrap();
        let mesh = water_wave_mesh(&waves, 0.5, 8).unwrap();
        assert_eq!(mesh.vertices().len(), 81);
        assert_eq!(mesh.triangles().len(), 128);
        for vertex in mesh.vertices() {
            assert!((vertex[1] - waves.sample(vertex[0], vertex[2], 0.5).unwrap().0).abs() < 1e-6);
        }
        let [a, b, c] = mesh.triangles()[0].map(|i| mesh.vertices()[i as usize]);
        let cross_y = (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]);
        assert!(cross_y > 0.);
        assert!(water_wave_mesh(&waves, 0., 0).is_err());
        assert!(water_wave_mesh(&waves, f64::NAN, 2).is_err());
    }

    #[test]
    fn waves_move_surface_and_report_transformed_normals() {
        let waves = WaterWaves::new(vec![crate::WaterWave {
            direction: [1., 0.],
            amplitude: 0.1,
            wavelength: 1.,
            speed: 0.25,
            phase: 0.,
        }])
        .unwrap();
        let (height, normal) = waves.sample(0., 0., 0.).unwrap();
        assert!(height.abs() < 1e-6);
        assert!(normal[0] < 0. && normal[1] > 0.);
        assert!((waves.sample(0., 0., 1.).unwrap().0 + 0.1).abs() < 1e-6);
        assert!(waves.sample(0., 0., f64::NAN).is_err());

        let mut scene = Scene::default();
        let id = scene
            .add_asset(crate::MeshAsset::new("Water".into(), water_mesh().unwrap()).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(id),
            material: None,
            name: "Water".into(),
            transform: Transform {
                scale: [2., 3., 4.],
                ..Default::default()
            },
        });
        let hit = scene
            .water_wave_at([0.5, 0.1, 0.], 0., &waves)
            .unwrap()
            .unwrap();
        assert!((hit.surface[1] - 0.3).abs() < 1e-5);
        assert!(scene.water_at([0.5, 0.1, 0.]).unwrap().is_none());
        assert!(scene
            .water_wave_at([0.5, 0.4, 0.], 0., &waves)
            .unwrap()
            .is_none());
    }

    #[test]
    fn water_volume_queries_respect_transforms_and_round_trip() {
        let mut scene = Scene::default();
        let id = scene
            .add_asset(MeshAsset::new("Water".into(), water_mesh().unwrap()).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(id),
            material: None,
            name: "Water".into(),
            transform: Transform {
                position: [3., 5., 0.],
                scale: [10., 2., 10.],
                ..Default::default()
            },
        });
        let hit = scene.water_at([3., 4., 0.]).unwrap().unwrap();
        assert_eq!(hit.depth, 1.);
        assert_eq!(hit.surface, [3., 5., 0.]);
        assert!(scene.water_at([3., 2., 0.]).unwrap().is_none());
        assert!(scene.water_at([9., 4., 0.]).unwrap().is_none());
        assert!(scene.water_at([f32::NAN, 0., 0.]).is_err());
        let restored = crate::scene_io::decode(&crate::scene_io::encode(&scene).unwrap()).unwrap();
        assert_eq!(restored.water_at([3., 4., 0.]).unwrap(), Some(hit));
    }
}
