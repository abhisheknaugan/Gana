use crate::{CollisionWorld, MeshCollision, TerrainCollision};
pub use gana_core::Buoyancy;
use std::collections::BTreeMap;

type V = [f32; 3];

fn dot(a: V, b: V) -> f32 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn add_scaled(a: V, b: V, scale: f32) -> V {
    std::array::from_fn(|i| a[i] + b[i] * scale)
}

fn static_contact(body: &mut DynamicBox, normal: V) {
    let inward = dot(body.velocity, normal).min(0.);
    let impulse = -(1. + body.restitution) * inward;
    body.velocity = add_scaled(body.velocity, normal, impulse);
    let tangent = add_scaled(body.velocity, normal, -dot(body.velocity, normal));
    let speed = dot(tangent, tangent).sqrt();
    if speed > 1e-6 {
        body.velocity = add_scaled(
            body.velocity,
            tangent,
            -(body.friction * impulse / speed).min(1.),
        );
    }
}

/// A translating world-axis-aligned box. Position is its center.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DynamicBox {
    pub id: u64,
    pub position: V,
    pub velocity: V,
    pub half_extents: V,
    pub mass: f32,
    pub restitution: f32,
    pub friction: f32,
}

/// A fixed distance between the centers of two dynamic boxes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DistanceJoint {
    pub a: u64,
    pub b: u64,
    pub distance: f32,
}

impl DynamicBox {
    fn validate(&self) -> Result<(), String> {
        if self.id == 0
            || self
                .position
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 1e6)
            || self
                .velocity
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 1e4)
            || self
                .half_extents
                .iter()
                .any(|v| !(0.001..=1000.).contains(v))
            || !(0.001..=1e6).contains(&self.mass)
            || !(0. ..=1.).contains(&self.restitution)
            || !(0. ..=2.).contains(&self.friction)
        {
            return Err("Invalid dynamic box".into());
        }
        Ok(())
    }
}

/// Small translational box solver. Static geometry is supplied separately.
/// Dynamic pairs use discrete contacts, so fast boxes can pass through each other.
#[derive(Clone, Debug)]
pub struct BoxDynamics {
    bodies: BTreeMap<u64, DynamicBox>,
    joints: BTreeMap<(u64, u64), DistanceJoint>,
    gravity: V,
    buoyancy: BTreeMap<u64, Buoyancy>,
}

impl Default for BoxDynamics {
    fn default() -> Self {
        Self {
            bodies: BTreeMap::new(),
            joints: BTreeMap::new(),
            gravity: [0., -20., 0.],
            buoyancy: BTreeMap::new(),
        }
    }
}

impl BoxDynamics {
    pub fn set_gravity(&mut self, gravity: V) -> Result<(), String> {
        if gravity.iter().any(|v| !v.is_finite() || v.abs() > 1000.) {
            return Err("Invalid gravity".into());
        }
        self.gravity = gravity;
        Ok(())
    }

    pub fn insert(&mut self, body: DynamicBox) -> Result<(), String> {
        body.validate()?;
        if self.bodies.len() >= 1024 || self.bodies.contains_key(&body.id) {
            return Err("Dynamic box limit reached or duplicate ID".into());
        }
        self.bodies.insert(body.id, body);
        Ok(())
    }

    pub fn set_buoyancy(&mut self, id: u64, settings: Option<Buoyancy>) -> Result<(), String> {
        if !self.bodies.contains_key(&id) {
            return Err("Unknown dynamic box".into());
        }
        if let Some(settings) = settings {
            settings.validate()?;
            self.buoyancy.insert(id, settings);
        } else {
            self.buoyancy.remove(&id);
        }
        Ok(())
    }

    pub(crate) fn has_buoyancy(&self) -> bool {
        !self.buoyancy.is_empty()
    }

    pub fn body(&self, id: u64) -> Option<&DynamicBox> {
        self.bodies.get(&id)
    }

    pub(crate) fn bodies(&self) -> impl Iterator<Item = &DynamicBox> {
        self.bodies.values()
    }

    pub fn remove(&mut self, id: u64) -> Option<DynamicBox> {
        self.joints.retain(|&(a, b), _| a != id && b != id);
        self.buoyancy.remove(&id);
        self.bodies.remove(&id)
    }

