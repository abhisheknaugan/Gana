use crate::MeshLodSelector;
use gana_core::{Affine, Material, Scene};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderInstance {
    pub object: u64,
    pub world: Affine,
}

/// A renderer can submit these instances with one mesh and material override.
#[derive(Debug)]
pub struct RenderBatch {
    pub mesh: u64,
    pub material: Option<Material>,
    pub mirrored: bool,
    pub instances: Vec<RenderInstance>,
}

#[derive(Default)]
pub struct RenderBatcher {
    lod: MeshLodSelector,
}

impl RenderBatcher {
    pub fn clear(&mut self) {
        self.lod.clear();
    }

    /// Build deterministic static mesh batches. Terrain and built-in cubes use separate paths.
    pub fn build(
        &mut self,
        scene: &Scene,
        camera: [f32; 3],
        visible: impl Fn(u64) -> bool,
        max_instances: usize,
    ) -> Result<Vec<RenderBatch>, String> {
        if max_instances == 0 || !camera.iter().all(|v| v.is_finite()) {
            return Err("Invalid render batch settings".into());
        }
        let world = scene.world_transforms()?;
        self.lod.begin_frame();
        let mut groups = BTreeMap::<(u64, Option<[u32; 6]>, bool), RenderBatch>::new();
        for (object, world) in scene.objects.iter().zip(world) {
            if !visible(object.id) || scene.terrains.iter().any(|t| Some(t.mesh) == object.mesh) {
                continue;
            }
            let Some(mesh) = self.lod.select(scene, object, world, camera) else {
                continue;
            };
            if scene.asset(mesh).is_none() {
                return Err("Missing render batch mesh".into());
            }
            if let Some(material) = object.material {
                material.validate()?;
            }
            let [a, b, c] = world.basis;
            let determinant = a[0] * (b[1] * c[2] - b[2] * c[1])
                - b[0] * (a[1] * c[2] - a[2] * c[1])
                + c[0] * (a[1] * b[2] - a[2] * b[1]);
            let mirrored = determinant < 0.;
            let key = (
                mesh,
                object.material.map(|m| m.factors().map(f32::to_bits)),
                mirrored,
            );
            let batch = groups.entry(key).or_insert_with(|| RenderBatch {
                mesh,
                material: object.material,
                mirrored,
                instances: Vec::new(),
            });
            batch.instances.push(RenderInstance {
                object: object.id,
                world,
            });
        }
        let mut result = Vec::new();
        for batch in groups.into_values() {
            for chunk in batch.instances.chunks(max_instances) {
                result.push(RenderBatch {
                    mesh: batch.mesh,
                    material: batch.material,
                    mirrored: batch.mirrored,
                    instances: chunk.to_vec(),
                });
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{Mesh, MeshAsset, SceneObject, Transform};
    #[test]
    fn separates_mirrored_overrides_and_limits_batches() {
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let id = scene
            .add_asset(MeshAsset::new("mesh".into(), mesh).unwrap())
            .unwrap();
        for n in 1..=4 {
            let mut transform = Transform::default();
            if n == 4 {
                transform.scale[0] = -1.;
            }
            scene.objects.push(SceneObject {
                id: n,
                parent: None,
                mesh: Some(id),
                material: None,
                name: n.to_string(),
                transform,
            });
        }
        let mut batcher = RenderBatcher::default();
        let batches = batcher.build(&scene, [0.; 3], |_| true, 2).unwrap();
        assert_eq!(batches.len(), 3);
        assert_eq!(batches.iter().map(|b| b.instances.len()).sum::<usize>(), 4);
        assert!(batches.iter().any(|b| b.mirrored));
        assert_eq!(
            batcher
                .build(&scene, [0.; 3], |id| id == 1, 2)
                .unwrap()
                .len(),
            1
        );
        assert!(batcher.build(&scene, [0.; 3], |_| true, 0).is_err());
    }
}
