use crate::{RenderBatch, RenderInstance};
use gana_core::{Affine, MeshAsset, Scene, SceneObject};

/// CPU draw ordering. The caller must configure and restore blend and depth state
/// for each pass. Meshes with mixed alpha slots go into the transparent pass.
#[derive(Debug, Default)]
pub struct RenderPassPlan {
    pub opaque: Vec<RenderBatch>,
    pub transparent: Vec<RenderBatch>,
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
    for batch in batches {
        let asset = scene
            .asset(batch.mesh)
            .ok_or("Missing render ordering mesh")?;
        let blended = batch.material.map_or_else(
            || {
                batch.mesh == gana_core::water_mesh_id()
                    || asset.mesh.materials().iter().any(|m| m.base_color[3] < 1.)
            },
            |material| material.base_color[3] < 1.,
        );
        if !blended {
            opaque.push(batch);
            continue;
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
    asset.is_some_and(|a| a.mesh.materials().iter().any(|m| m.base_color[3] < 1.))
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
