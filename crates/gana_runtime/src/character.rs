use crate::{CollisionWorld, InputFrame, MeshCollision, RootMotion, TerrainCollision};
use gana_core::{Rotation, Scene, TerrainHit};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterConfig {
    pub speed: f32,
    pub gravity: f32,
    pub jump_speed: f32,
    pub step_height: f32,
    pub ground_snap: f32,
    pub max_slope_degrees: f32,
    pub radius: f32,
    pub height: f32,
}

impl Default for CharacterConfig {
    fn default() -> Self {
        Self {
            speed: 5.,
            gravity: 20.,
            jump_speed: 6.,
            step_height: 0.35,
            ground_snap: 0.1,
            max_slope_degrees: 45.,
            radius: 0.25,
            height: 1.6,
        }
    }
}

/// A feet-positioned controller with box, terrain and registered mesh collision.
#[derive(Clone, Debug, PartialEq)]
pub struct Character {
    pub position: [f32; 3],
    pub vertical_velocity: f32,
    pub grounded: bool,
    pub config: CharacterConfig,
}

#[derive(Default)]
pub(crate) struct CharacterQueries<'a> {
    pub(crate) colliders: Option<&'a CollisionWorld>,
    pub(crate) dynamic: Option<&'a CollisionWorld>,
    pub(crate) players: Option<(&'a CollisionWorld, u64)>,
    pub(crate) terrain: Option<&'a TerrainCollision>,
    pub(crate) meshes: Option<&'a MeshCollision>,
}

fn ground(scene: &Scene, x: f32, z: f32) -> Result<Option<TerrainHit>, String> {
    let transforms = scene.world_transforms()?;
    let (mut top, mut bottom) = (f32::NEG_INFINITY, f32::INFINITY);
    for (object, world) in scene.objects.iter().zip(transforms) {
        let Some(id) = object.mesh.filter(|id| scene.terrain(*id).is_some()) else {
            continue;
        };
        let bounds = scene.asset(id).ok_or("Missing terrain mesh")?.mesh.bounds();
        for corner in 0..8 {
            let y = world.point(std::array::from_fn(|a| bounds[(corner >> a) & 1][a]))[1];
            top = top.max(y);
            bottom = bottom.min(y);
        }
    }
    if !top.is_finite() || !bottom.is_finite() {
        return Ok(None);
    }
    scene.terrain_raycast([x, top + 1., z], [0., -1., 0.], top - bottom + 2., None)
}

impl Character {
    /// Shift the feet position without changing velocity or grounded state.
    pub fn shift_origin(&mut self, delta: [f32; 3]) -> Result<(), String> {
        self.position = crate::spatial_origin::shifted_position(self.position, delta)?;
        Ok(())
    }

    pub fn new(position: [f32; 3]) -> Result<Self, String> {
        if !position.iter().all(|v| v.is_finite()) {
            return Err("Invalid character position".into());
        }
        Ok(Self {
            position,
            vertical_velocity: 0.,
            grounded: false,
            config: CharacterConfig::default(),
        })
    }

    pub fn step(&mut self, scene: &Scene, input: InputFrame, dt: f32) -> Result<(), String> {
        self.step_internal(scene, CharacterQueries::default(), input, dt, None, None)
    }

    pub fn step_with_colliders(
        &mut self,
        scene: &Scene,
        colliders: &CollisionWorld,
        input: InputFrame,
        dt: f32,
    ) -> Result<(), String> {
        self.step_internal(
            scene,
            CharacterQueries {
                colliders: Some(colliders),
                ..Default::default()
            },
            input,
            dt,
            None,
            None,
        )
    }

