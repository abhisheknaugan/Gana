use gana_core::{Affine, MeshAsset, SceneObject};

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
        std::array::from_fn(|axis| (lo[axis] + hi[axis]) * 0.5)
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
