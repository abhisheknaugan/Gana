//! A finite planar water surface for scene authoring and volume queries.
use crate::{Material, Mesh, Scene};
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

fn water_id() -> u64 {
    static ID: OnceLock<u64> = OnceLock::new();
    *ID.get_or_init(|| water_mesh().expect("Valid water mesh").content_id())
}

impl Scene {
    /// Query the nearest water surface containing a world-space point.
    pub fn water_at(&self, point: [f32; 3]) -> Result<Option<WaterHit>, String> {
        if !point.iter().all(|v| v.is_finite()) {
            return Err("Invalid water query point".into());
        }
        let transforms = self.world_transforms()?;
        let mut best: Option<WaterHit> = None;
        for (object, world) in self.objects.iter().zip(transforms) {
            if object.mesh != Some(water_id()) {
                continue;
            }
            let (Some(inverse), Some(normal_transform)) =
                (world.inverse(), world.normal_transform())
            else {
                continue;
            };
            let p = inverse.point(point);
            if !(-0.5..=0.5).contains(&p[0])
                || !(-1.0..=0.).contains(&p[1])
                || !(-0.5..=0.5).contains(&p[2])
            {
                continue;
            }
            let surface = world.point([p[0], 0., p[2]]);
            let normal = normal_transform.vector([0., 1., 0.]);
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
