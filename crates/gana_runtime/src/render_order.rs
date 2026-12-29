use crate::{RenderBatch, RenderInstance};
use gana_core::{Affine, Material, Mesh, MeshAsset, Scene, SceneObject};

/// CPU draw ordering. The caller must configure and restore blend and depth state
/// for each pass. Mixed meshes appear in both passes with range filtering.
#[derive(Debug, Default)]
pub struct RenderPassPlan {
    pub opaque: Vec<RenderBatch>,
    pub transparent: Vec<RenderBatch>,
}

impl RenderPassPlan {
    /// Iterate both passes for resource preparation. Mixed meshes may occur in both.
    pub fn batches(&self) -> impl Iterator<Item = &RenderBatch> {
        self.opaque.iter().chain(&self.transparent)
    }
}

/// Preserve opaque instancing and sort transparent instances back to front.
/// This uses mesh-bound centers and cannot resolve intersecting transparent faces.
pub fn plan_render_passes(
    scene: &Scene,
    batches: Vec<RenderBatch>,
    camera: [f32; 3],
    forward: [f32; 3],
) -> Result<RenderPassPlan, String> {
    if !camera.iter().chain(&forward).all(|v| v.is_finite()) || forward.iter().all(|v| *v == 0.) {
        return Err("Invalid render ordering camera".into());
    }
    let mut opaque = Vec::new();
    let mut transparent = Vec::<(f32, RenderBatch)>::new();
    let mut mesh_passes = std::collections::HashMap::new();
    // Scene::asset searches a vector. Index once per plan rather than scanning
    // the entire asset list for every batch in a large scene.
    let mut assets = std::collections::HashMap::new();
    if !batches.is_empty() {
        for asset in &scene.assets {
            assets.entry(asset.id).or_insert(asset);
        }
    }
    for batch in batches {
        if batch.instances.iter().any(|instance| {
            !instance
                .world
                .basis
                .iter()
                .flatten()
                .chain(&instance.world.translation)
                .all(|value| value.is_finite())
        }) {
            return Err("Invalid render ordering instance transform".into());
        }
        let asset = assets
            .get(&batch.mesh)
            .copied()
            .ok_or("Missing render ordering mesh")?;
        let (has_opaque, has_transparent) = if let Some(material) = batch.material {
            material.validate()?;
            let blended = material.base_color[3] < 1.;
            (!blended, blended)
        } else {
            *mesh_passes.entry(batch.mesh).or_insert_with(|| {
                let mut opaque = false;
                let mut transparent = false;
                let slots = asset.mesh.used_material_slots();
                for slot in slots
                    .iter()
                    .copied()
                    .map(Some)
                    .chain(slots.is_empty().then_some(None))
                {
                    if transparent_range(batch.mesh, &asset.mesh, slot, None) {
                        transparent = true;
                    } else {
                        opaque = true;
                    }
                    if opaque && transparent {
                        break;
                    }
                }
                (opaque, transparent)
            })
        };
        if !has_transparent {
            opaque.push(batch);
            continue;
        }
        if has_opaque {
            opaque.push(RenderBatch {
                mesh: batch.mesh,
                material: batch.material,
                mirrored: batch.mirrored,
                instances: batch.instances.clone(),
            });
        }
        for instance in batch.instances {
            let depth =
                transparent_sort_depth(instance.world, Some(asset.mesh.bounds()), camera, forward);
            if !depth.is_finite() {
                return Err("Invalid transparent instance depth".into());
            }
            transparent.push((
                depth,
                single_instance_batch(batch.mesh, batch.material, batch.mirrored, instance),
            ));
        }
    }
    transparent.sort_by(|(a, ab), (b, bb)| {
        b.total_cmp(a)
            .then_with(|| ab.instances[0].object.cmp(&bb.instances[0].object))
            .then_with(|| ab.mesh.cmp(&bb.mesh))
    });
    Ok(RenderPassPlan {
        opaque,
        transparent: transparent.into_iter().map(|(_, batch)| batch).collect(),
    })
}

