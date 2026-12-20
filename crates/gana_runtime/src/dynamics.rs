use crate::{CollisionWorld, TerrainCollision};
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
    gravity: V,
}

impl Default for BoxDynamics {
    fn default() -> Self {
        Self {
            bodies: BTreeMap::new(),
            gravity: [0., -20., 0.],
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

    pub fn body(&self, id: u64) -> Option<&DynamicBox> {
        self.bodies.get(&id)
    }

    pub(crate) fn bodies(&self) -> impl Iterator<Item = &DynamicBox> {
        self.bodies.values()
    }

    pub fn remove(&mut self, id: u64) -> Option<DynamicBox> {
        self.bodies.remove(&id)
    }

    /// Advance atomically. Static colliders must exclude the dynamic bodies.
    pub fn step(&mut self, static_world: &CollisionWorld, dt: f32) -> Result<(), String> {
        self.step_internal(static_world, None, dt)
    }

    /// Include cached heightfield surfaces in the contact approximation.
    pub fn step_with_terrain(
        &mut self,
        static_world: &CollisionWorld,
        terrain: &TerrainCollision,
        dt: f32,
    ) -> Result<(), String> {
        self.step_internal(static_world, Some(terrain), dt)
    }

    fn step_internal(
        &mut self,
        static_world: &CollisionWorld,
        terrain: Option<&TerrainCollision>,
        dt: f32,
    ) -> Result<(), String> {
        if !(0.00001..=0.1).contains(&dt) {
            return Err("Invalid dynamics step".into());
        }
        let mut bodies: Vec<_> = self.bodies.values().copied().collect();
        for body in &mut bodies {
            let old = body.position;
            body.velocity = add_scaled(body.velocity, self.gravity, dt);
            let mut remaining = dt;
            for _ in 0..4 {
                let speed = dot(body.velocity, body.velocity).sqrt();
                if speed < 1e-6 || remaining <= 1e-6 {
                    break;
                }
                let direction = body.velocity.map(|v| v / speed);
                let distance = speed * remaining;
                let Some(hit) = static_world.cast_box(
                    body.position,
                    body.half_extents,
                    direction,
                    distance,
                    false,
                    None,
                )?
                else {
                    body.position = add_scaled(body.position, direction, distance);
                    break;
                };
                let travel = (hit.distance - 0.001).max(0.);
                body.position = add_scaled(body.position, direction, travel);
                remaining = (remaining - travel / speed).max(0.);
                static_contact(body, hit.normal);
            }
            if let Some(terrain) = terrain {
                let [x, y, z] = body.position;
                let [hx, hy, hz] = body.half_extents;
                let ceiling = old[1] + hy + 0.01;
                let floor = y - hy - 0.001;
                let samples = [
                    (x, z),
                    (x - hx, z - hz),
                    (x - hx, z + hz),
                    (x + hx, z - hz),
                    (x + hx, z + hz),
                ];
                let contact = samples
                    .into_iter()
                    .filter_map(|(sx, sz)| terrain.surface(sx, sz, ceiling, floor))
                    .max_by(|a, b| a.0.total_cmp(&b.0));
                if let Some((height, normal)) = contact {
                    body.position[1] = height + hy + 0.001;
                    static_contact(body, normal);
                }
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
