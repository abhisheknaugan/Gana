//! Cached world-space broadphase for runtime static mesh visibility.
use gana_core::{Affine, LodChain, Scene};
use std::{collections::HashMap, sync::Arc};

type Bounds = [[f32; 3]; 2];
const LEAF_SIZE: usize = 8;

fn union(a: Bounds, b: Bounds) -> Bounds {
    [
        std::array::from_fn(|axis| a[0][axis].min(b[0][axis])),
        std::array::from_fn(|axis| a[1][axis].max(b[1][axis])),
    ]
}

fn surface_area(bounds: Bounds) -> f64 {
    let d: [f64; 3] =
        std::array::from_fn(|i| (f64::from(bounds[1][i]) - f64::from(bounds[0][i])).max(0.));
    2. * (d[0] * d[1] + d[1] * d[2] + d[2] * d[0])
}

fn node_cost(node: &Node) -> f64 {
    let weight = if node.children.is_some() {
        1
    } else {
        node.range.len()
    };
    surface_area(node.bounds) * weight as f64
}

fn world_bounds(local: Bounds, world: Affine) -> Option<Bounds> {
    let mut result = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
    for corner in 0..8 {
        let point = world.point(std::array::from_fn(|axis| {
            local[(corner >> axis) & 1][axis]
        }));
        if !point.iter().all(|value| value.is_finite()) {
            return None;
        }
        for (axis, value) in point.into_iter().enumerate() {
            result[0][axis] = result[0][axis].min(value);
            result[1][axis] = result[1][axis].max(value);
        }
    }
    for axis in 0..3 {
        let pad = 0.00001 * (1. + result[0][axis].abs().max(result[1][axis].abs()));
        result[0][axis] -= pad;
        result[1][axis] += pad;
    }
    result
        .iter()
        .flatten()
        .all(|value| value.is_finite())
        .then_some(result)
}

struct Node {
    bounds: Bounds,
    children: Option<(usize, usize)>,
    parent: Option<usize>,
    range: std::ops::Range<usize>,
}

struct Tree {
    nodes: Vec<Node>,
    entries: Vec<(usize, Bounds)>,
    local_bounds: Vec<Option<Bounds>>,
    entry_positions: Vec<usize>,
    entry_leaves: Vec<usize>,
    dirty_marks: Vec<u32>,
    generation: u32,
    dirty_nodes: Vec<usize>,
    cost: f64,
    build_quality: f64,
}