    pub fn add_distance_joint(&mut self, mut joint: DistanceJoint) -> Result<(), String> {
        if joint.a == joint.b
            || !self.bodies.contains_key(&joint.a)
            || !self.bodies.contains_key(&joint.b)
            || !(0.001..=1e6).contains(&joint.distance)
            || self.joints.len() >= 1024
        {
            return Err("Invalid distance joint".into());
        }
        if joint.a > joint.b {
            std::mem::swap(&mut joint.a, &mut joint.b);
        }
        let key = (joint.a, joint.b);
        if self.joints.contains_key(&key) {
            return Err("Duplicate distance joint".into());
        }
        self.joints.insert(key, joint);
        Ok(())
    }

    pub fn remove_distance_joint(&mut self, a: u64, b: u64) -> Option<DistanceJoint> {
        self.joints.remove(&(a.min(b), a.max(b)))
    }

    /// Advance atomically. Static colliders must exclude the dynamic bodies.
    pub fn step(&mut self, static_world: &CollisionWorld, dt: f32) -> Result<(), String> {
        self.step_internal(static_world, None, None, dt, None)
    }

    /// Include cached heightfield surfaces in the contact approximation.
    pub fn step_with_terrain(
        &mut self,
        static_world: &CollisionWorld,
        terrain: &TerrainCollision,
        dt: f32,
    ) -> Result<(), String> {
        self.step_internal(static_world, Some(terrain), None, dt, None)
    }

    /// Sample water at the bottom center of each buoyant box before integration.
    pub fn step_with_water(
        &mut self,
        static_world: &CollisionWorld,
        terrain: &TerrainCollision,
        dt: f32,
        water: &dyn Fn(V) -> Result<Option<gana_core::WaterHit>, String>,
    ) -> Result<(), String> {
        self.step_internal(
            static_world,
            Some(terrain),
            None,
            dt,
            Some(&|bottom, top| {
                let Some(hit) = water(bottom)? else {
                    return Ok(0.);
                };
                if !hit.surface.iter().all(|v| v.is_finite()) {
                    return Err("Invalid water surface".into());
                }
                Ok(((hit.surface[1] - bottom[1]) / (top[1] - bottom[1])).clamp(0., 1.))
            }),
        )
    }

    /// Sample the fraction of each box's vertical center segment in water.
    pub fn step_with_water_segments(
        &mut self,
        static_world: &CollisionWorld,
        terrain: &TerrainCollision,
        dt: f32,
        water: &dyn Fn(V, V) -> Result<f32, String>,
    ) -> Result<(), String> {
        self.step_internal(static_world, Some(terrain), None, dt, Some(water))
    }

    /// Advance against the complete static scene and optional water sampling.
    pub fn step_with_scene(
        &mut self,
        static_world: &CollisionWorld,
        terrain: &TerrainCollision,
        meshes: &MeshCollision,
        dt: f32,
        water: Option<&dyn Fn(V, V) -> Result<f32, String>>,
    ) -> Result<(), String> {
        self.step_internal(static_world, Some(terrain), Some(meshes), dt, water)
    }

