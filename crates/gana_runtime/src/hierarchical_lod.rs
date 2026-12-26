use gana_core::{Affine, Scene, Transform};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write;

const MAX_DOCUMENT_BYTES: usize = 2 * 1024 * 1024;

/// An authored world-space proxy for a collection of objects or child groups.
#[derive(Clone, Debug, PartialEq)]
pub struct HlodGroup {
    pub id: u64,
    pub parent: Option<u64>,
    pub objects: Vec<u64>,
    pub proxy_mesh: u64,
    pub transform: Transform,
    pub min_distance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HlodProxy {
    pub group: u64,
    pub mesh: u64,
    pub transform: Affine,
}

#[derive(Debug, Default)]
pub struct HlodSelection {
    pub hidden: BTreeSet<u64>,
    pub proxies: Vec<HlodProxy>,
}

/// Replace selected static instances with their authored proxies in a prepared
/// render list. Simulation objects and the source scene are left unchanged.
pub fn apply_hlod_selection(
    scene: &Scene,
    batches: &mut Vec<crate::RenderBatch>,
    selection: &HlodSelection,
    frustum: &crate::ViewFrustum,
) -> Result<(), String> {
    let mut proxies = Vec::new();
    for proxy in &selection.proxies {
        let asset = scene.asset(proxy.mesh).ok_or("Missing HLOD proxy mesh")?;
        if !frustum.intersects_bounds(asset.mesh.bounds(), proxy.transform) {
            continue;
        }
        let [a, b, c] = proxy.transform.basis;
        let determinant = a[0] * (b[1] * c[2] - b[2] * c[1]) - b[0] * (a[1] * c[2] - a[2] * c[1])
            + c[0] * (a[1] * b[2] - a[2] * b[1]);
        proxies.push(crate::RenderBatch {
            mesh: proxy.mesh,
            material: None,
            mirrored: determinant < 0.,
            instances: vec![crate::RenderInstance {
                object: proxy.group,
                world: proxy.transform,
            }],
        });
    }
    for batch in batches.iter_mut() {
        batch
            .instances
            .retain(|instance| !selection.hidden.contains(&instance.object));
    }
    batches.retain(|batch| !batch.instances.is_empty());
    batches.extend(proxies);
    Ok(())
}

struct Node {
    proxy: HlodProxy,
    center: [f32; 3],
    distance: f32,
    children: Vec<u64>,
    objects: Vec<u64>,
    active: Option<bool>,
}

/// Selects nested proxies without changing scene objects or simulation state.
pub struct HlodTree {
    nodes: BTreeMap<u64, Node>,
    roots: Vec<u64>,
}

impl HlodTree {
    /// Encode a separately stored HLOD document after validating its scene references.
    pub fn encode(scene: &Scene, groups: &[HlodGroup]) -> Result<String, String> {
        Self::new(scene, groups)?;
        let mut text = String::from("gana-hlod 1\n");
        for group in groups {
            write!(
                &mut text,
                "group {} {} {} {}",
                group.id,
                group.parent.unwrap_or(0),
                group.proxy_mesh,
                group.min_distance
            )
            .map_err(|e| e.to_string())?;
            for value in group
                .transform
                .position
                .iter()
                .chain(&group.transform.rotation)
                .chain(&group.transform.scale)
            {
                write!(&mut text, " {value}").map_err(|e| e.to_string())?;
            }
            for object in &group.objects {
                write!(&mut text, " {object}").map_err(|e| e.to_string())?;
            }
            text.push('\n');
            if text.len() > MAX_DOCUMENT_BYTES {
                return Err("HLOD document is too large".into());
            }
        }
        Ok(text)
    }