impl Tree {
    fn build(scene: &Scene, transforms: &[Affine]) -> Option<Self> {
        if scene.objects.len() != transforms.len() {
            return None;
        }
        let mut assets: HashMap<_, _> = scene
            .assets
            .iter()
            .map(|asset| (asset.id, asset.mesh.bounds()))
            .collect();
        for chain in &scene.lod_chains {
            let mut bounds = *assets.get(&chain.base)?;
            for level in &chain.levels {
                bounds = union(bounds, *assets.get(&level.mesh)?);
            }
            assets.insert(chain.base, bounds);
        }
        let terrain_meshes: std::collections::HashSet<_> =
            scene.terrains.iter().map(|terrain| terrain.mesh).collect();
        let mut entries = Vec::new();
        let mut local_bounds = vec![None; scene.objects.len()];
        for (index, (object, &world)) in scene.objects.iter().zip(transforms).enumerate() {
            if object
                .mesh
                .is_some_and(|mesh| terrain_meshes.contains(&mesh))
            {
                continue;
            }
            let local = match object.mesh {
                Some(mesh) => *assets.get(&mesh)?,
                None => gana_core::builtin_cube_asset().mesh.bounds(),
            };
            entries.push((index, world_bounds(local, world)?));
            local_bounds[index] = Some(local);
        }
        let mut tree = Self {
            nodes: Vec::new(),
            entries,
            local_bounds,
            entry_positions: vec![usize::MAX; transforms.len()],
            entry_leaves: vec![usize::MAX; transforms.len()],
            dirty_marks: Vec::new(),
            generation: 0,
            dirty_nodes: Vec::new(),
            cost: 0.,
            build_quality: 0.,
        };
        if !tree.entries.is_empty() {
            tree.split(0, tree.entries.len());
            tree.dirty_marks.resize(tree.nodes.len(), 0);
            tree.cost = tree.nodes.iter().map(node_cost).sum();
            tree.build_quality = tree.quality();
            for (position, &(object, _)) in tree.entries.iter().enumerate() {
                tree.entry_positions[object] = position;
            }
            for (node, leaf) in tree
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, node)| node.children.is_none())
            {
                for &(object, _) in &tree.entries[leaf.range.clone()] {
                    tree.entry_leaves[object] = node;
                }
            }
        }
        Some(tree)
    }

    fn quality(&self) -> f64 {
        self.nodes.first().map_or(0., |root| {
            self.cost / surface_area(root.bounds).max(f64::MIN_POSITIVE)
        })
    }

    fn split(&mut self, start: usize, end: usize) -> usize {
        let bounds = self.entries[start + 1..end]
            .iter()
            .fold(self.entries[start].1, |bounds, entry| {
                union(bounds, entry.1)
            });
        let node = self.nodes.len();
        self.nodes.push(Node {
            bounds,
            children: None,
            parent: None,
            range: start..end,
        });
        if end - start > LEAF_SIZE {
            let axis = (0..3)
                .max_by(|&a, &b| {
                    (bounds[1][a] - bounds[0][a]).total_cmp(&(bounds[1][b] - bounds[0][b]))
                })
                .unwrap();
            self.entries[start..end].sort_unstable_by(|a, b| {
                let center =
                    |entry: &(usize, Bounds)| entry.1[0][axis] * 0.5 + entry.1[1][axis] * 0.5;
                center(a).total_cmp(&center(b)).then(a.0.cmp(&b.0))
            });
            let middle = start + (end - start) / 2;
            let left = self.split(start, middle);
            let right = self.split(middle, end);
            self.nodes[node].children = Some((left, right));
            self.nodes[left].parent = Some(node);
            self.nodes[right].parent = Some(node);
        }
        node
    }

    fn refit(&mut self, transforms: &[Affine], changed: &[usize]) -> Option<()> {
        let updates: Option<Vec<_>> = changed
            .iter()
            .filter_map(|&index| (self.entry_positions[index] != usize::MAX).then_some(index))
            .map(|index| {
                let local = self.local_bounds[index]?;
                Some((index, world_bounds(local, transforms[index])?))
            })
            .collect();
        let updates = updates?;
        // Dense changes touch most of the tree. Refit in reverse allocation
        // order to avoid marking and sorting every ancestor.
        if updates.len() > self.entries.len() / 4 {
            for (index, bounds) in updates {
                self.entries[self.entry_positions[index]].1 = bounds;
            }
            for index in (0..self.nodes.len()).rev() {
                self.update_node(index);
            }
            self.cost = self.nodes.iter().map(node_cost).sum();
            return Some(());
        }
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.dirty_marks.fill(0);
            self.generation = 1;
        }
        self.dirty_nodes.clear();
        for (index, bounds) in updates {
            self.entries[self.entry_positions[index]].1 = bounds;
            let mut node = Some(self.entry_leaves[index]);
            while let Some(current) = node {
                if self.dirty_marks[current] == self.generation {
                    break;
                }
                self.dirty_marks[current] = self.generation;
                self.dirty_nodes.push(current);
                node = self.nodes[current].parent;
            }
        }
        self.dirty_nodes.sort_unstable_by(|a, b| b.cmp(a));
        for i in 0..self.dirty_nodes.len() {
            let index = self.dirty_nodes[i];
            self.cost -= node_cost(&self.nodes[index]);
            self.update_node(index);
            self.cost += node_cost(&self.nodes[index]);
        }
        Some(())
    }

    fn update_node(&mut self, index: usize) {
        self.nodes[index].bounds = if let Some((left, right)) = self.nodes[index].children {
            union(self.nodes[left].bounds, self.nodes[right].bounds)
        } else {
            let range = self.nodes[index].range.clone();
            self.entries[range.start + 1..range.end]
                .iter()
                .fold(self.entries[range.start].1, |bounds, entry| {
                    union(bounds, entry.1)
                })
        };
    }

    fn query(&self, frustum: &crate::ViewFrustum) -> Vec<usize> {
        let mut result = Vec::new();
        if self.nodes.is_empty() {
            return result;
        }
        let mut stack = vec![0];
        while let Some(index) = stack.pop() {
            let node = &self.nodes[index];
            match frustum.classify_world_bounds(node.bounds) {
                crate::view_frustum::BoundsVisibility::Outside => continue,
                crate::view_frustum::BoundsVisibility::Inside => {
                    result.extend(self.entries[node.range.clone()].iter().map(|entry| entry.0));
                    continue;
                }
                crate::view_frustum::BoundsVisibility::Intersecting => {}
            }
            if let Some((left, right)) = node.children {
                stack.push(right);
                stack.push(left);
            } else {
                result.extend(self.entries[node.range.clone()].iter().filter_map(
                    |&(object, bounds)| {
                        frustum
                            .intersects_bounds(bounds, Affine::default())
                            .then_some(object)
                    },
                ));
            }
        }
        result.sort_unstable();
        result
    }
}

