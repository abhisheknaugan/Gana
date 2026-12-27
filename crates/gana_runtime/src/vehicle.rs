//! Fixed-step kinematic road vehicle using the scene's collision queries.
//!
//! The body uses a conservative world-aligned box and a bicycle steering model.
//! This is a gameplay controller, without tire, suspension or rigid-body dynamics.
use crate::PlaySession;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleConfig {
    pub half_extents: [f32; 3],
    pub wheelbase: f32,
    pub max_steer: f32,
    pub forward_speed: f32,
    pub reverse_speed: f32,
    pub acceleration: f32,
    pub braking: f32,
    pub rolling_drag: f32,
    pub gravity: f32,
    pub clearance: f32,
    pub step_height: f32,
    pub max_slope: f32,
}

impl Default for VehicleConfig {
    fn default() -> Self {
        Self {
            half_extents: [0.9, 0.55, 2.0],
            wheelbase: 2.7,
            max_steer: 0.65,
            forward_speed: 35.,
            reverse_speed: 8.,
            acceleration: 8.,
            braking: 18.,
            rolling_drag: 0.8,
            gravity: 9.81,
            clearance: 0.04,
            step_height: 0.3,
            max_slope: 0.75,
        }
    }
}

impl VehicleConfig {
    pub fn validate(self) -> Result<(), String> {
        let positive = [
            self.half_extents[0],
            self.half_extents[1],
            self.half_extents[2],
            self.wheelbase,
            self.max_steer,
            self.forward_speed,
            self.reverse_speed,
            self.acceleration,
            self.braking,
            self.rolling_drag,
            self.gravity,
            self.clearance,
            self.step_height,
            self.max_slope,
        ];
        if positive.iter().any(|v| !v.is_finite() || *v <= 0.)
            || self.max_steer >= std::f32::consts::FRAC_PI_2
            || self.max_slope >= std::f32::consts::FRAC_PI_2
        {
            return Err("Invalid vehicle configuration".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VehicleInput {
    /// Signed engine demand, from -1 (reverse) to 1 (forward).
    pub throttle: f32,
    pub brake: f32,
    /// Signed steering demand, from -1 to 1.
    pub steering: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleState {
    /// Local body center, in the same frame as the play session.
    pub position: [f32; 3],
    pub yaw: f32,
    pub speed: f32,
    pub vertical_speed: f32,
    pub grounded: bool,
    pub blocked: bool,
}

#[derive(Clone, Debug)]
pub struct VehicleController {
    config: VehicleConfig,
    state: VehicleState,
    exclude: Option<u64>,
}

impl VehicleController {
    pub fn new(
        config: VehicleConfig,
        position: [f32; 3],
        yaw: f32,
        exclude: Option<u64>,
    ) -> Result<Self, String> {
        config.validate()?;
        if position.iter().any(|v| !v.is_finite()) || !yaw.is_finite() {
            return Err("Invalid vehicle pose".into());
        }
        Ok(Self {
            config,
            state: VehicleState {
                position,
                yaw,
                speed: 0.,
                vertical_speed: 0.,
                grounded: false,
                blocked: false,
            },
            exclude,
        })
    }

    pub fn state(&self) -> VehicleState {
        self.state
    }

    /// Apply the same local-frame shift as the host session.
    pub fn shift_origin(&mut self, delta: [f32; 3]) -> Result<(), String> {
        let next = std::array::from_fn(|i| self.state.position[i] - delta[i]);
        if next.iter().any(|v| !v.is_finite()) {
            return Err("Invalid vehicle origin shift".into());
        }
        self.state.position = next;
        Ok(())
    }

    fn bounds(&self, yaw: f32) -> [f32; 3] {
        let (s, c) = yaw.sin_cos();
        let [x, y, z] = self.config.half_extents;
        [c.abs() * x + s.abs() * z, y, s.abs() * x + c.abs() * z]
    }

    /// Advance at most 1/30 second. Hosts should use a fixed timestep.
    pub fn step(
        &mut self,
        scene: &PlaySession,
        input: VehicleInput,
        dt: f32,
    ) -> Result<(), String> {
        if !dt.is_finite()
            || dt <= 0.
            || dt > 1. / 30.
            || !input.throttle.is_finite()
            || !input.brake.is_finite()
            || !input.steering.is_finite()
            || !(-1. ..=1.).contains(&input.throttle)
            || !(0. ..=1.).contains(&input.brake)
            || !(-1. ..=1.).contains(&input.steering)
        {
            return Err("Invalid vehicle input or timestep".into());
        }
        let c = self.config;
        let mut next = self.state;
        let approach_zero = |v: f32, amount: f32| v.signum() * (v.abs() - amount).max(0.);
        if next.speed * input.throttle < 0. {
            next.speed = approach_zero(next.speed, c.braking * dt);
        } else {
            next.speed += input.throttle * c.acceleration * dt;
        }
        next.speed = approach_zero(next.speed, (c.rolling_drag + input.brake * c.braking) * dt)
            .clamp(-c.reverse_speed, c.forward_speed);
        let yaw = next.yaw + next.speed / c.wheelbase * (input.steering * c.max_steer).tan() * dt;
        let (s, co) = yaw.sin_cos();
        let direction = [s * next.speed.signum(), 0., co * next.speed.signum()];
        let travel = next.speed.abs() * dt;
        next.blocked = false;
        if travel > 0. {
            // Keep the bottom clear of resting ground contacts during horizontal sweeps.
            let mut half = self.bounds(yaw);
            half[1] = (half[1] - c.clearance).max(half[1] * 0.5);
            let hits = scene.boxcast_scene_all(
                next.position,
                half,
                direction,
                travel,
                false,
                self.exclude,
            )?;
            let mut hit = None;
            for contact in hits {
                if contact.normal[1] >= c.max_slope.cos()
                    || contact.normal[0] * direction[0] + contact.normal[2] * direction[2]
                        >= -0.0001
                {
                    continue;
                }
                // Triangle edge axes can point sideways at a heightfield seam.
                // Use the sampled surface normal and permitted step to distinguish
                // a traversable slope from a real obstacle.
                let terrain = scene
                    .scene()
                    .objects
                    .iter()
                    .find(|o| o.id == contact.object)
                    .and_then(|o| o.mesh)
                    .and_then(|mesh| scene.scene().terrain(mesh))
                    .is_some();
                if terrain {
                    let sample = [
                        next.position[0] + direction[0] * travel,
                        next.position[1] + c.half_extents[1] + c.step_height,
                        next.position[2] + direction[2] * travel,
                    ];
                    let ground = scene.raycast_scene(
                        sample,
                        [0., -1., 0.],
                        2. * c.half_extents[1] + c.step_height + c.clearance + 1.,
                        false,
                        self.exclude,
                    )?;
                    if ground.is_some_and(|g| {
                        g.normal[1] >= c.max_slope.cos()
                            && g.position[1] <= next.position[1] - c.half_extents[1] + c.step_height
                    }) {
                        continue;
                    }
                }
                hit = Some(contact);
                break;
            }
            let distance = if let Some(hit) = hit {
                next.blocked = true;
                next.speed = 0.;
                (hit.distance - 0.001).max(0.).min(travel)
            } else {
                travel
            };
            next.position[0] += direction[0] * distance;
            next.position[2] += direction[2] * distance;
        }
        if !next.blocked {
            next.yaw = yaw.rem_euclid(std::f32::consts::TAU);
        }
        next.vertical_speed -= c.gravity * dt;
        let fall = next.vertical_speed * dt;
        let ray_start = [
            next.position[0],
            next.position[1] + c.step_height,
            next.position[2],
        ];
        let snap_down = if next.grounded { c.step_height } else { 0. };
        let ray_length =
            c.step_height + c.half_extents[1] + c.clearance + (-fall).max(snap_down) + 0.01;
        let ground =
            scene.raycast_scene(ray_start, [0., -1., 0.], ray_length, false, self.exclude)?;
        next.grounded = false;
        if let Some(hit) = ground.filter(|h| h.normal[1] >= c.max_slope.cos()) {
            let target = hit.position[1] + c.half_extents[1] + c.clearance;
            if target <= next.position[1] + c.step_height
                && target >= next.position[1] + fall.min(-snap_down) - 0.001
            {
                next.position[1] = target;
                next.vertical_speed = 0.;
                next.grounded = true;
            }
        }
        if !next.grounded {
            next.position[1] += fall;
        }
        if next.position.iter().any(|v| !v.is_finite()) || !next.vertical_speed.is_finite() {
            return Err("Vehicle state overflow".into());
        }
        self.state = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{BoxCollider, Scene, SceneObject, Transform};

    fn session(wall: bool) -> PlaySession {
        let mut scene = Scene::default();
        let mut add = |id, position, half_extents| {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Box {id}"),
                transform: Transform {
                    position,
                    ..Default::default()
                },
            });
            scene.box_colliders.push(BoxCollider {
                object: id,
                half_extents,
                trigger: false,
                body: None,
            });
        };
        add(1, [0., -1., 0.], [100., 1., 100.]);
        if wall {
            add(2, [0., 2., 10.], [5., 3., 0.5]);
        }
        PlaySession::new_with_colliders(&scene, [20., 2., 0.], &scene.box_colliders).unwrap()
    }

    #[test]
    fn vehicle_accelerates_brakes_and_hits_wall() {
        let scene = session(true);
        let mut vehicle =
            VehicleController::new(VehicleConfig::default(), [0., 0.59, 0.], 0., None).unwrap();
        let mut blocked = false;
        for _ in 0..180 {
            vehicle
                .step(
                    &scene,
                    VehicleInput {
                        throttle: 1.,
                        ..Default::default()
                    },
                    1. / 60.,
                )
                .unwrap();
            blocked |= vehicle.state().blocked;
        }
        assert!(blocked, "{:?}", vehicle.state());
        assert!(vehicle.state().grounded);
        assert!(vehicle.state().position[2] <= 7.51);
        assert!(vehicle.state().position[2] > 7.);
        for _ in 0..60 {
            vehicle
                .step(
                    &scene,
                    VehicleInput {
                        throttle: -1.,
                        ..Default::default()
                    },
                    1. / 60.,
                )
                .unwrap();
        }
        assert!(vehicle.state().speed < 0.);
        for _ in 0..60 {
            vehicle
                .step(
                    &scene,
                    VehicleInput {
                        brake: 1.,
                        ..Default::default()
                    },
                    1. / 60.,
                )
                .unwrap();
        }
        assert_eq!(vehicle.state().speed, 0.);
    }

    #[test]
    fn vehicle_steers_rebases_and_rejects_invalid_steps() {
        let scene = session(false);
        let mut vehicle =
            VehicleController::new(VehicleConfig::default(), [0., 0.59, 0.], 0., None).unwrap();
        let initial = vehicle.state();
        assert!(vehicle
            .step(&scene, VehicleInput::default(), f32::NAN)
            .is_err());
        assert!(vehicle
            .step(
                &scene,
                VehicleInput {
                    steering: 2.,
                    ..Default::default()
                },
                1. / 60.
            )
            .is_err());
        assert_eq!(vehicle.state(), initial);
        for _ in 0..60 {
            vehicle
                .step(
                    &scene,
                    VehicleInput {
                        throttle: 1.,
                        steering: 0.5,
                        brake: 0.,
                    },
                    1. / 60.,
                )
                .unwrap();
        }
        assert!(vehicle.state().yaw > 0.1);
        assert!(vehicle.state().position[0] > 0.1);
        let before = vehicle.state();
        vehicle.shift_origin([100., 0., -50.]).unwrap();
        assert!((vehicle.state().position[0] - (before.position[0] - 100.)).abs() < 0.001);
        assert_eq!(vehicle.state().speed, before.speed);
        let shifted = vehicle.state();
        assert!(vehicle.shift_origin([f32::INFINITY, 0., 0.]).is_err());
        assert_eq!(vehicle.state(), shifted);
    }
}
