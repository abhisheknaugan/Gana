pub use gana_core::BoxCollider;
use gana_core::{Affine, Scene};
use std::collections::{HashMap, HashSet};

type V = [f32; 3];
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColliderHit {
    pub object: u64,
    pub position: V,
    pub normal: V,
    pub distance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxCastHit {
    pub object: u64,
    /// World-space center of the moving box at impact.
    pub center: V,
    pub normal: V,
    pub distance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TriggerEvent {
    pub trigger: u64,
    pub other: u64,
    pub entered: bool,
}

#[derive(Clone)]
struct Shape {
    spec: BoxCollider,
    world: Affine,
    inverse: Affine,
    normal: Affine,
    edges: [V; 3],
    bounds: [V; 2],
}

impl Shape {
    fn overlaps(&self, other: &Self) -> bool {
        let faces = |e: [V; 3]| [cross(e[1], e[2]), cross(e[2], e[0]), cross(e[0], e[1])];
        let axes = faces(self.edges)
            .into_iter()
            .chain(faces(other.edges))
            .chain(
                self.edges
                    .into_iter()
                    .flat_map(|a| other.edges.map(|b| cross(a, b))),
            );
        let delta = sub(other.world.translation, self.world.translation);
        for axis in axes {
            let norm = dot(axis, axis).sqrt();
            if norm < 1e-8 {
                continue;
            }
            let radius = |edges: [V; 3]| edges.into_iter().map(|e| dot(e, axis).abs()).sum::<f32>();
            if dot(delta, axis).abs() > radius(self.edges) + radius(other.edges) + 1e-5 * norm {
                return false;
            }
        }
        true
    }
}

/// Static boxes and trigger overlap tracking. Call sync after scene transforms change.
#[derive(Default)]
pub struct CollisionWorld {
    shapes: Vec<Shape>,
    overlaps: HashSet<(u64, u64)>,
}

impl CollisionWorld {
    pub(crate) fn dynamic_trigger_overlaps(
        &self,
        dynamic: &CollisionWorld,
    ) -> Result<HashSet<(u64, u64)>, String> {
        let mut overlaps = HashSet::new();
        for body in &dynamic.shapes {
            for trigger in self.candidates(body.bounds) {
                if trigger.spec.trigger && trigger.overlaps(body) {
                    overlaps.insert((trigger.spec.object, body.spec.object));
                    if overlaps.len() > 65_536 {
                        return Err("Too many dynamic trigger overlaps".into());
                    }
                }
            }
        }
        Ok(overlaps)
    }

    pub(crate) fn dynamic_queries(bodies: &crate::BoxDynamics) -> Self {
        let mut shapes: Vec<_> = bodies
            .bodies()
            .map(|body| {
                let world = Affine {
                    translation: body.position,
                    ..Affine::default()
                };
                let inverse = Affine {
                    translation: body.position.map(|v| -v),
                    ..Affine::default()
                };
                let edges = std::array::from_fn(|i| {
                    let mut edge = [0.; 3];
                    edge[i] = body.half_extents[i];
                    edge
                });
                Shape {
                    spec: BoxCollider {
                        object: body.id,
                        half_extents: body.half_extents,
                        trigger: false,
                        body: None,
                    },
                    world,
                    inverse,
                    normal: Affine::default(),
                    edges,
                    bounds: [
                        sub(body.position, body.half_extents),
                        std::array::from_fn(|i| body.position[i] + body.half_extents[i]),
                    ],
                }
            })
            .collect();
        shapes.sort_by(|a, b| {
            a.bounds[0][0]
                .total_cmp(&b.bounds[0][0])
                .then(a.spec.object.cmp(&b.spec.object))
        });
        Self {
            shapes,
            overlaps: HashSet::new(),
        }
    }

    // Shapes are sorted by their minimum X coordinate during sync.
    fn candidates(&self, bounds: [V; 2]) -> impl Iterator<Item = &Shape> {
        self.shapes
            .iter()
            .take_while(move |shape| shape.bounds[0][0] <= bounds[1][0])
            .filter(move |shape| {
                (0..3).all(|axis| {
                    shape.bounds[1][axis] >= bounds[0][axis]
                        && shape.bounds[0][axis] <= bounds[1][axis]
                })
            })
    }

    fn sweep_bounds(center: V, half: V, direction: V, distance: f32) -> [V; 2] {
        let end: V = std::array::from_fn(|i| center[i] + direction[i] * distance);
        [
            std::array::from_fn(|i| center[i].min(end[i]) - half[i]),
            std::array::from_fn(|i| center[i].max(end[i]) + half[i]),
        ]
    }

    pub fn sync(
        &mut self,
        scene: &Scene,
        colliders: &[BoxCollider],
    ) -> Result<Vec<TriggerEvent>, String> {
        if colliders.len() > 4096 {
            return Err("Too many box colliders".into());
        }
        let transforms = scene.world_transforms()?;
        let objects: HashMap<_, _> = scene
            .objects
            .iter()
            .zip(transforms)
            .map(|(o, w)| (o.id, w))
            .collect();
        let mut seen = HashSet::new();
        let mut shapes = Vec::with_capacity(colliders.len());
        for &spec in colliders {
            if !seen.insert(spec.object)
                || spec
                    .half_extents
                    .iter()
                    .any(|v| !(0.001..=1000.).contains(v))
            {
                return Err("Invalid or duplicate box collider".into());
            }
            let world = *objects.get(&spec.object).ok_or("Collider object missing")?;
            let inverse = world.inverse().ok_or("Singular collider transform")?;
            let normal = world
                .normal_transform()
                .ok_or("Invalid collider normal transform")?;
            let edges: [V; 3] =
                std::array::from_fn(|i| world.basis[i].map(|v| v * spec.half_extents[i]));
            let extent: V = std::array::from_fn(|i| edges.iter().map(|e| e[i].abs()).sum());
            let bounds = [
                sub(world.translation, extent),
                std::array::from_fn(|i| world.translation[i] + extent[i]),
            ];
            if !bounds.iter().flatten().all(|v| v.is_finite()) {
                return Err("Collider bounds overflow".into());
            }
            shapes.push(Shape {
                spec,
                world,
                inverse,
                normal,
                edges,
                bounds,
            });
        }
        shapes.sort_by(|a, b| {
            a.bounds[0][0]
                .total_cmp(&b.bounds[0][0])
                .then(a.spec.object.cmp(&b.spec.object))
        });
        let mut overlaps = HashSet::new();
        for (i, a) in shapes.iter().enumerate() {
            for b in &shapes[i + 1..] {
                if b.bounds[0][0] > a.bounds[1][0] {
                    break;
                }
                if !(a.spec.trigger || b.spec.trigger)
                    || (1..3)
                        .any(|k| a.bounds[0][k] > b.bounds[1][k] || b.bounds[0][k] > a.bounds[1][k])
                    || !a.overlaps(b)
                {
                    continue;
                }
                if a.spec.trigger {
                    overlaps.insert((a.spec.object, b.spec.object));
                }
                if b.spec.trigger {
                    overlaps.insert((b.spec.object, a.spec.object));
                }
            }
        }
        let mut events: Vec<_> = overlaps
            .difference(&self.overlaps)
            .map(|&(trigger, other)| TriggerEvent {
                trigger,
                other,
                entered: true,
            })
            .chain(
                self.overlaps
                    .difference(&overlaps)
                    .map(|&(trigger, other)| TriggerEvent {
                        trigger,
                        other,
                        entered: false,
                    }),
            )
            .collect();
        events.sort_by_key(|e| (e.trigger, e.other, e.entered));
        self.shapes = shapes;
        self.overlaps = overlaps;
        Ok(events)
    }

    /// Sweep a world-axis-aligned box against the transformed static boxes.
    pub fn cast_box(
        &self,
        center: V,
        half_extents: V,
        direction: V,
        max_distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Option<BoxCastHit>, String> {
        let length = dot(direction, direction).sqrt();
        if !center.iter().chain(&direction).all(|v| v.is_finite())
            || !length.is_finite()
            || length < 1e-8
            || half_extents.iter().any(|v| !(0.001..=1000.).contains(v))
            || !max_distance.is_finite()
            || max_distance < 0.
        {
            return Err("Invalid box cast".into());
        }
        let direction = direction.map(|v| v / length);
        let unit = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        let mut best: Option<BoxCastHit> = None;
        let bounds = Self::sweep_bounds(center, half_extents, direction, max_distance);
        for shape in self.candidates(bounds) {
            if (!include_triggers && shape.spec.trigger) || exclude == Some(shape.spec.object) {
                continue;
            }
            let e = shape.edges;
            let faces = [cross(e[1], e[2]), cross(e[2], e[0]), cross(e[0], e[1])];
            let axes = unit
                .into_iter()
                .chain(faces)
                .chain(unit.into_iter().flat_map(|a| e.map(|b| cross(a, b))));
            let delta = sub(center, shape.world.translation);
            let mut enter = 0f32;
            let mut exit = best.map_or(max_distance, |h| h.distance);
            let mut normal = direction.map(|v| -v);
            let mut contact_normal = normal;
            let mut penetration = f32::INFINITY;
            let mut valid = true;
            for axis in axes {
                let norm = dot(axis, axis).sqrt();
                if norm < 1e-8 {
                    continue;
                }
                let radius = (0..3).map(|i| half_extents[i] * axis[i].abs()).sum::<f32>()
                    + e.into_iter().map(|v| dot(v, axis).abs()).sum::<f32>();
                let d = dot(direction, axis);
                let offset = dot(delta, axis);
                let depth = (radius - offset.abs()) / norm;
                if depth < penetration {
                    penetration = depth;
                    let sign = if offset > 0. {
                        1.
                    } else if offset < 0. || d > 0. {
                        -1.
                    } else {
                        1.
                    };
                    contact_normal = axis.map(|v| v * sign / norm);
                }
                if d.abs() < 1e-8 * norm {
                    if offset.abs() > radius {
                        valid = false;
                        break;
                    }
                    continue;
                }
                let a = (-radius - offset) / d;
                let b = (radius - offset) / d;
                let near = a.min(b);
                if near > enter {
                    enter = near;
                    normal = axis.map(|v| v * if d > 0. { -1. / norm } else { 1. / norm });
                }
                exit = exit.min(a.max(b));
                if enter > exit {
                    valid = false;
                    break;
                }
            }
            if enter == 0. && dot(direction, contact_normal) >= -1e-6 {
                continue;
            }
            if enter == 0. {
                normal = contact_normal;
            }
            if valid
                && best.is_none_or(|h| {
                    enter < h.distance || (enter == h.distance && shape.spec.object < h.object)
                })
            {
                best = Some(BoxCastHit {
                    object: shape.spec.object,
                    distance: enter,
                    normal,
                    center: std::array::from_fn(|i| center[i] + direction[i] * enter),
                });
            }
        }
        Ok(best)
    }

    pub fn raycast(
        &self,
        origin: V,
        direction: V,
        max_distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Option<ColliderHit>, String> {
        let length = dot(direction, direction).sqrt();
        if !origin.iter().chain(&direction).all(|v| v.is_finite())
            || !length.is_finite()
            || length < 1e-8
            || !max_distance.is_finite()
            || max_distance < 0.
        {
            return Err("Invalid collider ray".into());
        }
        let direction = direction.map(|v| v / length);
        let mut best: Option<ColliderHit> = None;
        let bounds = Self::sweep_bounds(origin, [0.; 3], direction, max_distance);
        for shape in self.candidates(bounds) {
            if (!include_triggers && shape.spec.trigger) || exclude == Some(shape.spec.object) {
                continue;
            }
            let o = shape.inverse.point(origin);
            let d = shape.inverse.vector(direction);
            let mut enter = 0f32;
            let mut exit = best.map_or(max_distance, |h| h.distance);
            let mut normal = direction.map(|v| -v);
            let mut valid = true;
            for axis in 0..3 {
                let h = shape.spec.half_extents[axis];
                if d[axis].abs() < 1e-10 {
                    if o[axis] < -h || o[axis] > h {
                        valid = false;
                        break;
                    }
                } else {
                    let a = (-h - o[axis]) / d[axis];
                    let b = (h - o[axis]) / d[axis];
                    let near = a.min(b);
                    if near > enter {
                        enter = near;
                        let mut n = [0.; 3];
                        n[axis] = if d[axis] > 0. { -1. } else { 1. };
                        let n = shape.normal.vector(n);
                        let len = dot(n, n).sqrt();
                        normal = n.map(|v| v / len);
                    }
                    exit = exit.min(a.max(b));
                    if enter > exit {
                        valid = false;
                        break;
                    }
                }
            }
            if valid
                && best.is_none_or(|h| {
                    enter < h.distance || (enter == h.distance && shape.spec.object < h.object)
                })
            {
                best = Some(ColliderHit {
                    object: shape.spec.object,
                    distance: enter,
                    normal,
                    position: std::array::from_fn(|i| origin[i] + direction[i] * enter),
                });
            }
        }
        Ok(best)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{SceneObject, Transform};

    fn scene() -> Scene {
        let mut scene = Scene::default();
        for (id, x) in [(1, 0.), (2, 1.5), (3, 8.)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Box {id}"),
                transform: Transform {
                    position: [x, 0., 0.],
                    ..Default::default()
                },
            });
        }
        scene
    }

    #[test]
    fn box_rays_and_trigger_transitions_follow_transforms() {
        let mut scene = scene();
        scene.objects[0].transform.scale = [2., 1., 1.];
        scene.objects[0].transform.rotation[1] = 30.;
        let specs = [
            BoxCollider {
                object: 1,
                half_extents: [1.; 3],
                trigger: true,
                body: None,
            },
            BoxCollider {
                object: 2,
                half_extents: [0.5; 3],
                trigger: false,
                body: None,
            },
            BoxCollider {
                object: 3,
                half_extents: [0.5; 3],
                trigger: false,
                body: None,
            },
        ];
        let mut world = CollisionWorld::default();
        assert_eq!(
            world.sync(&scene, &specs).unwrap(),
            vec![TriggerEvent {
                trigger: 1,
                other: 2,
                entered: true
            }]
        );
        assert!(world.sync(&scene, &specs).unwrap().is_empty());
        let hit = world
            .raycast([8., 0., -4.], [0., 0., 2.], 10., false, None)
            .unwrap()
            .unwrap();
        assert_eq!(hit.object, 3);
        assert!((hit.distance - 3.5).abs() < 0.001);
        assert_eq!(hit.normal, [0., 0., -1.]);
        assert!(world
            .raycast([0., 0., -4.], [0., 0., 1.], 8., false, None)
            .unwrap()
            .is_none());
        assert_eq!(
            world
                .raycast([0., 0., -4.], [0., 0., 1.], 8., true, None)
                .unwrap()
                .unwrap()
                .object,
            1
        );
        scene.objects[1].transform.position[0] = 20.;
        assert_eq!(
            world.sync(&scene, &specs).unwrap(),
            vec![TriggerEvent {
                trigger: 1,
                other: 2,
                entered: false
            }]
        );
        assert!(world.sync(&scene, &[specs[0], specs[0]]).is_err());
        assert!(world.raycast([0.; 3], [0.; 3], 1., true, None).is_err());
    }

    #[test]
    fn swept_boxes_hit_at_the_first_contact() {
        let scene = scene();
        let mut world = CollisionWorld::default();
        world
            .sync(
                &scene,
                &[BoxCollider {
                    object: 3,
                    half_extents: [0.5; 3],
                    trigger: false,
                    body: None,
                }],
            )
            .unwrap();
        let hit = world
            .cast_box([4., 0., 0.], [0.5; 3], [2., 0., 0.], 10., false, None)
            .unwrap()
            .unwrap();
        assert_eq!(hit.object, 3);
        assert!((hit.distance - 3.).abs() < 0.001);
        assert_eq!(hit.center, [7., 0., 0.]);
        assert_eq!(hit.normal, [-1., 0., 0.]);
        assert!(world
            .cast_box([4., 2., 0.], [0.5; 3], [1., 0., 0.], 10., false, None)
            .unwrap()
            .is_none());
        assert!(world
            .cast_box([4., 0., 0.], [0.; 3], [1., 0., 0.], 10., false, None)
            .is_err());
        assert!(world
            .cast_box([4., 0., 0.], [0.5; 3], [1., 0., 0.], 10., false, Some(3))
            .unwrap()
            .is_none());
    }

    #[test]
    fn query_bounds_include_touching_rotated_boxes_and_skip_distant_shapes() {
        let mut scene = scene();
        scene.objects[1].transform.rotation[1] = 45.;
        let specs: Vec<_> = (1..=3)
            .map(|object| BoxCollider {
                object,
                half_extents: [0.5; 3],
                trigger: false,
                body: None,
            })
            .collect();
        let mut world = CollisionWorld::default();
        world.sync(&scene, &specs).unwrap();
        let bounds = CollisionWorld::sweep_bounds([1.5, 0., -2.], [0.; 3], [0., 0., 1.], 4.);
        let ids: Vec<_> = world
            .candidates(bounds)
            .map(|shape| shape.spec.object)
            .collect();
        assert_eq!(ids, vec![2]);
        let hit = world
            .raycast([1.5, 0., -2.], [0., 0., 1.], 4., false, None)
            .unwrap()
            .unwrap();
        assert_eq!(hit.object, 2);
        assert!(hit.distance < 2.);
        assert_eq!(
            world
                .cast_box([8., 0., -3.], [0.5; 3], [0., 0., 1.], 4., false, None)
                .unwrap()
                .unwrap()
                .object,
            3
        );
    }

    #[test]
    #[ignore = "manual release benchmark"]
    fn collision_broadphase_benchmark() {
        let mut scene = Scene::default();
        let mut specs = Vec::new();
        for id in 1..=4096 {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Box {id}"),
                transform: Transform {
                    position: [id as f32 * 3., 0., 0.],
                    ..Default::default()
                },
            });
            specs.push(BoxCollider {
                object: id,
                half_extents: [0.5; 3],
                trigger: true,
                body: None,
            });
        }
        let mut world = CollisionWorld::default();
        let start = std::time::Instant::now();
        for _ in 0..20 {
            assert!(world.sync(&scene, &specs).unwrap().is_empty());
        }
        println!(
            "4096 separated box triggers, mean sync: {:?}",
            start.elapsed() / 20
        );
    }
}
