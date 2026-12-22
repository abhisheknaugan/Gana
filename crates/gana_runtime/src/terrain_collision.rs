use gana_core::{Affine, HeightField, Scene};

struct Terrain {
    object: u64,
    field: HeightField,
    world: Affine,
    inverse: Affine,
    normal: Affine,
    bounds: [[f32; 3]; 2],
}

/// Cached static terrain transforms for physics queries.
#[derive(Default)]
pub struct TerrainCollision {
    terrain: Vec<Terrain>,
}

impl TerrainCollision {
    pub fn new(scene: &Scene) -> Result<Self, String> {
        let mut terrain = Vec::new();
        for (object, world) in scene.objects.iter().zip(scene.world_transforms()?) {
            let Some(id) = object.mesh else { continue };
            let Some(field) = scene.terrain(id) else {
                continue;
            };
            let (Some(inverse), Some(normal)) = (world.inverse(), world.normal_transform()) else {
                continue;
            };
            let bounds = scene.asset(id).ok_or("Missing terrain mesh")?.mesh.bounds();
            let mut transformed = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
            for corner in 0..8 {
                let p = world.point(std::array::from_fn(|i| bounds[(corner >> i) & 1][i]));
                for i in 0..3 {
                    transformed[0][i] = transformed[0][i].min(p[i]);
                    transformed[1][i] = transformed[1][i].max(p[i]);
                }
            }
            terrain.push(Terrain {
                object: object.id,
                field: field.clone(),
                world,
                inverse,
                normal,
                bounds: transformed,
            });
        }
        Ok(Self { terrain })
    }

    pub fn ground(&self, x: f32, z: f32) -> Option<(f32, [f32; 3])> {
        let (mut top, mut bottom) = (f32::NEG_INFINITY, f32::INFINITY);
        for t in &self.terrain {
            if x >= t.bounds[0][0]
                && x <= t.bounds[1][0]
                && z >= t.bounds[0][2]
                && z <= t.bounds[1][2]
            {
                top = top.max(t.bounds[1][1]);
                bottom = bottom.min(t.bounds[0][1]);
            }
        }
        if !top.is_finite() || !bottom.is_finite() {
            return None;
        }
        self.surface(x, z, top + 1., bottom - 1.)
    }

    /// Query terrain triangles in world space. The direction is normalized internally.
    pub fn raycast(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        max: f32,
        exclude: Option<u64>,
    ) -> Result<Option<crate::ColliderHit>, String> {
        let length = direction.iter().map(|v| v * v).sum::<f32>().sqrt();
        if !origin.iter().chain(&direction).all(|v| v.is_finite())
            || !length.is_finite()
            || length < 1e-8
            || !max.is_finite()
            || max < 0.
        {
            return Err("Invalid terrain ray".into());
        }
        let direction = direction.map(|v| v / length);
        let mut best: Option<crate::ColliderHit> = None;
        for terrain in &self.terrain {
            if exclude == Some(terrain.object) {
                continue;
            }
            let Some(local) = terrain.field.raycast(
                terrain.inverse.point(origin),
                terrain.inverse.vector(direction),
            ) else {
                continue;
            };
            let position = terrain.world.point(local);
            let distance = (0..3)
                .map(|i| (position[i] - origin[i]) * direction[i])
                .sum::<f32>();
            if distance < 0.
                || distance > max
                || best.is_some_and(|h| (distance, terrain.object) >= (h.distance, h.object))
            {
                continue;
            }
            let Some((_, n)) = terrain.field.surface_at(local[0], local[2]) else {
                continue;
            };
            let n = terrain.normal.vector(n);
            let length = n.iter().map(|v| v * v).sum::<f32>().sqrt();
            if !length.is_finite() || length < 1e-8 {
                continue;
            }
            let normal = n.map(|v| v / length);
            best = Some(crate::ColliderHit {
                object: terrain.object,
                position,
                normal,
                distance,
            });
        }
        Ok(best)
    }