/// Classify a material range using the same rules as the pass planner.
pub(crate) fn transparent_range(
    mesh_id: u64,
    mesh: &Mesh,
    slot: Option<u32>,
    override_material: Option<Material>,
) -> bool {
    if let Some(material) = override_material {
        return material.base_color[3] < 1.;
    }
    if mesh_id == gana_core::water_mesh_id() {
        return true;
    }
    slot.and_then(|slot| mesh.materials().get(slot as usize))
        .is_some_and(|m| m.base_color[3] < 1.)
}

/// Depth draws only opaque ranges. Color draws retain the requested pass.
pub(crate) fn draw_range_selected(
    mesh_id: u64,
    mesh: &Mesh,
    slot: Option<u32>,
    material: Option<Material>,
    pass: Option<bool>,
    depth: bool,
) -> bool {
    let blended = transparent_range(mesh_id, mesh, slot, material);
    (!depth || !blended) && pass.is_none_or(|transparent| transparent == blended)
}

fn single_instance_batch(
    mesh: u64,
    material: Option<gana_core::Material>,
    mirrored: bool,
    instance: RenderInstance,
) -> RenderBatch {
    RenderBatch {
        mesh,
        material,
        mirrored,
        instances: vec![instance],
    }
}

/// Classify an object for the transparent pass. Object overrides take precedence.
pub fn is_transparent_object(object: &SceneObject, asset: Option<&MeshAsset>) -> bool {
    if let Some(material) = object.material {
        return material.base_color[3] < 1.;
    }
    if object.mesh == Some(gana_core::water_mesh_id()) {
        return true;
    }
    asset.is_some_and(|a| {
        a.mesh.materials().iter().any(|m| m.base_color[3] < 1.)
            && a.mesh
                .used_material_slots()
                .iter()
                .any(|&slot| transparent_range(a.id, &a.mesh, Some(slot), None))
    })
}