    /// Decode a bounded document and validate every reference against the scene.
    pub fn decode(scene: &Scene, text: &str) -> Result<Vec<HlodGroup>, String> {
        if text.len() > MAX_DOCUMENT_BYTES || !text.is_ascii() {
            return Err("Invalid HLOD document size or encoding".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some("gana-hlod 1") {
            return Err("Invalid HLOD header".into());
        }
        let mut groups = Vec::new();
        for line in lines {
            let parts: Vec<_> = line.split_whitespace().collect();
            if parts.len() < 14 || parts[0] != "group" || groups.len() >= 4096 {
                return Err("Invalid HLOD record".into());
            }
            let integer = |i: usize| {
                parts[i]
                    .parse::<u64>()
                    .map_err(|_| "Invalid HLOD ID".to_string())
            };
            let number = |i: usize| {
                parts[i]
                    .parse::<f32>()
                    .map_err(|_| "Invalid HLOD number".to_string())
            };
            let parent = integer(2)?;
            groups.push(HlodGroup {
                id: integer(1)?,
                parent: (parent != 0).then_some(parent),
                proxy_mesh: integer(3)?,
                min_distance: number(4)?,
                transform: Transform {
                    position: [number(5)?, number(6)?, number(7)?],
                    rotation: [number(8)?, number(9)?, number(10)?],
                    scale: [number(11)?, number(12)?, number(13)?],
                },
                objects: (14..parts.len()).map(integer).collect::<Result<_, _>>()?,
            });
        }
        Self::new(scene, &groups)?;
        Ok(groups)
    }

    pub fn new(scene: &Scene, groups: &[HlodGroup]) -> Result<Self, String> {
        if groups.len() > 4096 {
            return Err("Too many HLOD groups".into());
        }
        let object_ids: HashSet<_> = scene.objects.iter().map(|o| o.id).collect();
        let dynamic: HashSet<_> = scene
            .box_colliders
            .iter()
            .filter(|collider| collider.body.is_some())
            .map(|collider| collider.object)
            .collect();
        if object_ids.len() != scene.objects.len() || object_ids.contains(&0) {
            return Err("Invalid HLOD scene object IDs".into());
        }
        let mut nodes = BTreeMap::new();
        let mut assigned = HashSet::new();
        for group in groups {
            if group.id == 0
                || nodes.contains_key(&group.id)
                || !group.min_distance.is_finite()
                || group.min_distance <= 0.
                || !group
                    .transform
                    .position
                    .iter()
                    .chain(&group.transform.rotation)
                    .chain(&group.transform.scale)
                    .all(|v| v.is_finite())
                || group.transform.scale.iter().any(|v| v.abs() < 0.000001)
            {
                return Err("Invalid or duplicate HLOD group".into());
            }
            let asset = scene
                .asset(group.proxy_mesh)
                .ok_or("Missing HLOD proxy mesh")?;
            let transform = Affine::from_transform(&group.transform);
            let [lo, hi] = asset.mesh.bounds();
            let center = transform.point(std::array::from_fn(|i| lo[i] * 0.5 + hi[i] * 0.5));
            if !center.iter().all(|v| v.is_finite()) {
                return Err("Invalid HLOD proxy bounds".into());
            }
            for &object in &group.objects {
                if !object_ids.contains(&object)
                    || dynamic.contains(&object)
                    || !assigned.insert(object)
                {
                    return Err("Missing, dynamic or multiply assigned HLOD object".into());
                }
            }
            nodes.insert(
                group.id,
                Node {
                    proxy: HlodProxy {
                        group: group.id,
                        mesh: group.proxy_mesh,
                        transform,
                    },
                    center,
                    distance: group.min_distance,
                    children: Vec::new(),
                    objects: group.objects.clone(),
                    active: None,
                },
            );
        }
        let mut roots = Vec::new();
        for group in groups {
            if let Some(parent) = group.parent {
                let parent_node = nodes.get_mut(&parent).ok_or("Missing HLOD parent")?;
                if parent_node.distance <= group.min_distance {
                    return Err("Parent HLOD distance must exceed child distance".into());
                }
                parent_node.children.push(group.id);
            } else {
                roots.push(group.id);
            }
        }
        roots.sort_unstable();
        for node in nodes.values_mut() {
            node.children.sort_unstable();
            if node.children.is_empty() && node.objects.is_empty() {
                return Err("Empty HLOD group".into());
            }
        }
        // Strictly decreasing distances prevent cycles. Bound traversal depth as well.
        let mut stack: Vec<_> = roots.iter().map(|&id| (id, 1)).collect();
        while let Some((id, depth)) = stack.pop() {
            if depth > 32 {
                return Err("HLOD hierarchy exceeds depth limit".into());
            }
            stack.extend(nodes[&id].children.iter().map(|&child| (child, depth + 1)));
        }
        Ok(Self { nodes, roots })
    }

    pub fn reset(&mut self) {
        for node in self.nodes.values_mut() {
            node.active = None;
        }
    }

    fn hide_subtree(&self, root: u64, hidden: &mut BTreeSet<u64>) {
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let node = &self.nodes[&id];
            hidden.extend(node.objects.iter().copied());
            stack.extend(node.children.iter().copied());
        }
    }

    /// Select render proxies with 10% hysteresis. Invalid cameras leave history unchanged.
    pub fn select(&mut self, camera: [f32; 3]) -> Result<HlodSelection, String> {
        self.select_visible(camera, |_| true)
    }

    /// A proxy is eligible only when every object it replaces is visible.
    pub fn select_visible(
        &mut self,
        camera: [f32; 3],
        visible: impl Fn(u64) -> bool,
    ) -> Result<HlodSelection, String> {
        if !camera.iter().all(|v| v.is_finite()) {
            return Err("Invalid HLOD camera".into());
        }
        let mut result = HlodSelection::default();
        let mut stack: Vec<_> = self.roots.iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            let node = self.nodes.get_mut(&id).expect("validated HLOD node");
            let distance = (0..3)
                .map(|i| f64::from(node.center[i]) - f64::from(camera[i]))
                .fold(0f64, f64::hypot);
            let threshold = f64::from(node.distance);
            let active = match node.active {
                None => distance >= threshold,
                Some(false) => distance >= threshold * 1.1,
                Some(true) => distance >= threshold * 0.9,
            };
            node.active = Some(active);
            if active {
                let mut members = BTreeSet::new();
                self.hide_subtree(id, &mut members);
                if !members.iter().copied().all(&visible) {
                    stack.extend(self.nodes[&id].children.iter().rev().copied());
                    continue;
                }
                let node = &self.nodes[&id];
                result.proxies.push(node.proxy);
                result.hidden.extend(members);
            } else {
                stack.extend(self.nodes[&id].children.iter().rev().copied());
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{Mesh, MeshAsset, SceneObject};

    fn fixture() -> (Scene, Vec<HlodGroup>) {
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[-1., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let proxy = scene
            .add_asset(MeshAsset::new("Proxy".into(), mesh).unwrap())
            .unwrap();
        for id in 1..=3 {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(proxy),
                material: None,
                name: format!("Object {id}"),
                transform: Transform::default(),
            });
        }
        let group = |id, parent, objects, min_distance| HlodGroup {
            id,
            parent,
            objects,
            proxy_mesh: proxy,
            transform: Transform::default(),
            min_distance,
        };
        let groups = vec![
            group(10, None, vec![1], 100.),
            group(11, Some(10), vec![2, 3], 30.),
        ];
        (scene, groups)
    }

    #[test]
    fn applies_proxies_without_changing_scene_or_losing_batches_on_error() {
        let (scene, groups) = fixture();
        let mut tree = HlodTree::new(&scene, &groups).unwrap();
        let selection = tree.select([120., 0.5, 0.]).unwrap();
        let frustum = crate::ViewFrustum::from_view_projection([
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ])
        .unwrap();
        let mut batcher = crate::RenderBatcher::default();
        let mut batches = batcher.build(&scene, [0.; 3], |_| true, 100).unwrap();
        let mut invalid = HlodSelection {
            hidden: selection.hidden.clone(),
            proxies: selection.proxies.clone(),
        };
        invalid.proxies[0].mesh = u64::MAX;
        assert!(apply_hlod_selection(&scene, &mut batches, &invalid, &frustum).is_err());
        assert_eq!(batches.iter().map(|b| b.instances.len()).sum::<usize>(), 3);
        apply_hlod_selection(&scene, &mut batches, &selection, &frustum).unwrap();
        assert_eq!(batches.iter().map(|b| b.instances.len()).sum::<usize>(), 1);
        assert_eq!(batches[0].instances[0].object, 10);
        assert_eq!(scene.objects.len(), 3);
    }

    #[test]
    fn nested_proxies_hide_only_their_subtrees_and_use_hysteresis() {
        let (scene, groups) = fixture();
        let mut tree = HlodTree::new(&scene, &groups).unwrap();
        let near = tree.select([0., 0.5, 0.]).unwrap();
        assert!(near.hidden.is_empty() && near.proxies.is_empty());
        let middle = tree.select([40., 0.5, 0.]).unwrap();
        assert_eq!(middle.hidden, BTreeSet::from([2, 3]));
        assert_eq!(middle.proxies[0].group, 11);
        let far = tree.select([120., 0.5, 0.]).unwrap();
        assert_eq!(far.hidden, BTreeSet::from([1, 2, 3]));
        assert_eq!(far.proxies[0].group, 10);
        assert_eq!(tree.select([95., 0.5, 0.]).unwrap().proxies[0].group, 10);
        assert!(tree.select([f32::NAN, 0., 0.]).is_err());
        assert_eq!(tree.select([89., 0.5, 0.]).unwrap().proxies[0].group, 11);
        tree.reset();
        assert_eq!(tree.select([95., 0.5, 0.]).unwrap().proxies[0].group, 11);
    }

    #[test]
    fn rejects_invalid_hierarchies_and_duplicate_membership() {
        let (scene, mut groups) = fixture();
        groups[1].objects.push(1);
        assert!(HlodTree::new(&scene, &groups).is_err());
        groups[1].objects.pop();
        groups[0].parent = Some(11);
        assert!(HlodTree::new(&scene, &groups).is_err());
        groups[0].parent = None;
        groups[1].proxy_mesh = 0;
        assert!(HlodTree::new(&scene, &groups).is_err());
    }

    #[test]
    fn hidden_members_prevent_a_proxy_from_reappearing() {
        let (scene, groups) = fixture();
        let mut tree = HlodTree::new(&scene, &groups).unwrap();
        let selection = tree.select_visible([120., 0.5, 0.], |id| id != 1).unwrap();
        assert_eq!(selection.proxies[0].group, 11);
        assert_eq!(selection.hidden, BTreeSet::from([2, 3]));
        let selection = tree.select_visible([120., 0.5, 0.], |id| id != 2).unwrap();
        assert!(selection.proxies.is_empty() && selection.hidden.is_empty());
    }

    #[test]
    fn documents_round_trip_and_reject_invalid_references() {
        let (scene, groups) = fixture();
        let text = HlodTree::encode(&scene, &groups).unwrap();
        assert_eq!(HlodTree::decode(&scene, &text).unwrap(), groups);
        assert!(HlodTree::decode(&scene, "gana-hlod 2\n").is_err());
        assert!(HlodTree::decode(&scene, &(text.clone() + "group 1\n")).is_err());
        let mut missing = scene.clone();
        missing.objects.clear();
        assert!(HlodTree::decode(&missing, &text).is_err());
    }
}