    /// Distance to the first terrain triangle along a world-space ray.
    pub(crate) fn ray_distance(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        max: f32,
    ) -> Option<f32> {
        let mut best = max;
        let mut found = false;
        for t in &self.terrain {
            let Some(local) = t
                .field
                .raycast(t.inverse.point(origin), t.inverse.vector(direction))
            else {
                continue;
            };
            let p = t.world.point(local);
            let distance: f32 = (0..3).map(|i| (p[i] - origin[i]) * direction[i]).sum();
            if distance >= 0. && distance <= best {
                best = distance;
                found = true;
            }
        }
        found.then_some(best)
    }

    /// Highest upward-facing surface between the supplied world heights.
    pub fn surface(&self, x: f32, z: f32, ceiling: f32, floor: f32) -> Option<(f32, [f32; 3])> {
        if ![x, z, ceiling, floor].iter().all(|v| v.is_finite()) || ceiling < floor {
            return None;
        }
        let mut best: Option<(f32, [f32; 3])> = None;
        for t in &self.terrain {
            if x < t.bounds[0][0]
                || x > t.bounds[1][0]
                || z < t.bounds[0][2]
                || z > t.bounds[1][2]
                || ceiling < t.bounds[0][1]
                || floor > t.bounds[1][1]
            {
                continue;
            }
            let origin = t.inverse.point([x, ceiling, z]);
            let direction = t.inverse.vector([0., -1., 0.]);
            let local = if direction[0].abs() < 1e-7 && direction[2].abs() < 1e-7 {
                t.field
                    .surface_at(origin[0], origin[2])
                    .map(|(y, _)| [origin[0], y, origin[2]])
            } else {
                t.field.raycast(origin, direction)
            };
            let Some(local) = local else { continue };
            let y = t.world.point(local)[1];
            if y > ceiling + 1e-4 || y < floor || best.is_some_and(|(h, _)| y <= h) {
                continue;
            }
            let Some((_, n)) = t.field.surface_at(local[0], local[2]) else {
                continue;
            };
            let n = t.normal.vector(n);
            let len = n.iter().map(|v| v * v).sum::<f32>().sqrt();
            if len.is_finite() && len > 1e-8 && n[1] / len > 0.0001 {
                best = Some((y, n.map(|v| v / len)));
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{MeshAsset, SceneObject, TerrainAsset, Transform};

    #[test]
    fn cached_surface_matches_world_raycast_on_transformed_terrain() {
        let field = HeightField::flat(17, 17, 1., 2.).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Terrain".into(),
            transform: Transform {
                position: [4., 3., -2.],
                rotation: [15., 25., 0.],
                scale: [2., 1., 1.5],
            },
        });
        let cache = TerrainCollision::new(&scene).unwrap();
        let p = scene.world_transforms().unwrap()[0].point([0., 2., 0.]);
        let (height, normal) = cache.ground(p[0], p[2]).unwrap();
        let hit = scene
            .terrain_raycast([p[0], 100., p[2]], [0., -1., 0.], 200., None)
            .unwrap()
            .unwrap();
        assert!((height - hit.position[1]).abs() < 0.001);
        assert!((normal[1] - hit.normal[1]).abs() < 0.001);
        assert!(cache.ground(1000., 1000.).is_none());
        let cached = cache
            .raycast([p[0], 100., p[2]], [0., -2., 0.], 200., None)
            .unwrap()
            .unwrap();
        assert_eq!(cached.object, hit.object);
        assert!((cached.distance - hit.distance).abs() < 0.001);
        assert!((cached.normal[1] - hit.normal[1]).abs() < 0.001);
        assert!(cache
            .raycast([p[0], 100., p[2]], [0., -1., 0.], 200., Some(1))
            .unwrap()
            .is_none());
        assert!(cache
            .raycast([p[0], 100., p[2]], [0.; 3], 200., None)
            .is_err());
        let play = crate::PlaySession::new(&scene, [0.; 3]).unwrap();
        let unified = play
            .raycast_scene([p[0], 100., p[2]], [0., -1., 0.], 200., false, None)
            .unwrap()
            .unwrap();
        assert_eq!(unified.object, 1);
        assert!((unified.distance - hit.distance).abs() < 0.001);
    }
}