#[derive(Default)]
pub(crate) struct RuntimeVisibility {
    objects: Vec<(Option<u64>, Affine)>,
    chains: Vec<LodChain>,
    asset_bounds: Vec<(u64, Bounds)>,
    terrain_meshes: Vec<u64>,
    tree: Option<Tree>,
    indexed_objects: usize,
    refits: u32,
    query: Option<(crate::ViewFrustum, Arc<[usize]>)>,
    resolved_transforms: Option<Arc<[Affine]>>,
}

impl RuntimeVisibility {
    /// Reuse the immutable world snapshot to avoid rescanning unchanged poses.
    /// Mesh bindings and bounds are still checked independently.
    pub(crate) fn candidates_resolved(
        &mut self,
        scene: &Scene,
        transforms: &Arc<[Affine]>,
        frustum: &crate::ViewFrustum,
    ) -> (Arc<[usize]>, usize) {
        let unchanged = self
            .resolved_transforms
            .as_ref()
            .is_some_and(|previous| Arc::ptr_eq(previous, transforms));
        let result = self.candidates_inner(scene, transforms, frustum, unchanged);
        self.resolved_transforms = Some(Arc::clone(transforms));
        result
    }

    #[cfg(test)]
    pub(crate) fn candidates(
        &mut self,
        scene: &Scene,
        transforms: &[Affine],
        frustum: &crate::ViewFrustum,
    ) -> (Arc<[usize]>, usize) {
        self.resolved_transforms = None;
        self.candidates_inner(scene, transforms, frustum, false)
    }

    fn candidates_inner(
        &mut self,
        scene: &Scene,
        transforms: &[Affine],
        frustum: &crate::ViewFrustum,
        unchanged: bool,
    ) -> (Arc<[usize]>, usize) {
        let same_layout = self.tree.is_some()
            && self.objects.len() == scene.objects.len()
            && transforms.len() == scene.objects.len()
            && self.chains == scene.lod_chains
            && self.terrain_meshes.len() == scene.terrains.len()
            && self
                .terrain_meshes
                .iter()
                .zip(&scene.terrains)
                .all(|(&mesh, terrain)| mesh == terrain.mesh)
            && self.asset_bounds.len() == scene.assets.len()
            && self
                .asset_bounds
                .iter()
                .zip(&scene.assets)
                .all(|(&(id, bounds), asset)| id == asset.id && bounds == asset.mesh.bounds())
            && self
                .objects
                .iter()
                .zip(&scene.objects)
                .all(|(old, object)| old.0 == object.mesh);
        let mut refitted = false;
        let mut tree_changed = false;
        if same_layout && unchanged {
            refitted = true;
        } else if same_layout {
            let changed: Vec<_> = self
                .objects
                .iter()
                .zip(transforms)
                .enumerate()
                .filter_map(|(index, (old, world))| (old.1 != *world).then_some(index))
                .collect();
            if changed.is_empty() {
                refitted = true;
            } else if self
                .tree
                .as_mut()
                .and_then(|tree| tree.refit(transforms, &changed))
                .is_some()
                && self
                    .tree
                    .as_ref()
                    .is_some_and(|tree| tree.quality() <= tree.build_quality * 1.5)
            {
                for index in changed {
                    self.objects[index].1 = transforms[index];
                }
                self.refits = self.refits.saturating_add(1);
                refitted = true;
                tree_changed = true;
            }
        }
        if !refitted {
            self.tree = Tree::build(scene, transforms);
            self.indexed_objects = self.fallback_candidates(scene).len();
            self.refits = 0;
            self.objects = scene
                .objects
                .iter()
                .zip(transforms)
                .map(|(object, &world)| (object.mesh, world))
                .collect();
            self.chains = scene.lod_chains.clone();
            self.asset_bounds = scene
                .assets
                .iter()
                .map(|asset| (asset.id, asset.mesh.bounds()))
                .collect();
            self.terrain_meshes = scene.terrains.iter().map(|terrain| terrain.mesh).collect();
        }
        if !refitted || tree_changed {
            self.query = None;
        }
        if let Some((previous, candidates)) = &self.query {
            if previous == frustum {
                return (Arc::clone(candidates), self.indexed_objects);
            }
        }
        let candidates: Arc<[usize]> = self
            .tree
            .as_ref()
            .map_or_else(
                || self.fallback_candidates(scene),
                |tree| tree.query(frustum),
            )
            .into();
        self.query = Some((*frustum, Arc::clone(&candidates)));
        (candidates, self.indexed_objects)
    }

