//! Conservative CPU tests for OpenGL clip-space view frusta.
use gana_core::Affine;

/// Six normalized planes extracted from a column-major OpenGL view-projection
/// matrix. Points on or in front of each plane are inside the frustum.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewFrustum {
    planes: [[f32; 4]; 6],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoundsVisibility {
    Outside,
    Intersecting,
    Inside,
}

impl ViewFrustum {
    /// Classify a world-space AABB for hierarchical traversal. Invalid
    /// arithmetic stays intersecting so it cannot cull a subtree.
    pub(crate) fn classify_world_bounds(&self, bounds: [[f32; 3]; 2]) -> BoundsVisibility {
        if !bounds.iter().flatten().all(|v| v.is_finite())
            || (0..3).any(|i| bounds[0][i] > bounds[1][i])
        {
            return BoundsVisibility::Intersecting;
        }
        let center = std::array::from_fn(|i| (bounds[0][i] + bounds[1][i]) * 0.5);
        let extent: [f32; 3] = std::array::from_fn(|i| (bounds[1][i] - bounds[0][i]) * 0.5);
        let mut inside = true;
        for plane in &self.planes {
            let normal = [plane[0], plane[1], plane[2]];
            let distance = dot(normal, center) + plane[3];
            let radius = dot(normal.map(f32::abs), extent);
            if !distance.is_finite() || !radius.is_finite() {
                return BoundsVisibility::Intersecting;
            }
            if distance + radius < 0. {
                return BoundsVisibility::Outside;
            }
            inside &= distance - radius >= 0.;
        }
        if inside {
            BoundsVisibility::Inside
        } else {
            BoundsVisibility::Intersecting
        }
    }
    /// Test a world-space sphere conservatively. Invalid inputs remain visible.
    pub fn intersects_sphere(&self, center: [f32; 3], radius: f32) -> bool {
        if !center.iter().all(|v| v.is_finite()) || !radius.is_finite() || radius < 0. {
            return true;
        }
        self.planes.iter().all(|plane| {
            let distance = dot([plane[0], plane[1], plane[2]], center) + plane[3];
            !distance.is_finite() || distance + radius >= -0.0001 * (1. + distance.abs() + radius)
        })
    }

    /// Extract the left, right, bottom, top, near and far planes from a
    /// column-major matrix using OpenGL's `-w..w` clip-depth convention.
    pub fn from_view_projection(matrix: [f32; 16]) -> Result<Self, String> {
        if !matrix.iter().all(|value| value.is_finite()) {
            return Err("View-projection matrix contains non-finite values".into());
        }
        let row = |index: usize| {
            [
                matrix[index],
                matrix[4 + index],
                matrix[8 + index],
                matrix[12 + index],
            ]
        };
        let (x, y, z, w) = (row(0), row(1), row(2), row(3));
        let raw = [
            add(w, x),
            sub(w, x),
            add(w, y),
            sub(w, y),
            add(w, z),
            sub(w, z),
        ];
        let mut planes = [[0.; 4]; 6];
        for (plane, source) in planes.iter_mut().zip(raw) {
            let length = source[..3]
                .iter()
                .map(|value| value * value)
                .sum::<f32>()
                .sqrt();
            if length <= 1e-8 && source[3].is_finite() && source[3] > 1e-8 {
                // An infinite-far projection produces a constant positive far plane.
                *plane = [0., 0., 0., 1.];
                continue;
            }
            if !length.is_finite() || length <= 1e-8 {
                return Err("View-projection matrix produced a degenerate frustum plane".into());
            }
            *plane = source.map(|value| value / length);
        }
        Ok(Self { planes })
    }

    /// Test a local-space axis-aligned mesh bound after an arbitrary affine
    /// transform, including rotated non-uniformly scaled parent transforms.
    /// Invalid bounds or transforms are kept visible to avoid false culling.
    pub fn intersects_bounds(&self, bounds: [[f32; 3]; 2], world: Affine) -> bool {
        if !bounds.iter().flatten().all(|value| value.is_finite())
            || (0..3).any(|axis| bounds[0][axis] > bounds[1][axis])
            || !world
                .basis
                .iter()
                .flatten()
                .chain(&world.translation)
                .all(|value| value.is_finite())
        {
            return true;
        }
        let center = std::array::from_fn(|axis| (bounds[0][axis] + bounds[1][axis]) * 0.5);
        let extent =
            std::array::from_fn::<_, 3, _>(|axis| (bounds[1][axis] - bounds[0][axis]) * 0.5);
        let world_center = world.point(center);
        self.planes.iter().all(|plane| {
            let normal = [plane[0], plane[1], plane[2]];
            let radius = (0..3)
                .map(|axis| extent[axis] * dot(normal, world.basis[axis]).abs())
                .sum::<f32>();
            let distance = dot(normal, world_center) + plane[3];
            !distance.is_finite() || !radius.is_finite() || distance + radius >= 0.
        })
    }
}

fn add(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|index| a[index] + b[index])
}

