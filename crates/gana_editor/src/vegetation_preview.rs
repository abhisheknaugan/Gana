//! Incremental editor presentation for the saved vegetation profile.
use gana_core::{Affine, HeightField, Scene, VegetationMeshBinding, VegetationProfile};
use gana_runtime::{RenderBatch, SceneVegetation, TerrainCollision, ViewFrustum};

struct TerrainKey {
    object: u64,
    mesh: u64,
    world: Affine,
    field: HeightField,
}

#[derive(Default)]
pub struct VegetationPreview {
    profile: Option<VegetationProfile>,
    bindings: Vec<VegetationMeshBinding>,
    terrain_keys: Vec<TerrainKey>,
    terrain: TerrainCollision,
    controller: Option<SceneVegetation>,
    pending: bool,
}

impl VegetationPreview {
    pub fn pending(&self) -> bool {
        self.pending
    }

    pub fn update(
        &mut self,
        scene: &Scene,
        transforms: &[Affine],
        eye: [f32; 3],
        frustum: Option<&ViewFrustum>,
    ) -> Result<Vec<RenderBatch>, String> {
        self.pending = false;
        if scene.vegetation_profile.is_none() {
            *self = Self::default();
            return Ok(Vec::new());
        }
        scene.validate_vegetation_bindings()?;
        let keys: Vec<_> = scene
            .objects
            .iter()
            .zip(transforms)
            .filter_map(|(o, &world)| {
                let mesh = o.mesh?;
                let field = scene.terrain(mesh)?;
                Some(TerrainKey {
                    object: o.id,
                    mesh,
                    world,
                    field: field.clone(),
                })
            })
            .collect();
        let same_terrain = keys.len() == self.terrain_keys.len()
            && keys.iter().zip(&self.terrain_keys).all(|(a, b)| {
                a.object == b.object
                    && a.mesh == b.mesh
                    && a.world == b.world
                    && a.field.shares_storage(&b.field)
            });
        if !same_terrain
            || self.profile != scene.vegetation_profile
            || self.bindings != scene.vegetation_mesh_bindings
            || self.controller.is_none()
        {
            let terrain = TerrainCollision::new(scene)?;
            let config = gana_runtime::SceneVegetationConfig {
                loads_per_update: 8,
                ..Default::default()
            };
            let controller = SceneVegetation::from_scene(scene, config)?;
            self.terrain = terrain;
            self.terrain_keys = keys;
            self.profile = scene.vegetation_profile.clone();
            self.bindings.clone_from(&scene.vegetation_mesh_bindings);
            self.controller = controller;
        }
        let Some(controller) = &mut self.controller else {
            return Ok(Vec::new());
        };
        let observers = [[f64::from(eye[0]), f64::from(eye[2])]];
        let frame = if let Some(frustum) = frustum {
            controller.update_batches_in_frustum(
                scene,
                &self.terrain,
                &observers,
                |_, _| 1.,
                frustum,
            )?
        } else {
            controller.update_batches(scene, &self.terrain, &observers, |_, _| 1.)?
        };
        self.pending = frame.streaming.pending > 0;
        Ok(frame.batches)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{
        Mesh, MeshAsset, SceneObject, TerrainAsset, Transform, VegetationLod, VegetationSettings,
        VegetationSpecies,
    };

    fn scene() -> Scene {
        let mut scene = Scene::default();
        let field = HeightField::flat(65, 65, 1., 0.).unwrap();
        let terrain = scene
            .add_asset(MeshAsset::new("terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset {
            mesh: terrain,
            field,
        });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(terrain),
            material: None,
            name: "terrain".into(),
            transform: Transform::default(),
        });
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let tree = scene
            .add_asset(MeshAsset::new("tree".into(), mesh).unwrap())
            .unwrap();
        scene.vegetation_profile = Some(
            VegetationProfile::new(
                VegetationSettings {
                    spacing: 2.,
                    density: 1.,
                    max_slope_degrees: 45.,
                    seed: 7,
                },
                vec![VegetationSpecies {
                    id: 1,
                    weight: 1.,
                    scale: [1., 1.],
                }],
                VegetationLod::new(5., 10., 20., 0.5, 3).unwrap(),
            )
            .unwrap(),
        );
        scene.vegetation_mesh_bindings.push(VegetationMeshBinding {
            species: 1,
            mesh: tree,
        });
        scene
    }

    fn frustum() -> ViewFrustum {
        ViewFrustum::from_view_projection([
            0.05, 0., 0., 0., 0., 0.05, 0., 0., 0., 0., 0.05, 0., 0., 0., 0., 1.,
        ])
        .unwrap()
    }

    #[test]
    fn vegetation_preview_streams_and_refreshes_after_edits() {
        let mut scene = scene();
        let mut preview = VegetationPreview::default();
        let transforms = scene.world_transforms().unwrap();
        let mut count = 0;
        for _ in 0..64 {
            count = preview
                .update(&scene, &transforms, [0.; 3], Some(&frustum()))
                .unwrap()
                .iter()
                .map(|b| b.instances.len())
                .sum();
            if !preview.pending() {
                break;
            }
        }
        assert!(!preview.pending());
        assert!(count > 0);
        let original = scene.terrains[0].field.clone();
        scene.terrains[0].field = HeightField::flat(65, 65, 1., 0.5).unwrap();
        preview
            .update(&scene, &transforms, [0.; 3], Some(&frustum()))
            .unwrap();
        assert!(!preview.terrain_keys[0].field.shares_storage(&original));
        scene.terrains[0].field = original.clone();
        preview
            .update(&scene, &transforms, [0.; 3], Some(&frustum()))
            .unwrap();
        assert!(preview.terrain_keys[0].field.shares_storage(&original));
        scene.vegetation_mesh_bindings.clear();
        assert!(preview
            .update(&scene, &transforms, [0.; 3], Some(&frustum()))
            .is_err());
        assert!(!preview.pending());
        scene.vegetation_profile = None;
        assert!(preview
            .update(&scene, &transforms, [0.; 3], Some(&frustum()))
            .unwrap()
            .is_empty());
        assert!(preview.controller.is_none());
    }
}