    fn fallback_candidates(&self, scene: &Scene) -> Vec<usize> {
        let terrain_meshes: std::collections::HashSet<_> =
            scene.terrains.iter().map(|terrain| terrain.mesh).collect();
        scene
            .objects
            .iter()
            .enumerate()
            .filter_map(|(index, object)| {
                object
                    .mesh
                    .is_none_or(|mesh| !terrain_meshes.contains(&mesh))
                    .then_some(index)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{HeightField, Mesh, MeshAsset, SceneObject, TerrainAsset, Transform};

    fn frustum() -> crate::ViewFrustum {
        crate::ViewFrustum::from_view_projection([
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ])
        .unwrap()
    }

    fn triangle(center: f32, half_extent: f32) -> Mesh {
        Mesh::new(
            vec![
                [center - half_extent, -half_extent, 0.],
                [center + half_extent, -half_extent, 0.],
                [center, half_extent, 0.],
            ],
            vec![[0, 1, 2]],
        )
        .unwrap()
    }

    #[test]
    fn resolved_snapshots_reuse_queries_but_recheck_mesh_bindings() {
        let mut scene = Scene::default();
        let small = scene
            .add_asset(MeshAsset::new("small".into(), triangle(0., 0.1)).unwrap())
            .unwrap();
        let offset = scene
            .add_asset(MeshAsset::new("offset".into(), triangle(4., 0.1)).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(small),
            material: None,
            name: "object".into(),
            transform: Transform::default(),
        });
        let mut transforms = gana_core::WorldTransformCache::default();
        let mut visibility = RuntimeVisibility::default();
        let view = frustum();
        let world = transforms.resolve(&scene).unwrap();
        let (first, _) = visibility.candidates_resolved(&scene, &world, &view);
        let (cached, _) = visibility.candidates_resolved(&scene, &world, &view);
        assert!(Arc::ptr_eq(&first, &cached));
        assert_eq!(first.as_ref(), &[0]);
        scene.objects[0].mesh = Some(offset);
        let same_world = transforms.resolve(&scene).unwrap();
        assert!(Arc::ptr_eq(&world, &same_world));
        assert!(visibility
            .candidates_resolved(&scene, &same_world, &view)
            .0
            .is_empty());
        scene.objects[0].transform.position[0] = -4.;
        let moved = transforms.resolve(&scene).unwrap();
        assert!(!Arc::ptr_eq(&same_world, &moved));
        assert_eq!(
            visibility
                .candidates_resolved(&scene, &moved, &view)
                .0
                .as_ref(),
            &[0]
        );
    }

    #[test]
    fn implicit_cubes_are_indexed_and_refitted() {
        let mut scene = Scene::default();
        for (id, x) in [(1, 0.), (2, 4.)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: id.to_string(),
                transform: Transform {
                    position: [x, 0., 0.],
                    ..Default::default()
                },
            });
        }
        let mut visibility = RuntimeVisibility::default();
        let view = frustum();
        let (first, count) =
            visibility.candidates(&scene, &scene.world_transforms().unwrap(), &view);
        assert_eq!((first.as_ref(), count), (&[0][..], 2));
        scene.objects[1].transform.position[0] = 0.5;
        let (moved, _) = visibility.candidates(&scene, &scene.world_transforms().unwrap(), &view);
        assert_eq!(moved.as_ref(), &[0, 1]);
        let batches = crate::RenderBatcher::default()
            .build_in_frustum(&scene, [0.; 3], &view, 8)
            .unwrap();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].mesh, gana_core::builtin_cube_asset().id);
        assert_eq!(batches[0].instances.len(), 2);
    }

    #[test]
    fn cached_tree_refits_sparse_moves_and_reuses_stationary_candidates() {
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("mesh".into(), triangle(0., 0.1)).unwrap())
            .unwrap();
        for (id, x) in [(1, 0.), (2, 4.)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: format!("object {id}"),
                transform: Transform {
                    position: [x, 0., 0.],
                    ..Transform::default()
                },
            });
        }
        let view = frustum();
        let mut visibility = RuntimeVisibility::default();
        let world = scene.world_transforms().unwrap();
        let (first, count) = visibility.candidates(&scene, &world, &view);
        assert_eq!((first.as_ref(), count), (&[0][..], 2));
        let (stationary, _) = visibility.candidates(&scene, &world, &view);
        assert!(Arc::ptr_eq(&first, &stationary));

        scene.objects[1].transform.position[0] = 0.5;
        let moved = scene.world_transforms().unwrap();
        assert_eq!(
            visibility.candidates(&scene, &moved, &view),
            (Arc::from([0, 1]), 2)
        );
        assert_eq!(visibility.refits, 1);
    }

    #[test]
    fn dense_motion_refits_until_spatial_quality_degrades() {
        let mut scene = Scene::default();
        for i in 0..128 {
            scene.objects.push(SceneObject {
                id: i + 1,
                parent: None,
                mesh: None,
                material: None,
                name: i.to_string(),
                transform: Transform {
                    position: [i as f32 * 3., 0., 0.],
                    ..Default::default()
                },
            });
        }
        let mut visibility = RuntimeVisibility::default();
        let view = frustum();
        visibility.candidates(&scene, &scene.world_transforms().unwrap(), &view);
        for _ in 0..100 {
            for object in &mut scene.objects {
                object.transform.position[1] += 0.01;
            }
            visibility.candidates(&scene, &scene.world_transforms().unwrap(), &view);
        }
        assert_eq!(visibility.refits, 100);
        for (i, object) in scene.objects.iter_mut().enumerate() {
            if i % 2 == 1 {
                object.transform.position[0] = (127 - i) as f32 * 3.;
            }
        }
        let world = scene.world_transforms().unwrap();
        let (actual, _) = visibility.candidates(&scene, &world, &view);
        let rebuilt = Tree::build(&scene, &world).unwrap().query(&view);
        assert_eq!(actual.as_ref(), rebuilt);
        assert_eq!(visibility.refits, 0);
    }

    #[test]
    fn replacing_mesh_bounds_rebuilds_cached_candidates_for_same_asset_id() {
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("mesh".into(), triangle(4., 0.1)).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "object".into(),
            transform: Transform::default(),
        });
        let view = frustum();
        let mut visibility = RuntimeVisibility::default();
        let world = scene.world_transforms().unwrap();
        assert_eq!(
            visibility.candidates(&scene, &world, &view),
            (Arc::from([]), 1)
        );

        scene.assets[0].mesh = std::sync::Arc::new(triangle(0., 0.1));
        let world = scene.world_transforms().unwrap();
        assert_eq!(
            visibility.candidates(&scene, &world, &view),
            (Arc::from([0]), 1)
        );
    }

    #[test]
    fn terrain_membership_changes_invalidate_the_static_mesh_index() {
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("mesh".into(), triangle(0., 0.1)).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "object".into(),
            transform: Transform::default(),
        });
        let view = frustum();
        let world = scene.world_transforms().unwrap();
        let mut visibility = RuntimeVisibility::default();
        assert_eq!(
            visibility.candidates(&scene, &world, &view),
            (Arc::from([0]), 1)
        );
        scene.terrains.push(TerrainAsset {
            mesh,
            field: HeightField::new(2, 2, 1., vec![0.; 4]).unwrap(),
        });
        assert_eq!(
            visibility.candidates(&scene, &world, &view),
            (Arc::from([]), 0)
        );
        scene.terrains.clear();
        assert_eq!(
            visibility.candidates(&scene, &world, &view),
            (Arc::from([0]), 1)
        );
    }

    #[test]
    fn hierarchy_candidates_match_conservative_object_bounds_on_grid() {
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("mesh".into(), triangle(0., 0.05)).unwrap())
            .unwrap();
        for y in -12..=12 {
            for x in -12..=12 {
                let id = (y + 12) * 25 + (x + 12) + 1;
                scene.objects.push(SceneObject {
                    id: id as u64,
                    parent: None,
                    mesh: Some(mesh),
                    material: None,
                    name: format!("object {id}"),
                    transform: Transform {
                        position: [x as f32 * 0.2, y as f32 * 0.2, 0.],
                        ..Transform::default()
                    },
                });
            }
        }
        let view = frustum();
        let world = scene.world_transforms().unwrap();
        let actual = RuntimeVisibility::default()
            .candidates(&scene, &world, &view)
            .0;
        let expected: Vec<_> = scene
            .objects
            .iter()
            .zip(world)
            .enumerate()
            .filter_map(|(index, (_, transform))| {
                view.intersects_bounds(scene.asset(mesh).unwrap().mesh.bounds(), transform)
                    .then_some(index)
            })
            .collect();
        assert_eq!(actual.as_ref(), expected);
    }
}