    fn step_internal(
        &mut self,
        static_world: &CollisionWorld,
        terrain: Option<&TerrainCollision>,
        meshes: Option<&MeshCollision>,
        dt: f32,
        water: Option<&dyn Fn(V, V) -> Result<f32, String>>,
    ) -> Result<(), String> {
        if !(0.00001..=0.1).contains(&dt) {
            return Err("Invalid dynamics step".into());
        }
        let mut bodies: Vec<_> = self.bodies.values().copied().collect();
        for body in &mut bodies {
            if let (Some(settings), Some(water)) = (self.buoyancy.get(&body.id), water) {
                let mut bottom = body.position;
                bottom[1] -= body.half_extents[1];
                let mut top = body.position;
                top[1] += body.half_extents[1];
                let submerged = water(bottom, top)?;
                if !(0. ..=1.).contains(&submerged) {
                    return Err("Invalid submerged fraction".into());
                }
                body.velocity = add_scaled(
                    body.velocity,
                    self.gravity,
                    -settings.density_ratio * submerged * dt,
                );
                let damping = (-settings.drag * submerged * dt).exp();
                body.velocity = body.velocity.map(|v| v * damping);
            }
            body.velocity = add_scaled(body.velocity, self.gravity, dt);
            let mut remaining = dt;
            for _ in 0..4 {
                let speed = dot(body.velocity, body.velocity).sqrt();
                if speed < 1e-6 || remaining <= 1e-6 {
                    break;
                }
                let direction = body.velocity.map(|v| v / speed);
                let distance = speed * remaining;
                let mut hit = static_world.cast_box(
                    body.position,
                    body.half_extents,
                    direction,
                    distance,
                    false,
                    None,
                )?;
                if let Some(terrain) = terrain {
                    if let Some(ground) = terrain.cast_box(
                        body.position,
                        body.half_extents,
                        direction,
                        distance,
                        None,
                    )? {
                        if hit.is_none_or(|h| {
                            (ground.distance, ground.object) < (h.distance, h.object)
                        }) {
                            hit = Some(ground);
                        }
                    }
                }
                if let Some(meshes) = meshes {
                    if let Some(mesh) = meshes.cast_box(
                        body.position,
                        body.half_extents,
                        direction,
                        distance,
                        None,
                    )? {
                        if hit.is_none_or(|h| (mesh.distance, mesh.object) < (h.distance, h.object))
                        {
                            hit = Some(mesh);
                        }
                    }
                }
                let Some(hit) = hit else {
                    body.position = add_scaled(body.position, direction, distance);
                    break;
                };
                let travel = (hit.distance - 0.001).max(0.);
                body.position = add_scaled(body.position, direction, travel);
                remaining = (remaining - travel / speed).max(0.);
                static_contact(body, hit.normal);
            }
        }
        // Build candidate pairs with a sweep along X, then solve in stable ID order.
        let mut order: Vec<_> = (0..bodies.len()).collect();
        let mut pairs = Vec::new();
        for _ in 0..4 {
            order.sort_unstable_by(|&a, &b| {
                (bodies[a].position[0] - bodies[a].half_extents[0])
                    .total_cmp(&(bodies[b].position[0] - bodies[b].half_extents[0]))
                    .then(a.cmp(&b))
            });
            pairs.clear();
            for (n, &a) in order.iter().enumerate() {
                let max_x = bodies[a].position[0] + bodies[a].half_extents[0];
                for &b in &order[n + 1..] {
                    if bodies[b].position[0] - bodies[b].half_extents[0] >= max_x {
                        break;
                    }
                    if (1..3).all(|k| {
                        (bodies[a].position[k] - bodies[b].position[k]).abs()
                            < bodies[a].half_extents[k] + bodies[b].half_extents[k]
                    }) {
                        pairs.push((a.min(b), a.max(b)));
                    }
                }
            }
            pairs.sort_unstable();
            for &(i, j) in &pairs {
                let (left, right) = bodies.split_at_mut(j);
                let a = &mut left[i];
                let b = &mut right[0];
                let delta: V = std::array::from_fn(|k| a.position[k] - b.position[k]);
                let depth: V =
                    std::array::from_fn(|k| a.half_extents[k] + b.half_extents[k] - delta[k].abs());
                if depth.iter().any(|v| *v <= 0.) {
                    continue;
                }
                let axis = (0..3)
                    .min_by(|&x, &y| depth[x].total_cmp(&depth[y]))
                    .unwrap();
                let mut normal = [0.; 3];
                normal[axis] = if delta[axis] < 0. { -1. } else { 1. };
                let ia = 1. / a.mass;
                let ib = 1. / b.mass;
                let correction = (depth[axis] - 0.0001).max(0.) / (ia + ib);
                a.position = add_scaled(a.position, normal, correction * ia);
                b.position = add_scaled(b.position, normal, -correction * ib);
                let relative: V = std::array::from_fn(|k| a.velocity[k] - b.velocity[k]);
                let inward = dot(relative, normal);
                if inward >= 0. {
                    continue;
                }
                let impulse = -(1. + a.restitution.min(b.restitution)) * inward / (ia + ib);
                a.velocity = add_scaled(a.velocity, normal, impulse * ia);
                b.velocity = add_scaled(b.velocity, normal, -impulse * ib);
                let tangent = add_scaled(relative, normal, -inward);
                let speed = dot(tangent, tangent).sqrt();
                if speed > 1e-6 {
                    let friction = (a.friction.min(b.friction) * impulse).min(speed / (ia + ib));
                    a.velocity = add_scaled(a.velocity, tangent, -friction * ia / speed);
                    b.velocity = add_scaled(b.velocity, tangent, friction * ib / speed);
                }
            }
            for joint in self.joints.values() {
                let i = bodies.binary_search_by_key(&joint.a, |b| b.id).unwrap();
                let j = bodies.binary_search_by_key(&joint.b, |b| b.id).unwrap();
                let (left, right) = bodies.split_at_mut(j);
                let (a, b) = (&mut left[i], &mut right[0]);
                let delta: V = std::array::from_fn(|k| a.position[k] - b.position[k]);
                let length = dot(delta, delta).sqrt();
                let normal = if length > 1e-6 {
                    delta.map(|v| v / length)
                } else {
                    [1., 0., 0.]
                };
                let ia = 1. / a.mass;
                let ib = 1. / b.mass;
                let correction = (length - joint.distance) / (ia + ib);
                a.position = add_scaled(a.position, normal, -correction * ia);
                b.position = add_scaled(b.position, normal, correction * ib);
                let relative = std::array::from_fn(|k| a.velocity[k] - b.velocity[k]);
                let impulse = -dot(relative, normal) / (ia + ib);
                a.velocity = add_scaled(a.velocity, normal, impulse * ia);
                b.velocity = add_scaled(b.velocity, normal, -impulse * ib);
            }
        }
        for body in &bodies {
            body.validate()?;
        }
        for body in bodies {
            self.bodies.insert(body.id, body);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BoxCollider;
    use gana_core::{Scene, SceneObject, Transform};

    fn body(id: u64, position: V, velocity: V) -> DynamicBox {
        DynamicBox {
            id,
            position,
            velocity,
            half_extents: [0.5; 3],
            mass: 1.,
            restitution: 0.,
            friction: 0.5,
        }
    }

    #[test]
    fn water_drag_and_failed_samples_are_atomic() {
        let mut dynamics = BoxDynamics::default();
        dynamics.set_gravity([0.; 3]).unwrap();
        dynamics.insert(body(1, [0.; 3], [4., 0., 0.])).unwrap();
        let settings = Buoyancy {
            density_ratio: 1.,
            drag: 10.,
        };
        dynamics.set_buoyancy(1, Some(settings)).unwrap();
        let before = *dynamics.body(1).unwrap();
        let world = CollisionWorld::default();
        let terrain = TerrainCollision::new(&Scene::default()).unwrap();
        assert!(dynamics
            .step_with_water(&world, &terrain, 0.1, &|_| Err("sample failed".into()))
            .is_err());
        assert_eq!(*dynamics.body(1).unwrap(), before);
        dynamics
            .step_with_water(&world, &terrain, 0.1, &|_| {
                Ok(Some(gana_core::WaterHit {
                    object: 9,
                    surface: [0., 1., 0.],
                    normal: [0., 1., 0.],
                    depth: 1.5,
                }))
            })
            .unwrap();
        assert!(dynamics.body(1).unwrap().velocity[0] < 2.);
        assert!(dynamics.set_buoyancy(99, Some(settings)).is_err());
        dynamics.remove(1);
        assert!(!dynamics.has_buoyancy());
    }

    #[test]
    fn distance_joints_preserve_length_and_are_removed_with_bodies() {
        let mut dynamics = BoxDynamics::default();
        dynamics.set_gravity([0.; 3]).unwrap();
        dynamics.insert(body(1, [0.; 3], [0.; 3])).unwrap();
        dynamics
            .insert(body(2, [4., 0., 0.], [2., 0., 0.]))
            .unwrap();
        let joint = DistanceJoint {
            a: 2,
            b: 1,
            distance: 3.,
        };
        dynamics.add_distance_joint(joint).unwrap();
        assert!(dynamics.add_distance_joint(joint).is_err());
        assert!(dynamics
            .add_distance_joint(DistanceJoint {
                a: 1,
                b: 9,
                distance: 1.
            })
            .is_err());
        dynamics.step(&CollisionWorld::default(), 1. / 60.).unwrap();
        let a = dynamics.body(1).unwrap();
        let b = dynamics.body(2).unwrap();
        assert!((b.position[0] - a.position[0] - 3.).abs() < 0.001);
        assert!((b.velocity[0] - a.velocity[0]).abs() < 0.001);
        dynamics.remove(1);
        assert!(dynamics.remove_distance_joint(1, 2).is_none());
    }

    #[test]
    fn fast_box_cannot_cross_a_terrain_ridge() {
        use gana_core::{HeightField, MeshAsset, TerrainAsset};
        let heights = (0..25).map(|i| if i % 5 == 2 { 3. } else { 0. }).collect();
        let field = HeightField::new(5, 5, 1., heights).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Ridge".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Ridge".into(),
            transform: Transform::default(),
        });
        let terrain = TerrainCollision::new(&scene).unwrap();
        let mut dynamics = BoxDynamics::default();
        dynamics.set_gravity([0.; 3]).unwrap();
        let mut fast = body(2, [-2., 2., 0.], [80., 0., 0.]);
        fast.friction = 0.;
        dynamics.insert(fast).unwrap();
        dynamics
            .step_with_terrain(&CollisionWorld::default(), &terrain, 0.05)
            .unwrap();
        let result = dynamics.body(2).unwrap();
        assert!(result.position[0] < 1., "{result:?}");
        assert!(result.velocity[1] > 0., "{result:?}");
    }

