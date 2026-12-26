//! Static triangle mesh ray queries with shared local-space bounds hierarchies.
use crate::collision::{
    box_triangle_overlap, closest_triangle, sphere_triangle_overlap, sweep_box_triangle,
    sweep_triangle, unit,
};
use crate::{BoxCastHit, ColliderHit, SphereCastHit};
use gana_core::{Affine, Scene};
use std::{collections::HashMap, sync::Arc};

type V = [f32; 3];
type Bounds = [V; 2];

fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}
fn dot(a: V, b: V) -> f32 {
    (0..3).map(|i| a[i] * b[i]).sum()
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn union(a: Bounds, b: Bounds) -> Bounds {
    [
        std::array::from_fn(|i| a[0][i].min(b[0][i])),
        std::array::from_fn(|i| a[1][i].max(b[1][i])),
    ]
}
fn ray_box(bounds: Bounds, origin: V, direction: V, max: f32) -> bool {
    let (mut near, mut far) = (0.0_f32, max);
    for i in 0..3 {
        if direction[i] == 0.0 {
            if origin[i] < bounds[0][i] || origin[i] > bounds[1][i] {
                return false;
            }
        } else {
            let a = (bounds[0][i] - origin[i]) / direction[i];
            let b = (bounds[1][i] - origin[i]) / direction[i];
            near = near.max(a.min(b));
            far = far.min(a.max(b));
            if near > far {
                return false;
            }
        }
    }
    true
}

#[derive(Clone)]
struct Triangle {
    points: [V; 3],
    bounds: Bounds,
}
struct Node {
    bounds: Bounds,
    range: std::ops::Range<usize>,
    children: Option<[usize; 2]>,
}
struct Tree {
    triangles: Vec<Triangle>,
    nodes: Vec<Node>,
}

struct SphereQuery {
    origin: V,
    direction: V,
    radius: f32,
    max: f32,
}

impl Tree {
    fn visit_box_triangles(
        &self,
        instance: &Instance,
        origin: V,
        half: V,
        direction: V,
        max: f32,
        mut visit: impl FnMut([V; 3]),
    ) {
        let local_origin = instance.inverse.point(origin);
        let local_direction = instance.inverse.vector(direction);
        let axes = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]].map(|v| instance.inverse.vector(v));
        let expansion: V =
            std::array::from_fn(|i| (0..3).map(|k| axes[k][i].abs() * half[k]).sum());
        let mut stack = vec![0];
        while let Some(i) = stack.pop() {
            let node = &self.nodes[i];
            let bounds = [
                sub(node.bounds[0], expansion),
                std::array::from_fn(|i| node.bounds[1][i] + expansion[i]),
            ];
            if !ray_box(bounds, local_origin, local_direction, max) {
                continue;
            }
            if let Some([left, right]) = node.children {
                stack.push(right);
                stack.push(left);
            } else {
                for triangle in &self.triangles[node.range.clone()] {
                    visit(triangle.points.map(|p| instance.world.point(p)));
                }
            }
        }
    }

    fn box_sweep(
        &self,
        instance: &Instance,
        origin: V,
        half: V,
        direction: V,
        max: f32,
    ) -> Option<(f32, V)> {
        let mut best: Option<(f32, V)> = None;
        self.visit_box_triangles(instance, origin, half, direction, max, |triangle| {
            if let Some(hit) =
                sweep_box_triangle(origin, half, direction, triangle, best.map_or(max, |h| h.0))
            {
                if best.is_none_or(|h| hit.0 < h.0) {
                    best = Some(hit);
                }
            }
        });
        best
    }

    fn sphere(&self, instance: &Instance, query: &SphereQuery) -> Option<(f32, V, V)> {
        let SphereQuery {
            origin,
            direction,
            radius,
            max,
        } = *query;
        let local_origin = instance.inverse.point(origin);
        let local_direction = instance.inverse.vector(direction);
        let axes = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]].map(|v| instance.inverse.vector(v));
        // Project the inverse-transformed sphere onto each local axis.
        let expansion: V =
            std::array::from_fn(|i| radius * axes.iter().map(|v| v[i] * v[i]).sum::<f32>().sqrt());
        let mut best: Option<(f32, V, V)> = None;
        let mut stack = vec![0];
        while let Some(i) = stack.pop() {
            let node = &self.nodes[i];
            let bounds = [
                sub(node.bounds[0], expansion),
                std::array::from_fn(|i| node.bounds[1][i] + expansion[i]),
            ];
            let limit = best.map_or(max, |h| h.0);
            if !ray_box(bounds, local_origin, local_direction, limit) {
                continue;
            }
            if let Some([left, right]) = node.children {
                stack.push(right);
                stack.push(left);
            } else {
                for triangle in &self.triangles[node.range.clone()] {
                    let points = triangle.points.map(|p| instance.world.point(p));
                    let position = closest_triangle(origin, points);
                    let offset = sub(origin, position);
                    let hit = if dot(offset, offset) < radius * radius {
                        Some((0., position, unit(offset).unwrap_or(direction.map(|v| -v))))
                    } else {
                        sweep_triangle(origin, direction, radius, points, best.map_or(max, |h| h.0))
                    };
                    if let Some(hit) = hit {
                        if best.is_none_or(|h| hit.0 < h.0) {
                            best = Some(hit);
                        }
                    }
                }
            }
        }
        best
    }

    fn new(mesh: &gana_core::Mesh) -> Option<Self> {
        let mut triangles = Vec::new();
        for face in mesh.triangles() {
            let points = face.map(|i| mesh.vertices()[i as usize]);
            let normal = cross(sub(points[1], points[0]), sub(points[2], points[0]));
            if dot(normal, normal) <= 1e-20 {
                continue;
            }
            let bounds = points
                .iter()
                .skip(1)
                .fold([points[0]; 2], |b, &p| union(b, [p; 2]));
            triangles.push(Triangle { points, bounds });
        }
        if triangles.is_empty() {
            return None;
        }
        let mut tree = Self {
            triangles,
            nodes: Vec::new(),
        };
        tree.split(0, tree.triangles.len());
        Some(tree)
    }
    fn split(&mut self, start: usize, end: usize) -> usize {
        let bounds = self.triangles[start + 1..end]
            .iter()
            .fold(self.triangles[start].bounds, |b, t| union(b, t.bounds));
        let index = self.nodes.len();
        self.nodes.push(Node {
            bounds,
            range: start..end,
            children: None,
        });
        if end - start > 8 {
            let axis = (0..3)
                .max_by(|&a, &b| {
                    (bounds[1][a] - bounds[0][a]).total_cmp(&(bounds[1][b] - bounds[0][b]))
                })
                .unwrap();
            self.triangles[start..end].sort_unstable_by(|a, b| {
                let center = |t: &Triangle| t.bounds[0][axis] * 0.5 + t.bounds[1][axis] * 0.5;
                center(a).total_cmp(&center(b))
            });
            let mid = start + (end - start) / 2;
            let children = [self.split(start, mid), self.split(mid, end)];
            self.nodes[index].children = Some(children);
        }
        index
    }
    fn ray(&self, origin: V, direction: V, max: f32) -> Option<(f32, V)> {
        let mut best: Option<(f32, V)> = None;
        let mut stack = vec![0];
        while let Some(i) = stack.pop() {
            let node = &self.nodes[i];
            let limit = best.map_or(max, |h| h.0);
            if !ray_box(node.bounds, origin, direction, limit) {
                continue;
            }
            if let Some([left, right]) = node.children {
                stack.push(right);
                stack.push(left);
            } else {
                for triangle in &self.triangles[node.range.clone()] {
                    let [a, b, c] = triangle.points;
                    let edge1 = sub(b, a);
                    let edge2 = sub(c, a);
                    let p = cross(direction, edge2);
                    let det = dot(edge1, p);
                    if det.abs() < 1e-10 {
                        continue;
                    }
                    let inv = 1.0 / det;
                    let t = sub(origin, a);
                    let u = dot(t, p) * inv;
                    if !(0.0..=1.0).contains(&u) {
                        continue;
                    }
                    let q = cross(t, edge1);
                    let v = dot(direction, q) * inv;
                    if v < 0.0 || u + v > 1.0 {
                        continue;
                    }
                    let distance = dot(edge2, q) * inv;
                    if distance >= 0.0 && distance <= best.map_or(max, |h| h.0) {
                        best = Some((distance, cross(edge1, edge2)));
                    }
                }
            }
        }
        best
    }
}