fn sub(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|index| a[index] - b[index])
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RenderBatcher;
    use gana_core::{LodChain, LodLevel, Mesh, MeshAsset, Scene, SceneObject, Transform};

    fn identity_frustum() -> ViewFrustum {
        ViewFrustum::from_view_projection([
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ])
        .unwrap()
    }

    #[test]
    fn sphere_visibility_keeps_intersections_and_invalid_inputs() {
        let frustum = identity_frustum();
        assert!(frustum.intersects_sphere([0., 0., 0.], 0.));
        assert!(frustum.intersects_sphere([1.5, 0., 0.], 0.5));
        assert!(!frustum.intersects_sphere([1.6, 0., 0.], 0.5));
        assert!(frustum.intersects_sphere([f32::NAN, 0., 0.], 1.));
        assert!(frustum.intersects_sphere([2., 0., 0.], -1.));
    }

    #[test]
    fn world_bounds_classification_is_conservative() {
        let frustum = identity_frustum();
        assert_eq!(
            frustum.classify_world_bounds([[-0.5; 3], [0.5; 3]]),
            BoundsVisibility::Inside
        );
        assert_eq!(
            frustum.classify_world_bounds([[0.9, 0., 0.], [1.1, 0.1, 0.1]]),
            BoundsVisibility::Intersecting
        );
        assert_eq!(
            frustum.classify_world_bounds([[1.1, 0., 0.], [1.2, 0.1, 0.1]]),
            BoundsVisibility::Outside
        );
        assert_eq!(
            frustum.classify_world_bounds([[f32::NAN; 3], [1.; 3]]),
            BoundsVisibility::Intersecting
        );
    }

    #[test]
    fn identity_projection_keeps_inside_and_boundary_bounds_only() {
        let frustum = identity_frustum();
        assert!(frustum.intersects_bounds([[-0.2, -0.2, -0.2], [0.2, 0.2, 0.2]], Affine::default()));
        assert!(frustum.intersects_bounds([[0.9, -0.1, -0.1], [1.1, 0.1, 0.1]], Affine::default()));
        assert!(!frustum.intersects_bounds([[1.1, -0.1, -0.1], [1.3, 0.1, 0.1]], Affine::default()));
    }

    #[test]
    fn extracts_clip_planes_from_column_major_projection_translation() {
        let frustum = ViewFrustum::from_view_projection([
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0.5, 0., 0., 1.,
        ])
        .unwrap();
        assert!(
            frustum.intersects_bounds([[-1.4, -0.1, -0.1], [-1.2, 0.1, 0.1]], Affine::default())
        );
        assert!(!frustum.intersects_bounds([[0.6, -0.1, -0.1], [0.8, 0.1, 0.1]], Affine::default()));
    }

    #[test]
    fn transformed_bounds_remain_conservative_under_rotation_and_scale() {
        let frustum = identity_frustum();
        let transform = Affine::from_transform(&Transform {
            position: [0.95, 0., 0.],
            rotation: [0., 0., 45.],
            scale: [2., 0.2, 1.],
        });
        assert!(frustum.intersects_bounds([[-0.5, -0.5, -0.1], [0.5, 0.5, 0.1]], transform));
        let outside = Affine::from_transform(&Transform {
            position: [3., 0., 0.],
            ..Transform::default()
        });
        assert!(!frustum.intersects_bounds([[-0.1, -0.1, -0.1], [0.1, 0.1, 0.1]], outside));
        assert!(frustum.intersects_bounds([[f32::NAN, 0., 0.], [1., 1., 1.]], Affine::default()));
    }

    #[test]
    fn rejects_invalid_projection_matrices() {
        let mut non_finite = [0.; 16];
        non_finite[0] = f32::NAN;
        assert!(ViewFrustum::from_view_projection(non_finite).is_err());
        assert!(ViewFrustum::from_view_projection([0.; 16]).is_err());
    }

    #[test]
    fn accepts_an_infinite_far_plane_without_culling_distant_bounds() {
        let frustum = ViewFrustum::from_view_projection([
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., -1., -1., 0., 0., -2., 0.,
        ])
        .unwrap();
        assert!(frustum.intersects_bounds(
            [[-0.1, -0.1, -1000.1], [0.1, 0.1, -999.9]],
            Affine::default()
        ));
    }

    #[test]
    fn render_batcher_culls_selected_static_mesh_bounds() {
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[-0.1, -0.1, 0.], [0.1, -0.1, 0.], [0., 0.1, 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let mesh_id = scene
            .add_asset(MeshAsset::new("frustum target".into(), mesh).unwrap())
            .unwrap();
        for (id, x) in [(1, 0.), (2, 4.)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(mesh_id),
                material: None,
                name: format!("object {id}"),
                transform: Transform {
                    position: [x, 0., 0.],
                    ..Transform::default()
                },
            });
        }
        let (batches, stats) = RenderBatcher::default()
            .build_in_frustum_with_stats(&scene, [0.; 3], &identity_frustum(), 16)
            .unwrap();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].instances.len(), 1);
        assert_eq!(batches[0].instances[0].object, 1);
        assert_eq!(
            stats,
            crate::FrustumCullStats {
                broadphase_candidates: 1,
                broadphase_rejected: 1,
                tested_objects: 1,
                culled_objects: 0,
                visible_instances: 1,
                draw_batches: 1,
            }
        );
    }

    #[test]
    fn uses_selected_lod_bounds_for_frustum_culling() {
        let mut scene = Scene::default();
        let mesh = |name: &str, half_width: f32| {
            MeshAsset::new(
                name.into(),
                Mesh::new(
                    vec![
                        [-half_width, -0.1, 0.],
                        [half_width, -0.1, 0.],
                        [0., 0.1, 0.],
                    ],
                    vec![[0, 1, 2]],
                )
                .unwrap(),
            )
            .unwrap()
        };
        let base = scene.add_asset(mesh("base", 0.1)).unwrap();
        let low = scene.add_asset(mesh("expanded LOD", 4.)).unwrap();
        scene
            .add_lod_chain(LodChain {
                base,
                levels: vec![LodLevel {
                    mesh: low,
                    min_distance: 1.,
                }],
            })
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(base),
            material: None,
            name: "LOD boundary case".into(),
            transform: Transform {
                position: [3., 0., 0.],
                ..Transform::default()
            },
        });

        let batches = RenderBatcher::default()
            .build_in_frustum(&scene, [0.; 3], &identity_frustum(), 16)
            .unwrap();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].mesh, low);
    }
}