    #[test]
    fn falling_box_lands_on_static_floor() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Floor".into(),
            transform: Transform {
                position: [0., -0.5, 0.],
                ..Default::default()
            },
        });
        let mut world = CollisionWorld::default();
        world
            .sync(
                &scene,
                &[BoxCollider {
                    object: 1,
                    half_extents: [10., 0.5, 10.],
                    trigger: false,
                    body: None,
                }],
            )
            .unwrap();
        let mut dynamics = BoxDynamics::default();
        dynamics.insert(body(1, [0., 3., 0.], [0.; 3])).unwrap();
        for _ in 0..120 {
            dynamics.step(&world, 1. / 60.).unwrap();
        }
        let landed = dynamics.body(1).unwrap();
        assert!((landed.position[1] - 0.5).abs() < 0.01);
        assert!(landed.velocity[1].abs() < 0.01);
    }

    #[test]
    fn dynamic_contacts_transfer_momentum_and_validate_atomically() {
        let world = CollisionWorld::default();
        let mut dynamics = BoxDynamics::default();
        dynamics.set_gravity([0.; 3]).unwrap();
        let mut a = body(1, [-0.55, 0., 0.], [1., 0., 0.]);
        let mut b = body(2, [0.55, 0., 0.], [-1., 0., 0.]);
        a.restitution = 1.;
        b.restitution = 1.;
        dynamics.insert(a).unwrap();
        dynamics.insert(b).unwrap();
        assert!(dynamics.insert(a).is_err());
        for _ in 0..10 {
            dynamics.step(&world, 1. / 60.).unwrap();
        }
        assert!(dynamics.body(1).unwrap().velocity[0] < -0.99);
        assert!(dynamics.body(2).unwrap().velocity[0] > 0.99);
        let before = *dynamics.body(1).unwrap();
        assert!(dynamics.step(&world, f32::NAN).is_err());
        assert_eq!(*dynamics.body(1).unwrap(), before);
        assert!(dynamics.set_gravity([f32::NAN; 3]).is_err());
    }

    #[test]
    #[ignore = "manual release benchmark"]
    fn separated_dynamic_boxes_benchmark() {
        let mut dynamics = BoxDynamics::default();
        dynamics.set_gravity([0.; 3]).unwrap();
        for id in 1..=1024 {
            dynamics
                .insert(body(id, [id as f32 * 3., 0., 0.], [0.; 3]))
                .unwrap();
        }
        let world = CollisionWorld::default();
        let start = std::time::Instant::now();
        for _ in 0..50 {
            dynamics.step(&world, 1. / 60.).unwrap();
        }
        println!(
            "1024 separated dynamic boxes, mean step: {:?}",
            start.elapsed() / 50
        );
    }
}