#[derive(Clone)]
struct Instance {
    object: u64,
    world: Affine,
    inverse: Affine,
    normal: Affine,
    tree: Arc<Tree>,
}

#[derive(Clone, Default)]
pub struct MeshCollision {
    instances: Vec<Instance>,
}

impl MeshCollision {
    fn visit_rigid_triangles(
        &self,
        center: V,
        half: V,
        end: V,
        exclude: Option<u64>,
        visit: &mut dyn FnMut(u64, [V; 3]),
    ) -> Result<(), String> {
        let direction = sub(end, center);
        if !direction.iter().all(|v| v.is_finite()) {
            return Err("Invalid rigid mesh query".into());
        }
        for instance in &self.instances {
            if exclude == Some(instance.object) {
                continue;
            }
            instance
                .tree
                .visit_box_triangles(instance, center, half, direction, 1., |triangle| {
                    visit(instance.object, triangle);
                });
        }
        Ok(())
    }

    /// Query an oriented rigid box against static mesh triangles.
    pub fn rigid_box_contacts(
        &self,
        body: &crate::RigidBox,
        exclude: Option<u64>,
    ) -> Result<Vec<crate::RigidSurfaceContact>, String> {
        crate::rigid_surface::rigid_surface_contacts(body, |center, half, end, visit| {
            self.visit_rigid_triangles(center, half, end, exclude, visit)
        })
    }