    /// Step using a world-space horizontal displacement, such as extracted animation motion.
    /// Gravity and jumping still control vertical movement. Rotation remains caller-owned.
    pub fn step_with_displacement(
        &mut self,
        scene: &Scene,
        colliders: Option<&CollisionWorld>,
        displacement: [f32; 2],
        jump_pressed: bool,
        dt: f32,
    ) -> Result<(), String> {
        if !displacement.iter().all(|v| v.is_finite()) {
            return Err("Invalid character displacement".into());
        }
        self.step_internal(
            scene,
            CharacterQueries {
                colliders,
                ..Default::default()
            },
            InputFrame {
                jump_pressed,
                ..Default::default()
            },
            dt,
            Some(displacement),
            None,
        )
    }

    /// Apply the horizontal part of local root motion in the actor's world facing.
    /// Vertical motion and rotation are intentionally left to the caller's movement policy.
    pub fn step_with_root_motion(
        &mut self,
        scene: &Scene,
        colliders: Option<&CollisionWorld>,
        motion: RootMotion,
        facing: Rotation,
        jump_pressed: bool,
        dt: f32,
    ) -> Result<(), String> {
        let world = motion.world_translation(facing);
        self.step_with_displacement(scene, colliders, [world[0], world[2]], jump_pressed, dt)
    }

    pub(crate) fn step_cached(
        &mut self,
        scene: &Scene,
        queries: CharacterQueries<'_>,
        input: InputFrame,
        dt: f32,
    ) -> Result<(), String> {
        self.step_internal(scene, queries, input, dt, None, None)
    }

    pub(crate) fn step_cached_traced(
        &mut self,
        scene: &Scene,
        queries: CharacterQueries<'_>,
        input: InputFrame,
        dt: f32,
    ) -> Result<Vec<crate::dynamics::MotionSegment>, String> {
        let mut path = Vec::new();
        self.step_internal(scene, queries, input, dt, None, Some(&mut path))?;
        Ok(path)
    }

    pub(crate) fn step_cached_root_motion(
        &mut self,
        scene: &Scene,
        queries: CharacterQueries<'_>,
        motion: RootMotion,
        facing: Rotation,
        jump_pressed: bool,
        dt: f32,
    ) -> Result<(), String> {
        let world = motion.world_translation(facing);
        if !world.iter().all(|v| v.is_finite()) {
            return Err("Invalid character root motion".into());
        }
        self.step_internal(
            scene,
            queries,
            InputFrame {
                jump_pressed,
                ..Default::default()
            },
            dt,
            Some([world[0], world[2]]),
            None,
        )
    }