/// Camera-space depth of the transformed bounds center for back-to-front sorting.
pub fn transparent_sort_depth(
    world: Affine,
    bounds: Option<[[f32; 3]; 2]>,
    camera: [f32; 3],
    forward: [f32; 3],
) -> f32 {
    let center = bounds.map_or([0.; 3], |[lo, hi]| {
        std::array::from_fn(|axis| lo[axis] * 0.5 + hi[axis] * 0.5)
    });
    let point = world.point(center);
    (point[0] - camera[0]) * forward[0]
        + (point[1] - camera[1]) * forward[1]
        + (point[2] - camera[2]) * forward[2]
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{Material, Mesh, Transform};

    #[test]
    fn render_pass_plan_resolves_each_mesh_and_rejects_missing_assets() {
        let mut scene = Scene::default();
        let mut ids = Vec::new();
        for x in [0., 2.] {
            let mesh = Mesh::new(
                vec![[x, 0., 0.], [x + 1., 0., 0.], [x, 1., 0.]],
                vec![[0, 1, 2]],
            )
            .unwrap();
            ids.push(
                scene
                    .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
                    .unwrap(),
            );
        }
        let batch = |mesh| RenderBatch {
            mesh,
            material: None,
            mirrored: false,
            instances: vec![RenderInstance {
                object: 1,
                world: Affine::default(),
            }],
        };
        let plan = plan_render_passes(
            &scene,
            ids.iter().copied().map(batch).collect(),
            [0.; 3],
            [0., 0., 1.],
        )
        .unwrap();
        assert_eq!(plan.opaque.iter().map(|b| b.mesh).collect::<Vec<_>>(), ids);
        scene.assets.clear();
        assert!(plan_render_passes(&scene, vec![batch(ids[0])], [0.; 3], [0., 0., 1.]).is_err());
    }

    #[test]
    fn render_pass_plan_rejects_invalid_instance_transforms() {
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]]).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        for alpha in [1., 0.5] {
            let batch = RenderBatch {
                mesh,
                material: Some(Material {
                    base_color: [1., 1., 1., alpha],
                    ..Default::default()
                }),
                mirrored: false,
                instances: vec![RenderInstance {
                    object: 1,
                    world: Affine {
                        translation: [f32::INFINITY, 0., 0.],
                        ..Default::default()
                    },
                }],
            };
            assert!(plan_render_passes(&scene, vec![batch], [0.; 3], [0., 0., 1.]).is_err());
        }
    }

    #[test]
    fn render_pass_plan_rejects_invalid_material_overrides() {
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]]).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        let batch = RenderBatch {
            mesh,
            material: Some(Material {
                base_color: [1., 1., 1., f32::NAN],
                ..Default::default()
            }),
            mirrored: false,
            instances: vec![],
        };
        assert!(plan_render_passes(&scene, vec![batch], [0.; 3], [0., 0., 1.]).is_err());
    }

    #[test]
    fn unused_transparent_material_does_not_classify_object_as_transparent() {
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(
                vec![
                    Material::default(),
                    Material {
                        base_color: [1., 1., 1., 0.5],
                        ..Default::default()
                    },
                ],
                vec![0],
            )
            .unwrap();
        let asset = MeshAsset::new("Opaque".into(), mesh).unwrap();
        let object = SceneObject {
            id: 1,
            parent: None,
            mesh: Some(asset.id),
            material: None,
            name: "Opaque".into(),
            transform: Transform::default(),
        };
        assert!(!is_transparent_object(&object, Some(&asset)));
    }

    #[test]
    fn water_is_transparent_unless_explicitly_overridden() {
        let asset = MeshAsset::new("Water".into(), gana_core::water_mesh().unwrap()).unwrap();
        let id = asset.id;
        assert_eq!(id, gana_core::water_mesh_id());
        let object = SceneObject {
            id: 1,
            parent: None,
            mesh: Some(id),
            material: Some(Material::default()),
            name: "Water".into(),
            transform: Transform::default(),
        };
        assert!(!is_transparent_object(&object, Some(&asset)));
        assert!(!transparent_range(
            id,
            &asset.mesh,
            Some(0),
            object.material
        ));
        let mut scene = Scene::default();
        scene.add_asset(asset).unwrap();
        let plan = plan_render_passes(
            &scene,
            vec![RenderBatch {
                mesh: id,
                material: object.material,
                mirrored: false,
                instances: vec![RenderInstance {
                    object: 1,
                    world: Affine::default(),
                }],
            }],
            [0.; 3],
            [0., 0., 1.],
        )
        .unwrap();
        assert_eq!(plan.opaque.len(), 1);
        assert!(plan.transparent.is_empty());
        let object = SceneObject {
            material: None,
            ..object
        };
        assert!(is_transparent_object(&object, None));
        assert!(transparent_range(
            id,
            &scene.asset(id).unwrap().mesh,
            Some(0),
            None
        ));
    }

    #[test]
    fn mixed_material_mesh_participates_in_both_passes() {
        let alpha = Material {
            base_color: [1., 1., 1., 0.5],
            ..Default::default()
        };
        let mesh = Mesh::new(
            vec![[0.; 3], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]],
            vec![[0, 1, 2], [0, 2, 3]],
        )
        .unwrap()
        .with_materials(vec![Material::default(), alpha], vec![0, 1])
        .unwrap();
        let mut scene = Scene::default();
        let id = scene
            .add_asset(MeshAsset::new("Mixed".into(), mesh).unwrap())
            .unwrap();
        let batch = || RenderBatch {
            mesh: id,
            material: None,
            mirrored: false,
            instances: vec![
                RenderInstance {
                    object: 1,
                    world: Affine::default(),
                },
                RenderInstance {
                    object: 2,
                    world: Affine::from_transform(&Transform {
                        position: [0., 0., 4.],
                        ..Default::default()
                    }),
                },
            ],
        };
        let plan = plan_render_passes(&scene, vec![batch()], [0.; 3], [0., 0., 1.]).unwrap();
        assert_eq!(plan.opaque[0].instances.len(), 2);
        assert_eq!(
            plan.transparent
                .iter()
                .map(|b| b.instances[0].object)
                .collect::<Vec<_>>(),
            vec![2, 1]
        );
        let mesh = &scene.asset(id).unwrap().mesh;
        assert!(!transparent_range(id, mesh, Some(0), None));
        assert!(transparent_range(id, mesh, Some(1), None));
        assert!(!transparent_range(
            id,
            mesh,
            Some(1),
            Some(Material::default())
        ));
        assert!(draw_range_selected(id, mesh, Some(0), None, None, true));
        assert!(!draw_range_selected(id, mesh, Some(1), None, None, true));
        assert!(draw_range_selected(
            id,
            mesh,
            Some(1),
            Some(Material::default()),
            None,
            true
        ));
        assert!(!draw_range_selected(
            id,
            mesh,
            Some(1),
            Some(alpha),
            None,
            true
        ));
        assert!(draw_range_selected(
            id,
            mesh,
            Some(1),
            None,
            Some(true),
            false
        ));
        assert!(!draw_range_selected(
            id,
            mesh,
            Some(1),
            None,
            Some(false),
            false
        ));
    }

    #[test]
    fn render_pass_plan_preserves_opaque_instances_and_sorts_transparency() {
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]]).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        let instance = |object, z| RenderInstance {
            object,
            world: Affine::from_transform(&Transform {
                position: [0., 0., z],
                ..Default::default()
            }),
        };
        let alpha = Material {
            base_color: [1., 1., 1., 0.5],
            ..Default::default()
        };
        let batches = vec![
            RenderBatch {
                mesh,
                material: None,
                mirrored: false,
                instances: vec![instance(1, 1.), instance(2, 2.)],
            },
            RenderBatch {
                mesh,
                material: Some(alpha),
                mirrored: true,
                instances: vec![instance(4, 3.), instance(3, 3.), instance(5, 8.)],
            },
        ];
        let plan = plan_render_passes(&scene, batches, [0.; 3], [0., 0., 1.]).unwrap();
        assert_eq!(plan.opaque.len(), 1);
        assert_eq!(plan.opaque[0].instances.len(), 2);
        assert_eq!(
            plan.transparent
                .iter()
                .map(|b| b.instances[0].object)
                .collect::<Vec<_>>(),
            vec![5, 3, 4]
        );
        assert!(plan
            .transparent
            .iter()
            .all(|b| b.mirrored && b.instances.len() == 1));
        assert!(plan_render_passes(&scene, vec![], [0.; 3], [0.; 3]).is_err());
        assert!(plan_render_passes(&scene, vec![], [f32::NAN, 0., 0.], [0., 0., 1.]).is_err());
    }

    #[test]
    fn transparent_order_uses_transformed_bounds_and_overrides() {
        let mesh = Mesh::new(vec![[0.; 3], [2., 0., 0.], [0., 2., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(
                vec![Material {
                    base_color: [1., 1., 1., 0.5],
                    ..Default::default()
                }],
                vec![0],
            )
            .unwrap();
        let asset = MeshAsset::new("glass".into(), mesh).unwrap();
        let mut object = SceneObject {
            id: 1,
            parent: None,
            mesh: Some(asset.id),
            material: None,
            name: "glass".into(),
            transform: Transform::default(),
        };
        assert!(is_transparent_object(&object, Some(&asset)));
        object.material = Some(Material::default());
        assert!(!is_transparent_object(&object, Some(&asset)));
        let world = Affine::from_transform(&Transform {
            position: [0., 0., 4.],
            ..Default::default()
        });
        assert_eq!(
            transparent_sort_depth(world, Some(asset.mesh.bounds()), [0.; 3], [0., 0., 1.]),
            4.
        );
        assert_eq!(
            transparent_sort_depth(
                Affine::default(),
                Some(asset.mesh.bounds()),
                [0.; 3],
                [1., 0., 0.]
            ),
            1.
        );
    }
}