    /// Sweep a fixed-orientation rigid box against static mesh triangles.
    pub fn sweep_rigid_box(
        &self,
        body: &crate::RigidBox,
        direction: V,
        max: f32,
        exclude: Option<u64>,
    ) -> Result<Option<crate::RigidSurfaceSweepHit>, String> {
        crate::rigid_surface::rigid_surface_sweep(
            body,
            direction,
            max,
            |center, half, end, visit| {
                self.visit_rigid_triangles(center, half, end, exclude, visit)
            },
        )
    }

    /// Shift instance transforms without rebuilding shared local triangle trees.
    pub fn shift_origin(&mut self, delta: V) -> Result<(), String> {
        if !delta.iter().all(|v| v.is_finite()) {
            return Err("Invalid mesh origin shift".into());
        }
        let mut instances = self.instances.clone();
        for instance in &mut instances {
            (instance.world, instance.inverse) =
                crate::spatial_origin::shifted_transform(instance.world, delta)?;
        }
        self.instances = instances;
        Ok(())
    }

    /// Build collision only for explicitly selected static mesh objects.
    pub fn from_scene(scene: &Scene, objects: &[u64]) -> Result<Self, String> {
        let transforms = scene.world_transforms()?;
        let mut trees = HashMap::<u64, Arc<Tree>>::new();
        let mut instances = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for &id in objects {
            if !seen.insert(id) {
                return Err("Duplicate mesh collider".into());
            }
            let index = scene
                .objects
                .iter()
                .position(|o| o.id == id)
                .ok_or("Missing mesh collider object")?;
            let mesh = scene.objects[index]
                .mesh
                .and_then(|m| scene.asset(m))
                .ok_or("Missing collider mesh")?;
            let world = transforms[index];
            let inverse = world.inverse().ok_or("Invalid collider transform")?;
            let normal = world
                .normal_transform()
                .ok_or("Invalid collider normal transform")?;
            let tree = if let Some(tree) = trees.get(&mesh.id) {
                Arc::clone(tree)
            } else {
                let tree =
                    Arc::new(Tree::new(&mesh.mesh).ok_or("Collider mesh has no usable triangles")?);
                trees.insert(mesh.id, Arc::clone(&tree));
                tree
            };
            instances.push(Instance {
                object: id,
                world,
                inverse,
                normal,
                tree,
            });
        }
        Ok(Self { instances })
    }

    /// Deepest intersecting triangle surface for a world-aligned box.
    pub fn overlap_box(
        &self,
        center: V,
        half: V,
        exclude: Option<u64>,
    ) -> Result<Option<crate::BoxOverlap>, String> {
        self.overlap_box_impl(center, half, exclude, None)
    }

    /// Return the deepest overlap per mesh instance, deepest first.
    pub fn overlap_box_all(
        &self,
        center: V,
        half: V,
        exclude: Option<u64>,
    ) -> Result<Vec<crate::BoxOverlap>, String> {
        let mut hits = Vec::new();
        self.overlap_box_impl(center, half, exclude, Some(&mut hits))?;
        hits.sort_by(|a, b| b.depth.total_cmp(&a.depth).then(a.object.cmp(&b.object)));
        Ok(hits)
    }