    fn step_internal(
        &mut self,
        scene: &Scene,
        queries: CharacterQueries<'_>,
        input: InputFrame,
        dt: f32,
        displacement: Option<[f32; 2]>,
        trace: Option<&mut Vec<crate::dynamics::MotionSegment>>,
    ) -> Result<(), String> {
        let CharacterQueries {
            colliders,
            dynamic,
            players,
            terrain,
            meshes,
        } = queries;
        let c = self.config;
        if !(0.00001..=0.1).contains(&dt)
            || !self
                .position
                .iter()
                .chain(&input.movement)
                .all(|v| v.is_finite())
            || !self.vertical_velocity.is_finite()
            || !(0. ..=1000.).contains(&c.speed)
            || !(0. ..=1000.).contains(&c.gravity)
            || !(0. ..=1000.).contains(&c.jump_speed)
            || !(0. ..=100.).contains(&c.step_height)
            || !(0. ..=100.).contains(&c.ground_snap)
            || !(0. ..=89.).contains(&c.max_slope_degrees)
            || !(0.01..=10.).contains(&c.radius)
            || !(2. * c.radius..=20.).contains(&c.height)
        {
            return Err("Invalid character state or step".into());
        }
        // Recover shallow spawn or moving-obstacle penetrations before sweeping.
        let half = [c.radius, c.height * 0.5, c.radius];
        let mut center = [
            self.position[0],
            self.position[1] + half[1],
            self.position[2],
        ];
        for _ in 0..4 {
            let mut best: Option<crate::BoxOverlap> = None;
            let mut consider = |hit: Option<crate::BoxOverlap>| {
                if let Some(hit) = hit {
                    if best.is_none_or(|old| {
                        hit.depth > old.depth || (hit.depth == old.depth && hit.object < old.object)
                    }) {
                        best = Some(hit);
                    }
                }
            };
            if let Some(world) = colliders {
                consider(world.overlap_box(center, half, None)?);
            }
            if let Some(world) = dynamic {
                consider(world.overlap_box(center, half, None)?);
            }
            if let Some((world, id)) = players {
                consider(world.overlap_box(center, half, Some(id))?);
            }
            if let Some(world) = meshes {
                consider(world.overlap_box(center, half, None)?);
            }
            if let Some(world) = terrain {
                consider(
                    world
                        .overlap_box(center, half, None)?
                        .filter(|h| h.normal[1] > 0.),
                );
            }
            let Some(hit) = best.filter(|h| h.depth > 0.0001) else {
                break;
            };
            let correction = (hit.depth + 0.001).min(0.5);
            center = std::array::from_fn(|i| center[i] + hit.normal[i] * correction);
        }
        let tracing = trace.is_some();
        let mut path = Vec::new();
        let record = |path: &mut Vec<crate::dynamics::MotionSegment>, a: [f32; 3], b: [f32; 3]| {
            if tracing && a != b {
                path.push((a, b));
            }
        };
        let [x, mut y, z] = [center[0], center[1] - half[1], center[2]];
        let length = input.movement[0].hypot(input.movement[1]).max(1.);
        let [dx, dz] = displacement.unwrap_or([
            input.movement[0] / length * c.speed * dt,
            input.movement[1] / length * c.speed * dt,
        ]);
        let (mut nx, mut nz) = (x + dx, z + dz);
        if !nx.is_finite() || !nz.is_finite() || !dx.hypot(dz).is_finite() {
            return Err("Character position overflow".into());
        }
        let slope_limit = c.max_slope_degrees.to_radians().cos();
        let cast = |center, direction, distance| -> Result<Option<crate::BoxCastHit>, String> {
            let a = match colliders {
                Some(world) => world.cast_box(center, half, direction, distance, false, None)?,
                None => None,
            };
            let b = match dynamic {
                Some(world) => world.cast_box(center, half, direction, distance, false, None)?,
                None => None,
            };
            let nearest = match (a, b) {
                (Some(a), Some(b)) => Some(if a.distance <= b.distance { a } else { b }),
                (a, b) => a.or(b),
            };
            let mesh = match meshes {
                Some(world) => world.cast_box(center, half, direction, distance, None)?,
                None => None,
            };
            let player = match players {
                Some((world, id)) => {
                    world.cast_box(center, half, direction, distance, false, Some(id))?
                }
                None => None,
            };
            Ok([nearest, player, mesh]
                .into_iter()
                .flatten()
                .min_by(|a, b| {
                    a.distance
                        .total_cmp(&b.distance)
                        .then(a.object.cmp(&b.object))
                }))
        };
        if colliders.is_some() || dynamic.is_some() || players.is_some() || meshes.is_some() {
            let mut center = [x, y + half[1], z];
            let mut movement = [nx - x, 0., nz - z];
            for _ in 0..2 {
                let distance = movement[0].hypot(movement[2]);
                if distance < 1e-6 {
                    break;
                }
                let direction = movement.map(|v| v / distance);
                let Some(hit) = cast(center, direction, distance)? else {
                    let old = center;
                    center[0] += movement[0];
                    center[2] += movement[2];
                    record(&mut path, old, center);
                    break;
                };
                // Try a bounded step only when the entire raised route is clear.
                // A downward sweep must find a walkable landing above the current feet.
                if self.grounded
                    && c.step_height > 0.
                    && hit.normal[1] < slope_limit
                    && cast(center, [0., 1., 0.], c.step_height)?.is_none()
                {
                    let mut raised = center;
                    raised[1] += c.step_height;
                    if cast(raised, direction, distance)?.is_none() {
                        raised[0] += movement[0];
                        raised[2] += movement[2];
                        if let Some(landing) =
                            cast(raised, [0., -1., 0.], c.step_height + c.ground_snap + 0.002)?
                        {
                            let feet = raised[1] - landing.distance + 0.001 - half[1];
                            if landing.normal[1] >= slope_limit
                                && feet > y + 0.001
                                && feet <= y + c.step_height + 0.002
                            {
                                let mut up = center;
                                up[1] += c.step_height;
                                record(&mut path, center, up);
                                let across = [raised[0], up[1], raised[2]];
                                record(&mut path, up, across);
                                raised[1] = feet + half[1];
                                record(&mut path, across, raised);
                                center = raised;
                                break;
                            }
                        }
                    }
                }
                let travel = (hit.distance - 0.001).max(0.);
                let old = center;
                center[0] += direction[0] * travel;
                center[2] += direction[2] * travel;
                record(&mut path, old, center);
                let left = (distance - travel) / distance;
                movement = movement.map(|v| v * left);
                let dot = (0..3)
                    .map(|i| movement[i] * hit.normal[i])
                    .sum::<f32>()
                    .min(0.);
                movement = std::array::from_fn(|i| movement[i] - dot * hit.normal[i]);
                movement[1] = 0.;
            }
            nx = center[0];
            nz = center[2];
            y = center[1] - half[1];
        }
        let ground_at = |x, z| -> Result<Option<(f32, [f32; 3])>, String> {
            match terrain {
                Some(cache) => Ok(cache.ground(x, z)),
                None => Ok(ground(scene, x, z)?.map(|h| (h.position[1], h.normal))),
            }
        };
        let mut hit = ground_at(nx, nz)?;
        if self.grounded
            && hit.is_some_and(|(height, normal)| {
                height > y + c.step_height || normal[1] < slope_limit
            })
        {
            nx = x;
            nz = z;
            path.clear();
            hit = ground_at(nx, nz)?;
        }
        let jumping = self.grounded && input.jump_pressed;
        let velocity = if jumping {
            c.jump_speed
        } else {
            self.vertical_velocity - c.gravity * dt
        };
        let mut ny = y + velocity * dt;
        let mut grounded = false;
        let mut velocity = velocity;
        if let Some((floor, _)) = hit.filter(|(_, normal)| normal[1] >= slope_limit) {
            let snap = if self.grounded && !jumping {
                c.ground_snap
            } else {
                0.
            };
            if !jumping && ny <= floor + snap && y >= floor - c.step_height {
                ny = floor;
                velocity = 0.;
                grounded = true;
            }
        }
        if colliders.is_some() || dynamic.is_some() || players.is_some() || meshes.is_some() {
            let dy = ny - y;
            if dy.abs() > 1e-6 {
                if let Some(hit) = cast([nx, y + half[1], nz], [0., dy.signum(), 0.], dy.abs())? {
                    ny = y + dy.signum() * (hit.distance - 0.001).max(0.);
                    velocity = 0.;
                    grounded = dy < 0. && hit.normal[1] >= slope_limit;
                }
            }
        }
        if ![nx, ny, nz, velocity].iter().all(|v| v.is_finite()) {
            return Err("Character position overflow".into());
        }
        let start_center = [x, y + half[1], z];
        let horizontal_end = [nx, y + half[1], nz];
        if path.is_empty() {
            record(&mut path, start_center, horizontal_end);
        }
        record(&mut path, horizontal_end, [nx, ny + half[1], nz]);
        if let Some(trace) = trace {
            trace.extend(path);
        }
        self.position = [nx, ny, nz];
        self.vertical_velocity = velocity;
        self.grounded = grounded;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{HeightField, MeshAsset, SceneObject, TerrainAsset, Transform};

    #[test]
    #[ignore = "manual release benchmark"]
    fn cached_terrain_query_benchmark() {
        let mut scene = terrain();
        for id in 2..=1001 {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Object {id}"),
                transform: Transform::default(),
            });
        }
        let cache = TerrainCollision::new(&scene).unwrap();
        let start = std::time::Instant::now();
        for _ in 0..1000 {
            let [x, z] = std::hint::black_box([0.25, 0.25]);
            std::hint::black_box(ground(&scene, x, z).unwrap());
        }
        let uncached = start.elapsed();
        let start = std::time::Instant::now();
        for _ in 0..1000 {
            let [x, z] = std::hint::black_box([0.25, 0.25]);
            std::hint::black_box(cache.ground(x, z));
        }
        println!(
            "1000 terrain queries with 1000 unrelated objects: uncached {:?}, cached {:?}",
            uncached,
            start.elapsed()
        );
    }

    fn terrain() -> Scene {
        let field = HeightField::flat(33, 33, 1., 0.).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Terrain".into(),
            transform: Transform::default(),
        });
        scene
    }

    #[test]
    fn character_walks_jumps_and_lands_on_terrain() {
        let scene = terrain();
        let mut c = Character::new([0., 1., 0.]).unwrap();
        for _ in 0..60 {
            c.step(&scene, InputFrame::default(), 1. / 60.).unwrap();
        }
        assert!(c.grounded);
        assert_eq!(c.position[1], 0.);
        c.step(
            &scene,
            InputFrame {
                movement: [1., 0.],
                jump_pressed: true,
                interact_pressed: false,
            },
            1. / 60.,
        )
        .unwrap();
        assert!(!c.grounded && c.position[1] > 0.);
        for _ in 0..60 {
            c.step(
                &scene,
                InputFrame {
                    movement: [1., 0.],
                    jump_pressed: false,
                    interact_pressed: false,
                },
                1. / 60.,
            )
            .unwrap();
        }
        assert!(c.grounded && c.position[0] > 5.);
        assert_eq!(c.position[1], 0.);
        let before = c.clone();
        assert!(c.step(&scene, InputFrame::default(), f32::NAN).is_err());
        assert_eq!(c, before);
    }

    #[test]
    fn authored_displacement_uses_collision_and_preserves_state_on_error() {
        use crate::BoxCollider;
        let mut scene = terrain();
        scene.objects.push(SceneObject {
            id: 2,
            parent: None,
            mesh: None,
            material: None,
            name: "Wall".into(),
            transform: Transform {
                position: [1.5, 1., 0.],
                ..Default::default()
            },
        });
        let mut world = CollisionWorld::default();
        world
            .sync(
                &scene,
                &[BoxCollider {
                    object: 2,
                    half_extents: [0.25, 1., 2.],
                    trigger: false,
                    body: None,
                }],
            )
            .unwrap();
        let mut character = Character::new([0., 0., 0.]).unwrap();
        character
            .step_with_displacement(&scene, Some(&world), [2., 0.], false, 1. / 60.)
            .unwrap();
        assert!(character.position[0] > 0.9 && character.position[0] <= 1.001);
        assert!(character.grounded);
        let before = character.clone();
        assert!(character
            .step_with_displacement(&scene, Some(&world), [f32::NAN, 0.], false, 1. / 60.)
            .is_err());
        assert_eq!(character, before);
    }

    #[test]
    fn root_motion_step_respects_facing_and_gravity() {
        let scene = terrain();
        let mut character = Character::new([0., 0., 0.]).unwrap();
        let facing = Rotation::between([1., 0., 0.], [0., 0., -1.]).unwrap();
        let motion = RootMotion {
            translation: [1., 2., 0.],
            ..Default::default()
        };
        character
            .step_with_root_motion(&scene, None, motion, facing, false, 1. / 60.)
            .unwrap();
        assert!(character.position[0].abs() < 1e-5);
        assert!((character.position[2] + 1.).abs() < 1e-5);
        assert_eq!(character.position[1], 0.);
        assert!(character.grounded);
    }

    #[test]
    fn animated_character_hits_wall_without_double_applying_root_travel() {
        use crate::{AnimationPlayer, BoxCollider};
        use gana_core::{
            AnimationClip, AnimationEvent, AnimationTrack, Interpolation, Joint, JointPose,
            Keyframe, Skeleton, TrackProperty,
        };
        let mut scene = terrain();
        scene.objects.push(SceneObject {
            id: 2,
            parent: None,
            mesh: None,
            material: None,
            name: "Wall".into(),
            transform: Transform {
                position: [1.5, 1., 0.],
                ..Default::default()
            },
        });
        let mut world = CollisionWorld::default();
        world
            .sync(
                &scene,
                &[BoxCollider {
                    object: 2,
                    half_extents: [0.25, 1., 2.],
                    trigger: false,
                    body: None,
                }],
            )
            .unwrap();
        let skeleton = Skeleton::new(vec![Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap();
        let clip = AnimationClip::new(
            "walk".into(),
            1,
            vec![AnimationTrack::new(
                0,
                TrackProperty::Translation,
                Interpolation::Linear,
                vec![
                    Keyframe::new(0., [0.; 4]),
                    Keyframe::new(1., [2., 0., 0., 0.]),
                ],
            )
            .unwrap()],
        )
        .unwrap()
        .with_events(vec![AnimationEvent {
            time: 0.5,
            name: "step".into(),
        }])
        .unwrap();
        let mut player = AnimationPlayer::default();
        let mut character = Character::new([0., 0., 0.]).unwrap();
        let mut events = 0;
        for _ in 0..24 {
            let (motion, crossed) = player
                .advance_with_root_motion(0.0625, &clip, &skeleton, 0)
                .unwrap();
            events += crossed.len();
            character
                .step_with_root_motion(
                    &scene,
                    Some(&world),
                    motion,
                    Rotation::default(),
                    false,
                    0.0625,
                )
                .unwrap();
            assert_eq!(
                player.sample_in_place(&clip, &skeleton, 0).unwrap()[0].translation,
                [0.; 3]
            );
        }
        assert_eq!(events, 2);
        assert!(character.position[0] > 0.99 && character.position[0] <= 1.001);
        assert!(character.grounded);
    }

    #[test]
    fn character_stands_on_boxes_and_stops_at_walls() {
        use crate::BoxCollider;
        let mut scene = terrain();
        for (id, position) in [(2, [0., 0.5, 0.]), (3, [1.5, 2., 0.])] {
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
        }
        let mut world = CollisionWorld::default();
        world
            .sync(
                &scene,
                &[
                    BoxCollider {
                        object: 2,
                        half_extents: [2., 0.5, 2.],
                        trigger: false,
                        body: None,
                    },
                    BoxCollider {
                        object: 3,
                        half_extents: [0.25, 1., 2.],
                        trigger: false,
                        body: None,
                    },
                ],
            )
            .unwrap();
        let mut c = Character::new([0., 1.01, 0.]).unwrap();
        for _ in 0..10 {
            c.step_with_colliders(&scene, &world, InputFrame::default(), 1. / 60.)
                .unwrap();
        }
        assert!(c.grounded && (c.position[1] - 1.).abs() < 0.002);
        for _ in 0..30 {
            c.step_with_colliders(
                &scene,
                &world,
                InputFrame {
                    movement: [1., 0.],
                    jump_pressed: false,
                    interact_pressed: false,
                },
                1. / 60.,
            )
            .unwrap();
        }
        assert!(c.position[0] <= 1.001 && c.position[0] > 0.9);
        assert!(c.grounded);
        c.step_with_colliders(
            &scene,
            &world,
            InputFrame {
                movement: [0.; 2],
                jump_pressed: true,
                interact_pressed: false,
            },
            1. / 60.,
        )
        .unwrap();
        assert!(!c.grounded && c.position[1] > 1.);
    }
}
