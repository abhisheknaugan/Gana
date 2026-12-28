use gana_core::{Affine, Scene, SceneObject};
use std::collections::HashMap;

/// Per-instance mesh LOD history shared by runtime renderers.
#[derive(Default)]
pub struct MeshLodSelector {
    frame: u64,
    history: HashMap<u64, (u64, u64, u64)>,
}

impl MeshLodSelector {
    /// Begin a render frame and periodically discard long-unseen instances.
    pub fn begin_frame(&mut self) {
        self.frame = self.frame.saturating_add(1);
        if self.frame.is_multiple_of(120) {
            let frame = self.frame;
            self.history
                .retain(|_, (_, _, seen)| frame.saturating_sub(*seen) < 120);
        }
    }

    pub fn clear(&mut self) {
        self.history.clear();
        self.frame = 0;
    }

    /// Select from the base asset's transformed bounds center in world space.
    pub fn select(
        &mut self,
        scene: &Scene,
        object: &SceneObject,
        world: Affine,
        camera: [f32; 3],
    ) -> Option<u64> {
        let Some(base) = object.mesh else {
            return Some(gana_core::builtin_cube_asset().id);
        };
        // Static scenes without LOD chains need no distance calculation or
        // per-object history. Drop old entries if chains were removed.
        if scene.lod_chains.is_empty() {
            if !self.history.is_empty() {
                self.history.remove(&object.id);
            }
            return Some(base);
        }
        let previous = self
            .history
            .get(&object.id)
            .and_then(|&(old_base, selected, _)| (old_base == base).then_some(selected));
        let selected = Self::mesh_at(scene, base, world, camera, previous);
        self.history.insert(object.id, (base, selected, self.frame));
        Some(selected)
    }

    /// Stateless selection with an optional previous level for hysteresis.
    pub fn mesh_at(
        scene: &Scene,
        base: u64,
        world: Affine,
        camera: [f32; 3],
        previous: Option<u64>,
    ) -> u64 {
        let Some(asset) = scene.asset(base) else {
            return base;
        };
        let [lo, hi] = asset.mesh.bounds();
        let center = world.point(std::array::from_fn(|i| lo[i] * 0.5 + hi[i] * 0.5));
        let distance = (0..3)
            .map(|i| f64::from(center[i]) - f64::from(camera[i]))
            .fold(0f64, f64::hypot) as f32;
        scene.lod_mesh_stable(base, distance, previous)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{LodChain, LodLevel, Mesh, MeshAsset, Transform};

    #[test]
    fn instances_keep_independent_history_and_use_transformed_bounds() {
        let asset = |size| {
            MeshAsset::new(
                "Triangle".into(),
                Mesh::new(
                    vec![[0., 0., 0.], [size, 0., 0.], [0., 1., 0.]],
                    vec![[0, 1, 2]],
                )
                .unwrap(),
            )
            .unwrap()
        };
        let mut scene = Scene::default();
        let base = scene.add_asset(asset(2.)).unwrap();
        let low = scene.add_asset(asset(1.)).unwrap();
        scene
            .add_lod_chain(LodChain {
                base,
                levels: vec![LodLevel {
                    mesh: low,
                    min_distance: 10.,
                }],
            })
            .unwrap();
        let object = |id| SceneObject {
            id,
            parent: None,
            mesh: Some(base),
            material: None,
            name: format!("Object {id}"),
            transform: Transform::default(),
        };
        let a = object(1);
        let b = object(2);
        let world = Affine::from_transform(&Transform {
            position: [20., 0., 0.],
            ..Default::default()
        });
        let mut selector = MeshLodSelector::default();
        selector.begin_frame();
        assert_eq!(selector.select(&scene, &a, world, [0.; 3]), Some(low));
        assert_eq!(
            selector.select(&scene, &b, world, [11.5, 0.5, 0.]),
            Some(base)
        );
        assert_eq!(
            selector.select(&scene, &a, world, [11.5, 0.5, 0.]),
            Some(low)
        );
        assert_eq!(
            selector.select(&scene, &b, world, [11.5, 0.5, 0.]),
            Some(base)
        );
        let chains = std::mem::take(&mut scene.lod_chains);
        assert_eq!(selector.select(&scene, &a, world, [0.; 3]), Some(base));
        scene.lod_chains = chains;
        // A removed chain must not preserve the old low-detail hysteresis.
        assert_eq!(
            selector.select(&scene, &a, world, [11.5, 0.5, 0.]),
            Some(base)
        );
        for _ in 0..240 {
            selector.begin_frame();
        }
        assert!(selector.history.is_empty());
        assert_eq!(
            selector.select(&scene, &a, world, [f32::NAN; 3]),
            Some(base)
        );
    }
}