    fn overlap_box_impl(
        &self,
        center: V,
        half: V,
        exclude: Option<u64>,
        mut hits: Option<&mut Vec<crate::BoxOverlap>>,
    ) -> Result<Option<crate::BoxOverlap>, String> {
        if !center.iter().all(|v| v.is_finite())
            || half.iter().any(|v| !(0.001..=1000.).contains(v))
        {
            return Err("Invalid mesh box overlap".into());
        }
        let mut best: Option<crate::BoxOverlap> = None;
        for instance in &self.instances {
            if exclude == Some(instance.object) {
                continue;
            }
            let mut object_best: Option<crate::BoxOverlap> = None;
            instance
                .tree
                .visit_box_triangles(instance, center, half, [0.; 3], 0., |triangle| {
                    if let Some((depth, normal)) = box_triangle_overlap(center, half, triangle) {
                        if object_best.is_none_or(|h| depth > h.depth)
                            && best.is_none_or(|h| {
                                depth > h.depth || (depth == h.depth && instance.object < h.object)
                            })
                        {
                            object_best = Some(crate::BoxOverlap {
                                object: instance.object,
                                depth,
                                normal,
                            });
                        }
                    }
                });
            if let Some(hit) = object_best {
                if let Some(hits) = hits.as_deref_mut() {
                    hits.push(hit);
                } else {
                    best = Some(hit);
                }
            }
        }
        Ok(best)
    }

    /// Return the deepest sphere overlap per mesh instance, deepest first.
    pub fn overlap_sphere_all(
        &self,
        center: V,
        radius: f32,
        exclude: Option<u64>,
    ) -> Result<Vec<crate::SphereOverlap>, String> {
        if !center.iter().all(|v| v.is_finite()) || !(0.001..=1000.).contains(&radius) {
            return Err("Invalid mesh sphere overlap".into());
        }
        let mut hits = Vec::new();
        for instance in &self.instances {
            if exclude == Some(instance.object) {
                continue;
            }
            let mut best: Option<crate::SphereOverlap> = None;
            instance.tree.visit_box_triangles(
                instance,
                center,
                [radius; 3],
                [0.; 3],
                0.,
                |triangle| {
                    if let Some((depth, position, normal)) =
                        sphere_triangle_overlap(center, radius, triangle)
                    {
                        if best.is_none_or(|hit| depth > hit.depth) {
                            best = Some(crate::SphereOverlap {
                                object: instance.object,
                                position,
                                normal,
                                depth,
                            });
                        }
                    }
                },
            );
            if let Some(hit) = best {
                hits.push(hit);
            }
        }
        hits.sort_by(|a, b| b.depth.total_cmp(&a.depth).then(a.object.cmp(&b.object)));
        Ok(hits)
    }

    /// Sweep a world-axis-aligned box against explicitly registered mesh surfaces.
    pub fn cast_box(
        &self,
        origin: V,
        half: V,
        direction: V,
        max: f32,
        exclude: Option<u64>,
    ) -> Result<Option<BoxCastHit>, String> {
        self.cast_box_impl(origin, half, direction, max, exclude, None)
    }

