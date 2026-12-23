//! Cached world-space bounds hierarchy for the editor viewport.
use crate::math::Frustum;
use gana_core::{Affine, LodChain, Scene};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

type Bounds = [[f32; 3]; 2];
const CUBE: Bounds = [[-0.5; 3], [0.5; 3]];
const LEAF_SIZE: usize = 8;

fn union(a: Bounds, b: Bounds) -> Bounds {
    [
        std::array::from_fn(|i| a[0][i].min(b[0][i])),
        std::array::from_fn(|i| a[1][i].max(b[1][i])),
    ]
}

fn world_bounds(local: Bounds, world: Affine) -> Option<Bounds> {
    let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
    for corner in 0..8 {
        let p = world.point(std::array::from_fn(|i| local[(corner >> i) & 1][i]));
        if !p.iter().all(|v| v.is_finite()) {
            return None;
        }
        for (i, value) in p.into_iter().enumerate() {
            bounds[0][i] = bounds[0][i].min(value);
            bounds[1][i] = bounds[1][i].max(value);
        }
    }
    // Allow for rounding when transformed geometry is tested against the box.
    for i in 0..3 {
        let pad = 0.00001 * (1. + bounds[0][i].abs().max(bounds[1][i].abs()));
        bounds[0][i] -= pad;
        bounds[1][i] += pad;
    }
    bounds
        .iter()
        .flatten()
        .all(|v| v.is_finite())
        .then_some(bounds)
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
    local_bounds: Vec<Bounds>,
    entry_positions: Vec<usize>,
    entry_leaves: Vec<usize>,
    dirty_marks: Vec<u32>,
    generation: u32,
    dirty_nodes: Vec<usize>,
}

impl Tree {
    fn build(scene: &Scene, transforms: &[Affine]) -> Option<Self> {
        if scene.objects.len() != transforms.len() {
            return None;
        }
        let mut assets: HashMap<_, _> = scene
            .assets
            .iter()
            .map(|a| (a.id, a.mesh.bounds()))
            .collect();
        for chain in &scene.lod_chains {
            let mut bounds = *assets.get(&chain.base)?;
            for level in &chain.levels {
                bounds = union(bounds, *assets.get(&level.mesh)?);
            }
            assets.insert(chain.base, bounds);
        }
        let mut entries = Vec::with_capacity(transforms.len());
        let mut local_bounds = Vec::with_capacity(transforms.len());
        for (i, (object, &world)) in scene.objects.iter().zip(transforms).enumerate() {
            let local = match object.mesh {
                Some(id) => *assets.get(&id)?,
                None => CUBE,
            };
            entries.push((i, world_bounds(local, world)?));
            local_bounds.push(local);
        }
        let mut tree = Self {
            nodes: Vec::new(),
            entries,
            local_bounds,
            entry_positions: vec![0; transforms.len()],
            entry_leaves: vec![0; transforms.len()],
            dirty_marks: Vec::new(),
            generation: 0,
            dirty_nodes: Vec::new(),
        };
        if !tree.entries.is_empty() {
            tree.split(0, tree.entries.len());
            tree.dirty_marks.resize(tree.nodes.len(), 0);
            for (position, &(object, _)) in tree.entries.iter().enumerate() {
                tree.entry_positions[object] = position;
            }
            for (node, entry) in tree
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| n.children.is_none())
            {
                for &(object, _) in &tree.entries[entry.range.clone()] {
                    tree.entry_leaves[object] = node;
                }
            }
        }
        Some(tree)
    }

    fn split(&mut self, start: usize, end: usize) -> usize {
        let bounds = self.entries[start + 1..end]
            .iter()
            .fold(self.entries[start].1, |b, e| union(b, e.1));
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
                let center = |e: &(usize, Bounds)| e.1[0][axis] * 0.5 + e.1[1][axis] * 0.5;
                center(a).total_cmp(&center(b)).then(a.0.cmp(&b.0))
            });
            let mid = start + (end - start) / 2;
            let left = self.split(start, mid);
            let right = self.split(mid, end);
            self.nodes[node].children = Some((left, right));
            self.nodes[left].parent = Some(node);
            self.nodes[right].parent = Some(node);
        }
        node
    }

    /// Update moved objects and their ancestors without rebuilding the split layout.
    fn refit(&mut self, transforms: &[Affine], changed: &[usize]) -> Option<()> {
        let bounds: Option<Vec<_>> = changed
            .iter()
            .map(|&i| Some((i, world_bounds(self.local_bounds[i], transforms[i])?)))
            .collect();
        let bounds = bounds?;
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.dirty_marks.fill(0);
            self.generation = 1;
        }
        self.dirty_nodes.clear();
        for (i, bounds) in bounds {
            self.entries[self.entry_positions[i]].1 = bounds;
            let mut node = Some(self.entry_leaves[i]);
            while let Some(n) = node {
                if self.dirty_marks[n] == self.generation {
                    break;
                }
                self.dirty_marks[n] = self.generation;
                self.dirty_nodes.push(n);
                node = self.nodes[n].parent;
            }
        }
        // Children are allocated after parents, so descending indices refit bottom-up.
        self.dirty_nodes.sort_unstable_by(|a, b| b.cmp(a));
        for &i in &self.dirty_nodes {
            self.nodes[i].bounds = if let Some((left, right)) = self.nodes[i].children {
                union(self.nodes[left].bounds, self.nodes[right].bounds)
            } else {
                let range = self.nodes[i].range.clone();
                self.entries[range.start + 1..range.end]
                    .iter()
                    .fold(self.entries[range.start].1, |b, e| union(b, e.1))
            };
        }
        Some(())
    }

    fn query(&self, frustum: &Frustum) -> Vec<usize> {
        let mut result = Vec::new();
        if self.nodes.is_empty() {
            return result;
        }
        let mut stack = vec![0];
        while let Some(i) = stack.pop() {
            let node = &self.nodes[i];
            if !frustum.intersects(node.bounds, Affine::default()) {
                continue;
            }
            if let Some((left, right)) = node.children {
                stack.push(right);
                stack.push(left);
            } else {
                result.extend(self.entries[node.range.clone()].iter().map(|e| e.0));
            }
        }
        result.sort_unstable();
        result
    }
}

