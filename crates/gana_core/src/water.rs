//! A finite planar water surface for scene authoring and volume queries.
use crate::{Material, Mesh, Scene, WaterWaves};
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

impl Scene {
    /// Query the nearest water surface containing a world-space point.
    pub fn water_at(&self, point: [f32; 3]) -> Result<Option<WaterHit>, String> {
        self.water_query(point, None)
    }

    /// Query a wave-displaced surface. The volume bottom remains at local Y = -1.
    pub fn water_wave_at(
        &self,
        point: [f32; 3],
        seconds: f64,
        waves: &WaterWaves,
    ) -> Result<Option<WaterHit>, String> {
        if !seconds.is_finite() {
            return Err("Invalid water wave time".into());
        }
        self.water_query(point, Some((seconds, waves)))
    }

    fn water_query(
        &self,
        point: [f32; 3],
        waves: Option<(f64, &WaterWaves)>,
    ) -> Result<Option<WaterHit>, String> {
        if !point.iter().all(|v| v.is_finite()) {
            return Err("Invalid water query point".into());
        }
        let transforms = self.world_transforms()?;
        let mut best: Option<WaterHit> = None;
        for (object, world) in self.objects.iter().zip(transforms) {
            if object.mesh != Some(water_mesh_id()) {
                continue;
            }
            let (Some(inverse), Some(normal_transform)) =
                (world.inverse(), world.normal_transform())
            else {
                continue;
            };
            let p = inverse.point(point);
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
            let surface = world.point([p[0], height, p[2]]);
            let normal = normal_transform.vector(local_normal);
            let length = normal.iter().map(|v| v * v).sum::<f32>().sqrt();
            if !length.is_finite() || length < 1e-8 {
                continue;
            }
            let normal = normal.map(|v| v / length);
            let depth = (0..3)
                .map(|i| (surface[i] - point[i]) * normal[i])
                .sum::<f32>()
                .max(0.);
            if best.is_none_or(|hit| depth < hit.depth) {
                best = Some(WaterHit {
                    object: object.id,
                    surface,
                    normal,
                    depth,
                });
            }
        }
        Ok(best)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MeshAsset, SceneObject, Transform};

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