    /// Return the first box contact per mesh instance in distance and ID order.
    pub fn cast_box_all(
        &self,
        origin: V,
        half: V,
        direction: V,
        max: f32,
        exclude: Option<u64>,
    ) -> Result<Vec<BoxCastHit>, String> {
        let mut hits = Vec::new();
        self.cast_box_impl(origin, half, direction, max, exclude, Some(&mut hits))?;
        hits.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.object.cmp(&b.object))
        });
        Ok(hits)
    }

    fn cast_box_impl(
        &self,
        origin: V,
        half: V,
        direction: V,
        max: f32,
        exclude: Option<u64>,
        mut hits: Option<&mut Vec<BoxCastHit>>,
    ) -> Result<Option<BoxCastHit>, String> {
        let length = dot(direction, direction).sqrt();
        if !origin.iter().chain(&direction).all(|v| v.is_finite())
            || !length.is_finite()
            || length < 1e-8
            || half.iter().any(|v| !(0.001..=1000.).contains(v))
            || !max.is_finite()
            || max < 0.
        {
            return Err("Invalid mesh box cast".into());
        }
        let direction = direction.map(|v| v / length);
        let mut best: Option<BoxCastHit> = None;
        for instance in &self.instances {
            if exclude == Some(instance.object) {
                continue;
            }
            let Some((distance, normal)) = instance.tree.box_sweep(
                instance,
                origin,
                half,
                direction,
                best.map_or(max, |h| h.distance),
            ) else {
                continue;
            };
            if best.is_none_or(|h| (distance, instance.object) < (h.distance, h.object)) {
                let hit = BoxCastHit {
                    object: instance.object,
                    distance,
                    normal,
                    center: std::array::from_fn(|i| origin[i] + direction[i] * distance),
                };
                if let Some(hits) = hits.as_deref_mut() {
                    hits.push(hit);
                } else {
                    best = Some(hit);
                }
            }
        }
        Ok(best)
    }

    /// Sweep against two-sided mesh surfaces. Initial surface penetration returns distance zero.
    pub fn cast_sphere(
        &self,
        origin: V,
        radius: f32,
        direction: V,
        max: f32,
        exclude: Option<u64>,
    ) -> Result<Option<SphereCastHit>, String> {
        self.cast_sphere_impl(origin, radius, direction, max, exclude, None)
    }

    /// Return the first sphere contact per mesh instance in distance and ID order.
    pub fn cast_sphere_all(
        &self,
        origin: V,
        radius: f32,
        direction: V,
        max: f32,
        exclude: Option<u64>,
    ) -> Result<Vec<SphereCastHit>, String> {
        let mut hits = Vec::new();
        self.cast_sphere_impl(origin, radius, direction, max, exclude, Some(&mut hits))?;
        hits.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.object.cmp(&b.object))
        });
        Ok(hits)
    }

    fn cast_sphere_impl(
        &self,
        origin: V,
        radius: f32,
        direction: V,
        max: f32,
        exclude: Option<u64>,
        mut hits: Option<&mut Vec<SphereCastHit>>,
    ) -> Result<Option<SphereCastHit>, String> {
        let length = dot(direction, direction).sqrt();
        if !origin.iter().chain(&direction).all(|v| v.is_finite())
            || !length.is_finite()
            || length < 1e-8
            || !(0.001..=1000.).contains(&radius)
            || !max.is_finite()
            || max < 0.
        {
            return Err("Invalid mesh sphere cast".into());
        }
        let direction = direction.map(|v| v / length);
        let mut best: Option<SphereCastHit> = None;
        for instance in &self.instances {
            if exclude == Some(instance.object) {
                continue;
            }
            let query = SphereQuery {
                origin,
                direction,
                radius,
                max: best.map_or(max, |h| h.distance),
            };
            let Some((distance, position, normal)) = instance.tree.sphere(instance, &query) else {
                continue;
            };
            if best.is_none_or(|h| {
                distance < h.distance || (distance == h.distance && instance.object < h.object)
            }) {
                let hit = SphereCastHit {
                    object: instance.object,
                    distance,
                    position,
                    normal,
                    center: std::array::from_fn(|i| origin[i] + direction[i] * distance),
                };
                if let Some(hits) = hits.as_deref_mut() {
                    hits.push(hit);
                } else {
                    best = Some(hit);
                }
            }
        }
        Ok(best)
    }

    /// Two-sided raycast. The returned normal faces against the ray.
    pub fn raycast(
        &self,
        origin: V,
        direction: V,
        max: f32,
        exclude: Option<u64>,
    ) -> Result<Option<ColliderHit>, String> {
        self.raycast_impl(origin, direction, max, exclude, None)
    }

    /// Return the nearest surface per mesh instance in distance and ID order.
    pub fn raycast_all(
        &self,
        origin: V,
        direction: V,
        max: f32,
        exclude: Option<u64>,
    ) -> Result<Vec<ColliderHit>, String> {
        let mut hits = Vec::new();
        self.raycast_impl(origin, direction, max, exclude, Some(&mut hits))?;
        hits.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.object.cmp(&b.object))
        });
        Ok(hits)
    }

    fn raycast_impl(
        &self,
        origin: V,
        direction: V,
        max: f32,
        exclude: Option<u64>,
        mut hits: Option<&mut Vec<ColliderHit>>,
    ) -> Result<Option<ColliderHit>, String> {
        let length = dot(direction, direction).sqrt();
        if !origin.iter().chain(&direction).all(|v| v.is_finite())
            || !length.is_finite()
            || length < 1e-8
            || !max.is_finite()
            || max < 0.0
        {
            return Err("Invalid mesh ray".into());
        }
        let direction = direction.map(|v| v / length);
        let mut best: Option<ColliderHit> = None;
        for instance in &self.instances {
            if exclude == Some(instance.object) {
                continue;
            }
            let o = instance.inverse.point(origin);
            let d = instance.inverse.vector(direction);
            let Some((distance, local_normal)) =
                instance.tree.ray(o, d, best.map_or(max, |h| h.distance))
            else {
                continue;
            };
            if best.is_some_and(|h| distance == h.distance && instance.object >= h.object) {
                continue;
            }
            let n = instance.normal.vector(local_normal);
            let len = dot(n, n).sqrt();
            if !len.is_finite() || len < 1e-10 {
                continue;
            }
            let mut normal = n.map(|v| v / len);
            if dot(normal, direction) > 0.0 {
                normal = normal.map(|v| -v);
            }
            let hit = ColliderHit {
                object: instance.object,
                distance,
                normal,
                position: std::array::from_fn(|i| origin[i] + direction[i] * distance),
            };
            if let Some(hits) = hits.as_deref_mut() {
                hits.push(hit);
            } else {
                best = Some(hit);
            }
        }
        Ok(best)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{Mesh, MeshAsset, SceneObject, Transform};

    fn scene() -> Scene {
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let mut scene = Scene::default();
        let id = scene
            .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        for (object, z) in [(1, 2.), (2, 5.)] {
            scene.objects.push(SceneObject {
                id: object,
                parent: None,
                mesh: Some(id),
                material: None,
                name: "Triangle".into(),
                transform: Transform {
                    position: [0., 0., z],
                    scale: [2., 3., 1.],
                    ..Default::default()
                },
            });
        }
        scene
    }

    #[test]
    #[ignore = "synthetic CPU benchmark"]
    fn benchmark_rigid_static_mesh_queries() {
        use std::{hint::black_box, time::Instant};
        let field = gana_core::HeightField::flat(129, 129, 1., 0.).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Grid".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Grid".into(),
            transform: Transform::default(),
        });
        let meshes = MeshCollision::from_scene(&scene, &[1]).unwrap();
        let rotation = gana_core::Rotation::from_scaled_axis([0., 0.2, 0.1]).unwrap();
        let bodies: Vec<_> = (0..256)
            .map(|i| {
                crate::RigidBox::new(
                    [(i % 16) as f32 * 6. - 45., 0.4, (i / 16) as f32 * 6. - 45.],
                    [0.5; 3],
                    1.,
                    rotation,
                )
                .unwrap()
            })
            .collect();
        assert!(!meshes
            .rigid_box_contacts(&bodies[0], None)
            .unwrap()
            .is_empty());
        let mut contacts = Vec::new();
        let mut sweeps = Vec::new();
        for _ in 0..15 {
            let start = Instant::now();
            for body in &bodies {
                black_box(meshes.rigid_box_contacts(black_box(body), None).unwrap());
            }
            contacts.push(start.elapsed());
            let start = Instant::now();
            for body in &bodies {
                black_box(
                    meshes
                        .sweep_rigid_box(black_box(body), [0., -1., 0.], 1., None)
                        .unwrap(),
                );
            }
            sweeps.push(start.elapsed());
        }
        contacts.sort_unstable();
        sweeps.sort_unstable();
        eprintln!(
            "256 static mesh queries median contacts {:?}, sweeps {:?}",
            contacts[7], sweeps[7]
        );
    }

    #[test]
    fn nearest_hit_respects_scale_exclusion_and_distance() {
        let world = MeshCollision::from_scene(&scene(), &[1, 2]).unwrap();
        let hit = world
            .raycast([0.5, 0.5, 0.], [0., 0., 2.], 10., None)
            .unwrap()
            .unwrap();
        assert_eq!(hit.object, 1);
        assert_eq!(hit.distance, 2.);
        assert_eq!(hit.normal, [0., 0., -1.]);
        assert_eq!(
            world
                .raycast([0.5, 0.5, 0.], [0., 0., 1.], 10., Some(1))
                .unwrap()
                .unwrap()
                .object,
            2
        );
        assert!(world
            .raycast([0.5, 0.5, 0.], [0., 0., 1.], 1., None)
            .unwrap()
            .is_none());
        assert!(world.raycast([0., 0., 0.], [0.; 3], 1., None).is_err());
    }

    #[test]
    fn rigid_mesh_queries_respect_rotation_scale_and_exclusion() {
        let world = MeshCollision::from_scene(&scene(), &[1, 2]).unwrap();
        let rotation = gana_core::Rotation::from_scaled_axis([0., 0., 0.3]).unwrap();
        let body = crate::RigidBox::new([0.5, 0.5, 1.6], [0.2; 3], 1., rotation).unwrap();
        let hit = world
            .sweep_rigid_box(&body, [0., 0., 1.], 5., None)
            .unwrap()
            .unwrap();
        assert_eq!(hit.object, 1);
        assert!((hit.distance - 0.2).abs() < 1e-4);
        assert!(hit.normal[2] < -0.99);
        assert_eq!(
            world
                .sweep_rigid_box(&body, [0., 0., 1.], 5., Some(1))
                .unwrap()
                .unwrap()
                .object,
            2
        );
        let overlap = crate::RigidBox::new([0.5, 0.5, 1.9], [0.2; 3], 1., rotation).unwrap();
        let contacts = world.rigid_box_contacts(&overlap, None).unwrap();
        assert_eq!(contacts.len(), 1);
        assert_eq!(contacts[0].object, 1);
        assert!((contacts[0].penetration - 0.1).abs() < 1e-4);
        assert!(!contacts[0].points.is_empty());
        assert!(world
            .rigid_box_contacts(&overlap, Some(1))
            .unwrap()
            .is_empty());
        assert!(world.sweep_rigid_box(&body, [0.; 3], 1., None).is_err());
    }

    #[test]
    fn rigid_contact_tracker_reports_mesh_overlap_transitions() {
        let meshes = MeshCollision::from_scene(&scene(), &[1, 2]).unwrap();
        let surfaces = crate::RigidStaticSurfaces {
            terrain: None,
            meshes: Some(&meshes),
        };
        let body = crate::RigidBox::new([0.5, 0.5, 1.9], [0.2; 3], 1., Default::default()).unwrap();
        let mut world = crate::RigidBoxWorld::default();
        world.insert(20, body, false, Default::default()).unwrap();
        let mut tracker = crate::RigidContactTracker::default();
        assert_eq!(
            tracker
                .sample_with_static_surfaces(&world, surfaces)
                .unwrap(),
            vec![crate::RigidContactTransition::Began(1, 20)]
        );
        assert!(tracker
            .sample_with_static_surfaces(&world, surfaces)
            .unwrap()
            .is_empty());
        assert_eq!(
            tracker
                .sample_with_static_surfaces(&world, Default::default())
                .unwrap(),
            vec![crate::RigidContactTransition::Ended(1, 20)]
        );
    }

    #[test]
    fn rigid_world_sweeps_meshes_alongside_terrain() {
        let mut scene = scene();
        let field = gana_core::HeightField::flat(9, 9, 1., 0.).unwrap();
        let ground = scene
            .add_asset(MeshAsset::new("Ground".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(gana_core::TerrainAsset {
            mesh: ground,
            field,
        });
        scene.objects.push(SceneObject {
            id: 10,
            parent: None,
            mesh: Some(ground),
            material: None,
            name: "Ground".into(),
            transform: Transform::default(),
        });
        let terrain = crate::TerrainCollision::new(&scene).unwrap();
        let meshes = MeshCollision::from_scene(&scene, &[1, 2]).unwrap();
        let surfaces = crate::RigidStaticSurfaces {
            terrain: Some(&terrain),
            meshes: Some(&meshes),
        };
        let mut body =
            crate::RigidBox::new([0.5, 1., 0.], [0.2; 3], 1., Default::default()).unwrap();
        body.set_velocity([0., 0., 1000.]).unwrap();
        let mut world = crate::RigidBoxWorld::default();
        world.set_gravity([0.; 3]).unwrap();
        world.insert(20, body, false, Default::default()).unwrap();
        let before = world.state_fingerprint();
        assert!(world
            .step_with_static_surfaces(
                0.005,
                surfaces,
                crate::RigidBoxMaterial {
                    friction: f32::NAN,
                    ..Default::default()
                },
                true
            )
            .is_err());
        assert_eq!(world.state_fingerprint(), before);
        let stats = world
            .step_with_static_surfaces(0.005, surfaces, Default::default(), true)
            .unwrap();
        assert!(stats.mesh_sweep_hits > 0);
        assert!(stats.terrain_sweeps > 0 && stats.mesh_sweeps > 0);
        assert!(world.body(20).unwrap().position()[2] < 2.01);
        assert!(world.body(20).unwrap().velocity()[2] < 1.);

        let mut corner = crate::RigidBoxWorld::default();
        corner.set_gravity([0.; 3]).unwrap();
        corner
            .insert(
                20,
                crate::RigidBox::new([0.5, 0.1, 1.95], [0.2; 3], 1., Default::default()).unwrap(),
                false,
                Default::default(),
            )
            .unwrap();
        corner
            .step_with_static_surfaces(0.001, surfaces, Default::default(), false)
            .unwrap();
        let position = corner.body(20).unwrap().position();
        assert!(position[1] > 0.14, "{position:?}");
        assert!(position[2] < 1.91, "{position:?}");

        scene.objects.push(SceneObject {
            id: 20,
            parent: None,
            mesh: None,
            material: None,
            name: "Body".into(),
            transform: Transform {
                position: [0.5, 1., 0.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(gana_core::BoxCollider {
            object: 20,
            half_extents: [0.2; 3],
            trigger: false,
            body: Some(Default::default()),
        });
        let mut preview = crate::SceneRigidBoxes::from_scene_boxes(&scene).unwrap();
        preview.set_velocity(20, [0., 0., 1000.]).unwrap();
        let mut clock = crate::FixedClock::new(120., 4).unwrap();
        let (plan, stats) = preview
            .advance_frame_with_static_surfaces(
                &mut clock,
                1. / 120.,
                surfaces,
                Default::default(),
                true,
            )
            .unwrap();
        assert_eq!(plan.steps, 1);
        assert!(stats.mesh_sweep_hits > 0);
        assert!(preview.world().body(20).unwrap().position()[2] < 2.01);
    }

    #[test]
    fn sphere_cast_uses_world_radius_on_scaled_mesh_edges() {
        let world = MeshCollision::from_scene(&scene(), &[1, 2]).unwrap();
        let hit = world
            .cast_sphere([-0.15, 0.5, 0.], 0.2, [0., 0., 2.], 10., None)
            .unwrap()
            .unwrap();
        assert_eq!(hit.object, 1);
        assert!((hit.distance - (2. - 0.0175_f32.sqrt())).abs() < 1e-4);
        assert!((hit.normal[0] + 0.75).abs() < 1e-4);
        let overlap = world
            .cast_sphere([0.5, 0.5, 1.9], 0.2, [0., 0., 1.], 1., None)
            .unwrap()
            .unwrap();
        assert_eq!(overlap.distance, 0.);
        assert_eq!(
            world
                .cast_sphere([0.5, 0.5, 0.], 0.2, [0., 0., 1.], 10., Some(1))
                .unwrap()
                .unwrap()
                .object,
            2
        );
        assert!(world
            .cast_sphere([0.; 3], -1., [0., 0., 1.], 1., None)
            .is_err());
    }

    #[test]
    fn rejects_missing_and_duplicate_objects() {
        assert!(MeshCollision::from_scene(&scene(), &[3]).is_err());
        assert!(MeshCollision::from_scene(&scene(), &[1, 1]).is_err());
    }

    #[test]
    fn authored_mesh_ray_colliders_round_trip_and_load_into_play() {
        let mut scene = scene();
        scene.mesh_ray_colliders.push(1);
        let text = gana_core::scene_io::encode(&scene).unwrap();
        let restored = gana_core::scene_io::decode(&text).unwrap();
        assert_eq!(restored, scene);
        let play = crate::PlaySession::new(&restored, [0.; 3]).unwrap();
        assert_eq!(
            play.raycast_colliders([0.5, 0.5, 0.], [0., 0., 1.], 10., false, None)
                .unwrap()
                .unwrap()
                .object,
            1
        );
        scene.mesh_ray_colliders.push(1);
        assert!(gana_core::scene_io::encode(&scene).is_err());
        scene.mesh_ray_colliders = vec![99];
        assert!(gana_core::scene_io::encode(&scene).is_err());
    }

    #[test]
    fn play_session_installs_mesh_queries_atomically() {
        let mut session = crate::PlaySession::new(&scene(), [0.; 3]).unwrap();
        session.set_mesh_colliders(&[1]).unwrap();
        assert!(session.set_mesh_colliders(&[3]).is_err());
        let hit = session
            .raycast_colliders([0.5, 0.5, 0.], [0., 0., 1.], 10., false, None)
            .unwrap()
            .unwrap();
        assert_eq!(hit.object, 1);
        session.set_mesh_colliders(&[]).unwrap();
        assert!(session
            .raycast_colliders([0.5, 0.5, 0.], [0., 0., 1.], 10., false, None)
            .unwrap()
            .is_none());
    }

    #[test]
    fn session_spherecast_combines_boxes_and_meshes() {
        let mut scene = scene();
        scene.objects.push(SceneObject {
            id: 3,
            parent: None,
            mesh: None,
            material: None,
            name: "Box".into(),
            transform: Transform {
                position: [0.5, 0.5, 1.],
                ..Default::default()
            },
        });
        let collider = crate::BoxCollider {
            object: 3,
            half_extents: [0.1; 3],
            trigger: true,
            body: None,
        };
        let mut play =
            crate::PlaySession::new_with_colliders(&scene, [0.; 3], &[collider]).unwrap();
        play.set_mesh_colliders(&[1, 2]).unwrap();
        let cast = |triggers, exclude| {
            play.spherecast_colliders([0.5, 0.5, 0.], 0.2, [0., 0., 1.], 10., triggers, exclude)
                .unwrap()
                .unwrap()
        };
        assert_eq!(cast(true, None).object, 3);
        assert!((cast(true, None).distance - 0.7).abs() < 1e-4);
        assert_eq!(cast(false, None).object, 1);
        assert_eq!(cast(true, Some(1)).object, 3);
        assert_eq!(cast(true, Some(3)).object, 1);
    }
}