#[derive(Default)]
struct Cache {
    objects: Vec<(Option<u64>, Affine)>,
    chains: Vec<LodChain>,
    asset_bounds: Vec<(u64, Bounds)>,
    tree: Option<Tree>,
    refits: u32,
    query: Option<(Frustum, Rc<[usize]>)>,
}

impl Cache {
    fn candidates(
        &mut self,
        scene: &Scene,
        transforms: &[Affine],
        frustum: &Frustum,
    ) -> Rc<[usize]> {
        let same_layout = self.tree.is_some()
            && self.objects.len() == scene.objects.len()
            && transforms.len() == scene.objects.len()
            && self.chains == scene.lod_chains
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
        if same_layout {
            let changed: Vec<_> = self
                .objects
                .iter()
                .zip(transforms)
                .enumerate()
                .filter_map(|(i, (old, world))| (old.1 != *world).then_some(i))
                .collect();
            if changed.is_empty() {
                refitted = true;
            } else if self.refits < 64
                && changed.len() <= (transforms.len() / 8).max(32)
                && self
                    .tree
                    .as_mut()
                    .and_then(|tree| tree.refit(transforms, &changed))
                    .is_some()
            {
                for i in changed {
                    self.objects[i].1 = transforms[i];
                }
                self.refits += 1;
                refitted = true;
                tree_changed = true;
            }
        }
        if !refitted {
            self.tree = Tree::build(scene, transforms);
            self.refits = 0;
            self.objects = scene
                .objects
                .iter()
                .zip(transforms)
                .map(|(o, &w)| (o.mesh, w))
                .collect();
            self.chains = scene.lod_chains.clone();
            self.asset_bounds = scene
                .assets
                .iter()
                .map(|a| (a.id, a.mesh.bounds()))
                .collect();
        }
        if !refitted || tree_changed {
            self.query = None;
        }
        if let Some((previous, candidates)) = &self.query {
            if previous == frustum {
                return candidates.clone();
            }
        }
        let candidates: Rc<[usize]> = self
            .tree
            .as_ref()
            .map_or_else(
                || (0..transforms.len()).collect(),
                |tree| tree.query(frustum),
            )
            .into();
        self.query = Some((*frustum, candidates.clone()));
        candidates
    }
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

pub fn candidates(scene: &Scene, transforms: &[Affine], frustum: &Frustum) -> Rc<[usize]> {
    CACHE.with(|cache| cache.borrow_mut().candidates(scene, transforms, frustum))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{Camera, V3};
    use gana_core::{LodLevel, Mesh, MeshAsset, SceneObject, Transform};

    fn scene(count: usize) -> (Scene, Vec<Affine>) {
        let mut scene = Scene::default();
        let mut transforms = Vec::new();
        for i in 0..count {
            let transform = Transform {
                position: [(i % 100) as f32 - 50., 0., (i / 100) as f32 - 50.],
                rotation: [0., (i % 360) as f32, 0.],
                ..Transform::default()
            };
            transforms.push(Affine::from_transform(&transform));
            scene.objects.push(SceneObject {
                id: i as u64 + 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Cube".into(),
                transform,
            });
        }
        (scene, transforms)
    }

    #[test]
    fn hierarchy_keeps_all_visible_objects_and_invalidates_on_move() {
        let (scene, mut worlds) = scene(2000);
        let frustum = Frustum::new(
            Camera {
                position: V3::default(),
                yaw: 0.,
                pitch: 0.,
                roll: 0.,
                vertical_fov: 45.,
            },
            1.,
        );
        let mut cache = Cache::default();
        let check = |cache: &mut Cache, worlds: &[Affine]| {
            let candidates = cache.candidates(&scene, worlds, &frustum);
            assert!(candidates.windows(2).all(|w| w[0] < w[1]));
            for (i, &world) in worlds.iter().enumerate() {
                if frustum.intersects(CUBE, world) {
                    assert!(candidates.binary_search(&i).is_ok(), "missing {i}");
                }
            }
            candidates
        };
        let before = check(&mut cache, &worlds);
        assert!(before.len() < worlds.len());
        let address = cache.tree.as_ref().unwrap().nodes.as_ptr();
        check(&mut cache, &worlds);
        assert_eq!(address, cache.tree.as_ref().unwrap().nodes.as_ptr());
        worlds[0].translation = [0., 0., 5.];
        assert!(check(&mut cache, &worlds).contains(&0));
        assert_eq!(cache.refits, 1);
        assert_eq!(address, cache.tree.as_ref().unwrap().nodes.as_ptr());
        worlds[0].translation = [1000., 0., 5.];
        check(&mut cache, &worlds);
        assert_eq!(cache.refits, 2);
        for i in 0..63 {
            worlds[0].translation[0] += i as f32 + 1.;
            check(&mut cache, &worlds);
        }
        assert_eq!(cache.refits, 0);
    }

    #[test]
    fn sparse_refit_visits_only_ancestors_and_handles_generation_wrap() {
        let (scene, mut worlds) = scene(2000);
        let mut tree = Tree::build(&scene, &worlds).unwrap();
        tree.generation = u32::MAX;
        worlds[7].translation = [1000., 0., 5.];
        tree.refit(&worlds, &[7]).unwrap();
        assert_eq!(tree.generation, 1);
        assert!(tree.dirty_nodes.len() < 32);
        let rebuilt = Tree::build(&scene, &worlds).unwrap();
        assert_eq!(tree.nodes[0].bounds, rebuilt.nodes[0].bounds);
        let previous = tree.nodes[0].bounds;
        worlds[8].translation[0] = f32::INFINITY;
        assert!(tree.refit(&worlds, &[7, 8]).is_none());
        assert_eq!(tree.nodes[0].bounds, previous);
    }

    #[test]
    fn query_cache_invalidates_on_camera_motion_refit_and_layout_changes() {
        let (mut scene, mut worlds) = scene(2000);
        let camera = Camera::default();
        let first = Frustum::new(camera, 1.);
        let second = Frustum::new(
            Camera {
                position: V3(1000., 0., 0.),
                yaw: 0.,
                pitch: 0.,
                roll: 0.,
                ..camera
            },
            1.,
        );
        let mut cache = Cache::default();
        let initial = cache.candidates(&scene, &worlds, &first);
        assert!(Rc::ptr_eq(
            &initial,
            &cache.candidates(&scene, &worlds, &first)
        ));
        let moved_camera = cache.candidates(&scene, &worlds, &second);
        assert_ne!(initial, moved_camera);
        worlds[0].translation = [1000., 0., 5.];
        let refitted = cache.candidates(&scene, &worlds, &second);
        assert!(refitted.contains(&0));
        assert_eq!(
            refitted.as_ref(),
            cache.tree.as_ref().unwrap().query(&second).as_slice()
        );
        scene.objects[0].mesh = Some(999);
        assert_eq!(
            cache.candidates(&scene, &worlds, &second).len(),
            worlds.len()
        );
    }

    #[test]
    #[ignore = "manual release-mode benchmark"]
    fn stationary_query_benchmark() {
        use std::{hint::black_box, time::Instant};
        let (scene, worlds) = scene(100_000);
        let frustum = Frustum::new(Camera::default(), 16. / 9.);
        let mut cache = Cache::default();
        cache.candidates(&scene, &worlds, &frustum);
        let mut times = [Vec::new(), Vec::new()];
        for _ in 0..50 {
            for (mode, samples) in times.iter_mut().enumerate() {
                if mode == 0 {
                    cache.query = None;
                }
                let start = Instant::now();
                black_box(cache.candidates(black_box(&scene), black_box(&worlds), &frustum));
                samples.push(start.elapsed());
            }
        }
        for (label, samples) in ["tree query", "cached query"].into_iter().zip(&mut times) {
            samples.sort_unstable();
            println!(
                "{label}: 100000 objects, 50 runs, median {:.3} ms",
                samples[25].as_secs_f64() * 1000.
            );
        }
    }

    #[test]
    #[ignore = "manual release-mode benchmark"]
    fn sparse_refit_benchmark() {
        use std::{hint::black_box, time::Instant};
        let (scene, mut worlds) = scene(10_000);
        let mut tree = Tree::build(&scene, &worlds).unwrap();
        let mut times = [Vec::new(), Vec::new()];
        for run in 0..50 {
            worlds[7].translation[0] = run as f32;
            let start = Instant::now();
            black_box(tree.refit(black_box(&worlds), &[7])).unwrap();
            times[0].push(start.elapsed());
            let start = Instant::now();
            black_box(Tree::build(black_box(&scene), black_box(&worlds)).unwrap());
            times[1].push(start.elapsed());
        }
        for (label, samples) in ["sparse refit", "full rebuild"].into_iter().zip(&mut times) {
            samples.sort_unstable();
            println!(
                "{label}: 10000 objects, 50 runs, median {:.3} ms",
                samples[25].as_secs_f64() * 1000.
            );
        }
    }

    #[test]
    fn hierarchy_includes_lods_outside_base_bounds() {
        let (mut scene, mut worlds) = scene(1);
        let make = |x| {
            MeshAsset::new(
                "Mesh".into(),
                Mesh::new(
                    vec![[x, 0., 0.], [x + 1., 0., 0.], [x, 1., 0.]],
                    vec![[0, 1, 2]],
                )
                .unwrap(),
            )
            .unwrap()
        };
        let base = scene.add_asset(make(100.)).unwrap();
        let low = scene.add_asset(make(0.)).unwrap();
        scene.objects[0].mesh = Some(base);
        worlds[0] = Affine::from_transform(&Transform {
            position: [0., 0., 5.],
            ..Transform::default()
        });
        scene
            .add_lod_chain(LodChain {
                base,
                levels: vec![LodLevel {
                    mesh: low,
                    min_distance: 2.,
                }],
            })
            .unwrap();
        let frustum = Frustum::new(
            Camera {
                position: V3::default(),
                yaw: 0.,
                pitch: 0.,
                roll: 0.,
                vertical_fov: 45.,
            },
            1.,
        );
        let mut cache = Cache::default();
        assert_eq!(cache.candidates(&scene, &worlds, &frustum).as_ref(), &[0]);
        scene.lod_chains.clear();
        assert!(cache.candidates(&scene, &worlds, &frustum).is_empty());
    }

    #[test]
    fn replacing_mesh_bounds_with_same_id_rebuilds_hierarchy() {
        let (mut scene, mut worlds) = scene(1);
        let make = |x| {
            MeshAsset::new(
                "Mesh".into(),
                Mesh::new(
                    vec![[x, 0., 0.], [x + 1., 0., 0.], [x, 1., 0.]],
                    vec![[0, 1, 2]],
                )
                .unwrap(),
            )
            .unwrap()
        };
        let id = scene.add_asset(make(100.)).unwrap();
        scene.objects[0].mesh = Some(id);
        worlds[0] = Affine::from_transform(&Transform {
            position: [0., 0., 5.],
            ..Default::default()
        });
        let frustum = Frustum::new(
            Camera {
                position: V3::default(),
                yaw: 0.,
                pitch: 0.,
                roll: 0.,
                vertical_fov: 45.,
            },
            1.,
        );
        let mut cache = Cache::default();
        assert!(cache.candidates(&scene, &worlds, &frustum).is_empty());
        let mut replacement = make(0.);
        replacement.id = id;
        scene.assets[0] = replacement;
        assert_eq!(cache.candidates(&scene, &worlds, &frustum).as_ref(), &[0]);
    }

    #[test]
    #[ignore = "manual CPU visibility benchmark"]
    fn hierarchy_benchmark() {
        use std::{hint::black_box, time::Instant};
        let (scene, worlds) = scene(100_000);
        let frustum = Frustum::new(Camera::default(), 16. / 9.);
        let start = Instant::now();
        let tree = Tree::build(&scene, &worlds).unwrap();
        let build = start.elapsed();
        let start = Instant::now();
        let flat = worlds
            .iter()
            .filter(|&&w| frustum.intersects(CUBE, black_box(w)))
            .count();
        let flat_time = start.elapsed();
        let start = Instant::now();
        let candidates = tree.query(&frustum);
        let visible = candidates
            .iter()
            .filter(|&&i| frustum.intersects(CUBE, black_box(worlds[i])))
            .count();
        println!("build {build:?}, flat {flat} in {flat_time:?}, hierarchy {visible} in {:?} ({} candidates)", start.elapsed(), candidates.len());
        assert_eq!(flat, visible);
    }
}
