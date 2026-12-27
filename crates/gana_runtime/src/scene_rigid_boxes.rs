//! Opt-in adapter for testing the discrete rigid-box world with scene colliders.

use crate::{
    FixedClock, RigidBox, RigidBoxMaterial, RigidBoxWorld, RigidCollisionFilter,
    RigidStaticSurfaces, RigidStepStats, StepPlan,
};
use gana_core::{Affine, JointPose, Rotation, Scene, Transform, WorldOrigin};
use std::collections::{BTreeMap, HashMap};

/// A snapshot of scene box colliders. Changes never modify the authoring scene.
/// Static surfaces are opt-in. Triggers and buoyancy are not simulated here.
#[derive(Clone, Debug)]
pub struct SceneRigidBoxes {
    world: RigidBoxWorld,
    previous: BTreeMap<u64, ([f32; 3], Rotation)>,
    dynamic_scales: BTreeMap<u64, [f32; 3]>,
}

/// Layout binding for repeated pose updates to the same render snapshot.
/// Rebuild after changing object order, parenting or collider layout.
#[derive(Clone, Debug)]
pub struct SceneRigidPoseBindings {
    objects: Vec<(u64, Option<u64>)>,
    colliders: Vec<(u64, bool)>,
    dynamic: Vec<(u64, usize)>,
}

impl SceneRigidBoxes {
    /// Import box colliders only. Reject unsupported scene physics settings
    /// rather than silently changing their behavior in the rigid preview.
    pub fn from_scene_boxes(scene: &Scene) -> Result<Self, String> {
        if scene.continuous_box_collisions {
            return Err(
                "Rigid box preview does not support continuous box-to-box collisions".into(),
            );
        }
        scene.validate_box_colliders()?;
        scene.validate_box_distance_limits()?;
        scene.validate_box_collision_filters()?;
        let transforms = scene.world_transforms()?;
        let objects: HashMap<_, _> = scene
            .objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o.id, i))
            .collect();
        let mut world = RigidBoxWorld::default();
        let mut dynamic_scales = BTreeMap::new();
        for collider in &scene.box_colliders {
            if collider.trigger || collider.body.is_some_and(|body| body.buoyancy.is_some()) {
                return Err("Rigid box adapter does not support triggers or buoyancy".into());
            }
            let index = *objects.get(&collider.object).ok_or("Missing box object")?;
            let transform = JointPose::from_affine(transforms[index])?;
            let rotation = transform.rotation;
            let extents =
                std::array::from_fn(|i| collider.half_extents[i] * transform.scale[i].abs());
            let (mass, material) =
                collider
                    .body
                    .map_or((1., RigidBoxMaterial::default()), |body| {
                        (
                            body.mass,
                            RigidBoxMaterial {
                                restitution: body.restitution,
                                friction: body.friction,
                            },
                        )
                    });
            let body = RigidBox::new(transform.translation, extents, mass, rotation)?;
            world.insert(collider.object, body, collider.body.is_none(), material)?;
            if collider.body.is_some() {
                dynamic_scales.insert(collider.object, scene.objects[index].transform.scale);
            }
        }
        for filter in &scene.box_collision_filters {
            world.set_collision_filter(
                filter.object,
                RigidCollisionFilter {
                    membership: filter.membership,
                    mask: filter.mask,
                },
            )?;
        }
        for limit in &scene.box_distance_limits {
            world.add_distance_limit(crate::DistanceLimitJoint {
                a: limit.a,
                b: limit.b,
                min_distance: limit.min_distance,
                max_distance: limit.max_distance,
            })?;
        }
        let previous = dynamic_scales
            .keys()
            .map(|&id| {
                let body = world.body(id).unwrap();
                (id, (body.position(), body.rotation()))
            })
            .collect();
        Ok(Self {
            previous,
            world,
            dynamic_scales,
        })
    }

    pub fn world(&self) -> &RigidBoxWorld {
        &self.world
    }

    /// Tune center-limit projection accuracy for this preview.
    pub fn set_distance_limit_iterations(&mut self, iterations: usize) -> Result<(), String> {
        self.world.set_distance_limit_iterations(iterations)
    }

    /// Shift the preview and its interpolation history into a new origin frame.
    /// The authoring scene is unchanged.
    pub fn shift_origin(&mut self, delta: [f32; 3]) -> Result<(), String> {
        let mut next = self.clone();
        next.world.shift_origin(delta)?;
        for (position, _) in next.previous.values_mut() {
            *position = std::array::from_fn(|i| position[i] - delta[i]);
            if position.iter().any(|v| !v.is_finite() || v.abs() > 1e6) {
                return Err("Rigid preview history exceeds origin limits".into());
            }
        }
        *self = next;
        Ok(())
    }

    /// Rebase the origin frame and this preview together. Other systems using
    /// the frame must be shifted by the caller before the frame is published.
    /// Reject shifts that cannot be represented exactly by local f32 values.
    pub fn rebase_origin(
        &mut self,
        origin: &mut WorldOrigin,
        observer: [f64; 3],
    ) -> Result<Option<[f64; 3]>, String> {
        let mut next_origin = *origin;
        let Some(local_delta) = next_origin.rebase_exact(observer)? else {
            return Ok(None);
        };
        self.shift_origin(local_delta)?;
        *origin = next_origin;
        Ok(Some(local_delta.map(f64::from)))
    }

    pub fn step(&mut self, dt: f32) -> Result<(), String> {
        self.step_with_stats(dt).map(|_| ())
    }

    /// Step the preview and report solver work. Failed steps preserve pose history.
    pub fn step_with_stats(&mut self, dt: f32) -> Result<RigidStepStats, String> {
        self.step_internal(dt, None, false)
    }

    /// Step against a static terrain snapshot while retaining pose history.
    pub fn step_with_terrain(
        &mut self,
        dt: f32,
        terrain: &crate::TerrainCollision,
        material: RigidBoxMaterial,
    ) -> Result<RigidStepStats, String> {
        self.step_with_static_surfaces(
            dt,
            RigidStaticSurfaces {
                terrain: Some(terrain),
                meshes: None,
            },
            material,
            false,
        )
    }

    /// Enable translational terrain sweeps for this preview step.
    pub fn step_with_terrain_sweeps(
        &mut self,
        dt: f32,
        terrain: &crate::TerrainCollision,
        material: RigidBoxMaterial,
    ) -> Result<RigidStepStats, String> {
        self.step_with_static_surfaces(
            dt,
            RigidStaticSurfaces {
                terrain: Some(terrain),
                meshes: None,
            },
            material,
            true,
        )
    }

    fn step_internal(
        &mut self,
        dt: f32,
        surfaces: Option<(RigidStaticSurfaces<'_>, RigidBoxMaterial)>,
        sweeps: bool,
    ) -> Result<RigidStepStats, String> {
        let step_world = |world: &mut RigidBoxWorld| match surfaces {
            Some((surfaces, material)) => {
                world.step_with_static_surfaces(dt, surfaces, material, sweeps)
            }
            None => world.step_with_stats(dt),
        };
        if dt == 0. {
            return step_world(&mut self.world);
        }
        let previous = self
            .dynamic_scales
            .keys()
            .map(|&id| {
                let body = self.world.body(id).ok_or("Missing rigid world body")?;
                Ok((id, (body.position(), body.rotation())))
            })
            .collect::<Result<BTreeMap<_, _>, String>>()?;
        let stats = step_world(&mut self.world)?;
        self.previous = previous;
        Ok(stats)
    }

    /// Run the clock's fixed steps atomically and return its render alpha.
    /// A failed simulation step leaves both the clock and preview unchanged.
    pub fn advance_frame(
        &mut self,
        clock: &mut FixedClock,
        elapsed: f64,
    ) -> Result<StepPlan, String> {
        self.advance_frame_with_stats(clock, elapsed)
            .map(|(plan, _)| plan)
    }

    /// Advance fixed steps and return combined solver work for the frame.
    pub fn advance_frame_with_stats(
        &mut self,
        clock: &mut FixedClock,
        elapsed: f64,
    ) -> Result<(StepPlan, RigidStepStats), String> {
        self.advance_frame_internal(clock, elapsed, None, false)
    }

    /// Advance the fixed clock and preview atomically against terrain.
    pub fn advance_frame_with_terrain(
        &mut self,
        clock: &mut FixedClock,
        elapsed: f64,
        terrain: &crate::TerrainCollision,
        material: RigidBoxMaterial,
    ) -> Result<StepPlan, String> {
        self.advance_frame_internal(
            clock,
            elapsed,
            Some((
                RigidStaticSurfaces {
                    terrain: Some(terrain),
                    meshes: None,
                },
                material,
            )),
            false,
        )
        .map(|(plan, _)| plan)
    }

    /// Advance the fixed clock with translational terrain sweeps enabled.
    pub fn advance_frame_with_terrain_sweeps(
        &mut self,
        clock: &mut FixedClock,
        elapsed: f64,
        terrain: &crate::TerrainCollision,
        material: RigidBoxMaterial,
    ) -> Result<StepPlan, String> {
        self.advance_frame_with_terrain_sweeps_and_stats(clock, elapsed, terrain, material)
            .map(|(plan, _)| plan)
    }

    /// Advance with terrain sweeps and report combined work for all fixed steps.
    pub fn advance_frame_with_terrain_sweeps_and_stats(
        &mut self,
        clock: &mut FixedClock,
        elapsed: f64,
        terrain: &crate::TerrainCollision,
        material: RigidBoxMaterial,
    ) -> Result<(StepPlan, RigidStepStats), String> {
        self.advance_frame_internal(
            clock,
            elapsed,
            Some((
                RigidStaticSurfaces {
                    terrain: Some(terrain),
                    meshes: None,
                },
                material,
            )),
            true,
        )
    }

    /// Step this preview against static terrain and mesh snapshots.
    pub fn step_with_static_surfaces(
        &mut self,
        dt: f32,
        surfaces: RigidStaticSurfaces<'_>,
        material: RigidBoxMaterial,
        sweeps: bool,
    ) -> Result<RigidStepStats, String> {
        self.step_internal(dt, Some((surfaces, material)), sweeps)
    }

    /// Advance a fixed frame with static surfaces and combined solver counters.
    pub fn advance_frame_with_static_surfaces(
        &mut self,
        clock: &mut FixedClock,
        elapsed: f64,
        surfaces: RigidStaticSurfaces<'_>,
        material: RigidBoxMaterial,
        sweeps: bool,
    ) -> Result<(StepPlan, RigidStepStats), String> {
        self.advance_frame_internal(clock, elapsed, Some((surfaces, material)), sweeps)
    }

    /// Advance physics and update a reusable render snapshot as one operation.
    /// On failure the clock, preview and render transforms remain unchanged.
    pub fn advance_frame_to_scene(
        &mut self,
        clock: &mut FixedClock,
        elapsed: f64,
        render_scene: &mut Scene,
        surfaces: Option<(RigidStaticSurfaces<'_>, RigidBoxMaterial)>,
        sweeps: bool,
    ) -> Result<(StepPlan, RigidStepStats), String> {
        let mut next = self.clone();
        let mut next_clock = clock.clone();
        let (plan, stats) =
            next.advance_frame_internal(&mut next_clock, elapsed, surfaces, sweeps)?;
        next.apply_preview_poses(render_scene, plan.alpha as f32)?;
        *self = next;
        *clock = next_clock;
        Ok((plan, stats))
    }

    /// Advance a frame using cached pose bindings. Changed IDs can invalidate
    /// renderer caches. A stale binding leaves the simulation and clock intact.
    pub fn advance_frame_to_bound_scene(
        &mut self,
        clock: &mut FixedClock,
        elapsed: f64,
        render_scene: &mut Scene,
        bindings: &SceneRigidPoseBindings,
        surfaces: Option<(RigidStaticSurfaces<'_>, RigidBoxMaterial)>,
        sweeps: bool,
    ) -> Result<(StepPlan, RigidStepStats, Vec<u64>), String> {
        let mut next = self.clone();
        let mut next_clock = clock.clone();
        let (plan, stats) =
            next.advance_frame_internal(&mut next_clock, elapsed, surfaces, sweeps)?;
        let changed = next.apply_bound_preview_poses(render_scene, bindings, plan.alpha as f32)?;
        *self = next;
        *clock = next_clock;
        Ok((plan, stats, changed))
    }

    fn advance_frame_internal(
        &mut self,
        clock: &mut FixedClock,
        elapsed: f64,
        surfaces: Option<(RigidStaticSurfaces<'_>, RigidBoxMaterial)>,
        sweeps: bool,
    ) -> Result<(StepPlan, RigidStepStats), String> {
        if let Some((_, material)) = surfaces {
            material.validate()?;
        }
        let mut next_clock = clock.clone();
        let plan = next_clock.advance(elapsed)?;
        if plan.step_seconds > 0.1 {
            return Err("Rigid box clock must run at least 10 Hz".into());
        }
        if plan.steps == 0 {
            *clock = next_clock;
            return Ok((plan, RigidStepStats::default()));
        }
        let mut next = self.clone();
        let mut stats = RigidStepStats::default();
        for _ in 0..plan.steps {
            stats.accumulate(match surfaces {
                Some((surfaces, material)) => next.step_with_static_surfaces(
                    plan.step_seconds as f32,
                    surfaces,
                    material,
                    sweeps,
                )?,
                None => next.step_with_stats(plan.step_seconds as f32)?,
            });
        }
        *self = next;
        *clock = next_clock;
        Ok((plan, stats))
    }

    pub fn apply_impulse_at(
        &mut self,
        id: u64,
        point: [f32; 3],
        impulse: [f32; 3],
    ) -> Result<(), String> {
        self.world.apply_impulse_at(id, point, impulse)
    }

    /// Set world-space velocity on a dynamic preview body.
    pub fn set_velocity(&mut self, id: u64, velocity: [f32; 3]) -> Result<(), String> {
        self.world.set_body_velocity(id, velocity)
    }

    pub fn set_angular_velocity(&mut self, id: u64, velocity: [f32; 3]) -> Result<(), String> {
        self.world.set_body_angular_velocity(id, velocity)
    }

    pub fn apply_angular_impulse(&mut self, id: u64, impulse: [f32; 3]) -> Result<(), String> {
        self.world.apply_body_angular_impulse(id, impulse)
    }

    /// Queue a world-space force for the next nonzero simulation tick.
    pub fn apply_force(&mut self, id: u64, force: [f32; 3]) -> Result<(), String> {
        self.world.apply_force(id, force)
    }

    pub fn apply_torque(&mut self, id: u64, torque: [f32; 3]) -> Result<(), String> {
        self.world.apply_torque(id, torque)
    }

    pub fn apply_force_at(
        &mut self,
        id: u64,
        point: [f32; 3],
        force: [f32; 3],
    ) -> Result<(), String> {
        self.world.apply_force_at(id, point, force)
    }

    pub fn clear_forces(&mut self, id: u64) -> Result<(), String> {
        self.world.clear_forces(id)
    }

    /// Change solid pair filtering for a preview collider, including fixed ones.
    pub fn set_collision_filter(
        &mut self,
        id: u64,
        filter: RigidCollisionFilter,
    ) -> Result<(), String> {
        self.world.set_collision_filter(id, filter)
    }

    /// Return a dynamic root's simulated transform with its authored scale.
    /// This is a preview pose and is not written back into the scene.
    pub fn pose(&self, id: u64) -> Result<Option<Transform>, String> {
        let Some(&scale) = self.dynamic_scales.get(&id) else {
            return Ok(None);
        };
        let body = self.world.body(id).ok_or("Missing rigid world body")?;
        Self::transform(body.position(), body.rotation(), scale).map(Some)
    }

    /// Interpolate between the last successful step's poses. Rotation uses
    /// shortest-arc quaternion interpolation. The authored scene stays unchanged.
    pub fn interpolated_pose(&self, id: u64, alpha: f32) -> Result<Option<Transform>, String> {
        if !(0. ..=1.).contains(&alpha) {
            return Err("Invalid rigid pose interpolation weight".into());
        }
        if alpha == 1. {
            return self.pose(id);
        }
        let Some(&scale) = self.dynamic_scales.get(&id) else {
            return Ok(None);
        };
        let &(previous_position, previous_rotation) = self
            .previous
            .get(&id)
            .ok_or("Missing previous rigid body")?;
        let current = self.world.body(id).ok_or("Missing rigid world body")?;
        let position = std::array::from_fn(|i| {
            previous_position[i] * (1. - alpha) + current.position()[i] * alpha
        });
        let rotation = previous_rotation.slerp(current.rotation(), alpha);
        Self::transform(position, rotation, scale).map(Some)
    }

    /// Return dynamic world poses in stable object-ID order for renderers that
    /// maintain their own scene snapshot.
    pub fn interpolated_poses(&self, alpha: f32) -> Result<Vec<(u64, Transform)>, String> {
        if !(0. ..=1.).contains(&alpha) {
            return Err("Invalid rigid pose interpolation weight".into());
        }
        self.dynamic_scales
            .keys()
            .map(|&id| {
                Ok((
                    id,
                    self.interpolated_pose(id, alpha)?
                        .ok_or("Missing dynamic preview pose")?,
                ))
            })
            .collect()
    }

    /// Build a renderable scene snapshot using interpolated dynamic poses.
    /// The source scene and simulation remain unchanged. The source must
    /// contain the same dynamic root colliders used to create this preview.
    pub fn preview_scene(&self, source: &Scene, alpha: f32) -> Result<Scene, String> {
        let mut scene = source.clone();
        self.apply_preview_poses(&mut scene, alpha)?;
        Ok(scene)
    }

    /// Update a caller-owned render snapshot in place. All poses are checked
    /// before any transform is changed. Simulated rotations may exceed the
    /// authored box limits, so this snapshot is intended for rendering only.
    pub fn apply_preview_poses(&self, scene: &mut Scene, alpha: f32) -> Result<(), String> {
        if !(0. ..=1.).contains(&alpha) {
            return Err("Invalid rigid pose interpolation weight".into());
        }
        let mut objects = HashMap::with_capacity(scene.objects.len());
        for (index, object) in scene.objects.iter().enumerate() {
            if objects.insert(object.id, index).is_some() {
                return Err("Duplicate preview object ID".into());
            }
        }
        let mut dynamic = std::collections::HashSet::new();
        for collider in scene.box_colliders.iter().filter(|c| c.body.is_some()) {
            if !dynamic.insert(collider.object) {
                return Err("Duplicate dynamic preview collider".into());
            }
        }
        if dynamic.len() != self.dynamic_scales.len()
            || self.dynamic_scales.keys().any(|id| !dynamic.contains(id))
        {
            return Err("Scene dynamic colliders do not match rigid preview".into());
        }
        let parents: std::collections::HashSet<_> =
            scene.objects.iter().filter_map(|o| o.parent).collect();
        let mut updates = Vec::new();
        for (id, pose) in self.interpolated_poses(alpha)? {
            let index = *objects.get(&id).ok_or("Missing dynamic preview object")?;
            if scene.objects[index].parent.is_some() || parents.contains(&id) {
                return Err("Rigid preview requires dynamic leaf roots".into());
            }
            updates.push((index, pose));
        }
        for (index, pose) in updates {
            scene.objects[index].transform = pose;
        }
        Ok(())
    }

    /// Resolve dynamic pose indices once for a reusable render snapshot.
    pub fn bind_preview_poses(&self, scene: &Scene) -> Result<SceneRigidPoseBindings, String> {
        let mut objects = HashMap::with_capacity(scene.objects.len());
        for (index, object) in scene.objects.iter().enumerate() {
            if objects.insert(object.id, index).is_some() {
                return Err("Duplicate preview object ID".into());
            }
        }
        let parents: std::collections::HashSet<_> =
            scene.objects.iter().filter_map(|o| o.parent).collect();
        let mut seen = std::collections::HashSet::new();
        let mut dynamic = Vec::new();
        for collider in &scene.box_colliders {
            if !seen.insert(collider.object) {
                return Err("Duplicate preview collider".into());
            }
            if collider.body.is_none() {
                continue;
            }
            let index = *objects
                .get(&collider.object)
                .ok_or("Missing dynamic preview object")?;
            if scene.objects[index].parent.is_some() || parents.contains(&collider.object) {
                return Err("Rigid preview requires dynamic leaf roots".into());
            }
            dynamic.push((collider.object, index));
        }
        dynamic.sort_unstable_by_key(|&(id, _)| id);
        if dynamic.len() != self.dynamic_scales.len()
            || dynamic
                .iter()
                .any(|(id, _)| !self.dynamic_scales.contains_key(id))
        {
            return Err("Scene dynamic colliders do not match rigid preview".into());
        }
        Ok(SceneRigidPoseBindings {
            objects: scene.objects.iter().map(|o| (o.id, o.parent)).collect(),
            colliders: scene
                .box_colliders
                .iter()
                .map(|c| (c.object, c.body.is_some()))
                .collect(),
            dynamic,
        })
    }

    /// Apply poses using a previously bound layout. Layout changes are
    /// rejected before any transforms are written. Returns changed object IDs.
    pub fn apply_bound_preview_poses(
        &self,
        scene: &mut Scene,
        bindings: &SceneRigidPoseBindings,
        alpha: f32,
    ) -> Result<Vec<u64>, String> {
        if !(0. ..=1.).contains(&alpha) {
            return Err("Invalid rigid pose interpolation weight".into());
        }
        if scene.objects.len() != bindings.objects.len()
            || scene.box_colliders.len() != bindings.colliders.len()
            || !scene
                .objects
                .iter()
                .zip(&bindings.objects)
                .all(|(o, &(id, parent))| o.id == id && o.parent == parent)
            || !scene
                .box_colliders
                .iter()
                .zip(&bindings.colliders)
                .all(|(c, &(id, dynamic))| c.object == id && c.body.is_some() == dynamic)
            || bindings.dynamic.len() != self.dynamic_scales.len()
            || bindings
                .dynamic
                .iter()
                .any(|(id, _)| !self.dynamic_scales.contains_key(id))
        {
            return Err("Rigid preview pose bindings are stale".into());
        }
        let mut updates = Vec::new();
        for &(id, index) in &bindings.dynamic {
            let pose = self
                .interpolated_pose(id, alpha)?
                .ok_or("Missing dynamic preview pose")?;
            if scene.objects[index].transform != pose {
                updates.push((id, index, pose));
            }
        }
        let mut changed = Vec::with_capacity(updates.len());
        for (id, index, pose) in updates {
            scene.objects[index].transform = pose;
            changed.push(id);
        }
        Ok(changed)
    }

    fn transform(
        position: [f32; 3],
        rotation: Rotation,
        scale: [f32; 3],
    ) -> Result<Transform, String> {
        let affine = Affine {
            basis: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]
                .map(|axis| rotation.rotate_vector(axis)),
            translation: position,
        };
        let mut pose = affine.to_transform()?;
        pose.scale = scale;
        Ok(pose)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{BoxBody, BoxCollider, Buoyancy, SceneObject};

    fn object(id: u64, parent: Option<u64>, transform: Transform) -> SceneObject {
        SceneObject {
            id,
            parent,
            mesh: None,
            material: None,
            name: id.to_string(),
            transform,
        }
    }

    fn scene() -> Scene {
        let mut scene = Scene::default();
        scene.objects.push(object(
            1,
            None,
            Transform {
                position: [0., 2., 0.],
                scale: [2., 1., 1.],
                ..Transform::default()
            },
        ));
        scene.objects.push(object(
            2,
            None,
            Transform {
                position: [0., -0.5, 0.],
                ..Transform::default()
            },
        ));
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        });
        scene.box_colliders.push(BoxCollider {
            object: 2,
            half_extents: [5., 0.5, 5.],
            trigger: false,
            body: None,
        });
        scene
    }

    #[test]
    fn authored_collision_filters_drive_rigid_preview_contacts() {
        let mut source = scene();
        source.objects[0].transform.position[1] = 0.25;
        assert_eq!(
            SceneRigidBoxes::from_scene_boxes(&source)
                .unwrap()
                .world()
                .contacts()
                .len(),
            1
        );
        source.box_collision_filters = vec![
            gana_core::BoxCollisionFilter {
                object: 1,
                membership: 1,
                mask: 2,
            },
            gana_core::BoxCollisionFilter {
                object: 2,
                membership: 2,
                mask: 0,
            },
        ];
        let decoded =
            gana_core::scene_io::decode(&gana_core::scene_io::encode(&source).unwrap()).unwrap();
        let mut preview = SceneRigidBoxes::from_scene_boxes(&decoded).unwrap();
        assert!(preview.world().contacts().is_empty());
        preview
            .set_collision_filter(
                2,
                RigidCollisionFilter {
                    membership: 2,
                    mask: 1,
                },
            )
            .unwrap();
        assert_eq!(preview.world().contacts().len(), 1);
        assert!(crate::PlaySession::new_with_colliders(
            &decoded,
            [10., 3., 0.],
            &decoded.box_colliders
        )
        .is_err());
        source
            .box_collision_filters
            .push(source.box_collision_filters[0]);
        assert!(SceneRigidBoxes::from_scene_boxes(&source).is_err());
    }

    #[test]
    fn dynamic_motion_controls_reject_fixed_and_invalid_inputs() {
        let mut preview = SceneRigidBoxes::from_scene_boxes(&scene()).unwrap();
        preview.set_velocity(1, [2., 0., 0.]).unwrap();
        preview.set_angular_velocity(1, [0., 1., 0.]).unwrap();
        preview.apply_angular_impulse(1, [0., 0.1, 0.]).unwrap();
        let before = preview.world().body(1).unwrap().clone();
        assert!(preview.set_velocity(1, [f32::NAN, 0., 0.]).is_err());
        assert!(preview.set_angular_velocity(2, [0.; 3]).is_err());
        assert!(preview.apply_angular_impulse(99, [0.; 3]).is_err());
        assert_eq!(preview.world().body(1).unwrap(), &before);
        preview.step(1. / 60.).unwrap();
        assert!(preview.pose(1).unwrap().unwrap().position[0] > 0.);
        assert!(preview.world().body(1).unwrap().angular_velocity()[1] > 0.);
    }

    #[test]
    fn preview_force_controls_wait_for_a_tick() {
        let mut preview = SceneRigidBoxes::from_scene_boxes(&scene()).unwrap();
        let mut clock = FixedClock::new(60., 4).unwrap();
        preview
            .apply_force_at(1, [0., 2.5, 0.], [6., 0., 0.])
            .unwrap();
        preview.apply_torque(1, [0., 1., 0.]).unwrap();
        let queued = preview.world().state_fingerprint();
        assert!(preview.apply_force(2, [1.; 3]).is_err());
        preview.advance_frame(&mut clock, 1. / 120.).unwrap();
        assert_eq!(clock.tick(), 0);
        assert_eq!(preview.world().state_fingerprint(), queued);
        preview.advance_frame(&mut clock, 1. / 120.).unwrap();
        assert_eq!(clock.tick(), 1);
        let body = preview.world().body(1).unwrap();
        assert!(body.velocity()[0] > 0.);
        assert!(body.angular_momentum()[1] > 0.);
        let velocity = body.velocity()[0];
        preview.advance_frame(&mut clock, 1. / 60.).unwrap();
        assert!((preview.world().body(1).unwrap().velocity()[0] - velocity).abs() < 1e-6);
    }

    #[test]
    fn shifting_preview_preserves_interpolated_history() {
        let source = scene();
        let mut preview = SceneRigidBoxes::from_scene_boxes(&source).unwrap();
        preview.set_velocity(1, [2., 0., 0.]).unwrap();
        preview.step(1. / 60.).unwrap();
        let before = preview.interpolated_pose(1, 0.5).unwrap().unwrap();
        preview.shift_origin([10., 2., 0.]).unwrap();
        let after = preview.interpolated_pose(1, 0.5).unwrap().unwrap();
        for i in 0..3 {
            assert!((after.position[i] - (before.position[i] - [10., 2., 0.][i])).abs() < 1e-5);
        }
        assert_eq!(before.rotation, after.rotation);
        let fingerprint = preview.world().state_fingerprint();
        assert!(preview.shift_origin([f32::INFINITY, 0., 0.]).is_err());
        assert_eq!(preview.world().state_fingerprint(), fingerprint);
        assert_eq!(preview.interpolated_pose(1, 0.5).unwrap().unwrap(), after);
        assert_eq!(source, scene());
    }

    #[test]
    fn rebasing_preview_keeps_world_positions_and_frame_atomic() {
        let mut preview = SceneRigidBoxes::from_scene_boxes(&scene()).unwrap();
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        let local = preview.world().body(1).unwrap().position();
        let world_position = origin.to_world(local).unwrap();
        assert_eq!(
            preview.rebase_origin(&mut origin, [100., 0., 0.]).unwrap(),
            None
        );
        assert_eq!(
            preview.rebase_origin(&mut origin, [5000., 0., 0.]).unwrap(),
            Some([5120., 0., 0.])
        );
        assert_eq!(
            origin
                .to_world(preview.world().body(1).unwrap().position())
                .unwrap(),
            world_position
        );
        let mut fractional = WorldOrigin::new(0.1, 1.).unwrap();
        let before = preview.world().state_fingerprint();
        assert!(preview
            .rebase_origin(&mut fractional, [2.1, 0., 0.])
            .is_err());
        assert_eq!(fractional.position(), [0.; 3]);
        assert_eq!(preview.world().state_fingerprint(), before);
    }

    #[test]
    fn rebased_force_replay_matches_fixed_tick_schedules() {
        let mut a = SceneRigidBoxes::from_scene_boxes(&scene()).unwrap();
        let mut b = a.clone();
        let mut ca = FixedClock::new(60., 4).unwrap();
        let mut cb = FixedClock::new(60., 4).unwrap();
        let mut oa = WorldOrigin::new(1024., 2048.).unwrap();
        let mut ob = oa;
        for _ in 0..60 {
            a.advance_frame(&mut ca, 1. / 60.).unwrap();
        }
        for _ in 0..30 {
            b.advance_frame(&mut cb, 1. / 30.).unwrap();
        }
        for (preview, origin) in [(&mut a, &mut oa), (&mut b, &mut ob)] {
            preview.rebase_origin(origin, [5000., 0., 0.]).unwrap();
            let point = preview.world().body(1).unwrap().position();
            preview
                .apply_force_at(1, [point[0], point[1] + 0.5, point[2]], [3., 0., 0.])
                .unwrap();
        }
        for _ in 0..60 {
            a.advance_frame(&mut ca, 1. / 60.).unwrap();
        }
        for _ in 0..30 {
            b.advance_frame(&mut cb, 1. / 30.).unwrap();
        }
        assert_eq!(ca.tick(), 120);
        assert_eq!(ca.tick(), cb.tick());
        assert_eq!(oa, ob);
        assert_eq!(a.world().state_fingerprint(), b.world().state_fingerprint());
        assert_eq!(a.pose(1).unwrap(), b.pose(1).unwrap());
    }

    #[test]
    fn scene_boxes_preview_preserves_authoring_and_scale() {
        let scene = scene();
        let original = scene.clone();
        let mut preview = SceneRigidBoxes::from_scene_boxes(&scene).unwrap();
        let initial = preview.pose(1).unwrap().unwrap();
        assert_eq!(initial.scale, [2., 1., 1.]);
        assert_eq!(initial.position, [0., 2., 0.]);
        assert!(preview.pose(2).unwrap().is_none());
        preview
            .apply_impulse_at(1, [0., 2.5, 0.], [1., 0., 0.])
            .unwrap();
        preview.step(1. / 60.).unwrap();
        let pose = preview.pose(1).unwrap().unwrap();
        assert!(pose.position[0] > 0.);
        assert!(pose.rotation[2].abs() > 0.);
        assert_eq!(pose.scale, initial.scale);
        assert_eq!(scene, original);
        assert!(preview.apply_impulse_at(2, [0.; 3], [1.; 3]).is_err());
    }

    #[test]
    fn preview_scene_applies_interpolated_poses_without_mutating_source() {
        let source = scene();
        let original = source.clone();
        let mut preview = SceneRigidBoxes::from_scene_boxes(&source).unwrap();
        preview.set_velocity(1, [3., 0., 0.]).unwrap();
        preview.step(1. / 60.).unwrap();
        let rendered = preview.preview_scene(&source, 0.5).unwrap();
        assert_eq!(
            rendered.objects[0].transform,
            preview.interpolated_pose(1, 0.5).unwrap().unwrap()
        );
        assert_eq!(rendered.objects[1], source.objects[1]);
        assert_eq!(source, original);
        assert!(preview.preview_scene(&source, f32::NAN).is_err());
        let mut render_cache = rendered.clone();
        preview.apply_preview_poses(&mut render_cache, 1.).unwrap();
        assert_eq!(
            render_cache.objects[0].transform,
            preview.pose(1).unwrap().unwrap()
        );
        assert_eq!(preview.interpolated_poses(0.5).unwrap().len(), 1);
        let mut mismatched = source.clone();
        mismatched.box_colliders[0].body = None;
        let before = mismatched.clone();
        assert!(preview.apply_preview_poses(&mut mismatched, 0.5).is_err());
        assert_eq!(mismatched, before);
        assert!(preview.preview_scene(&mismatched, 0.5).is_err());
    }

    #[test]
    fn preview_pose_updates_reject_invalid_layout_atomically() {
        let mut source = scene();
        source.objects.push(object(3, None, Transform::default()));
        source.box_colliders.push(BoxCollider {
            object: 3,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        });
        let mut preview = SceneRigidBoxes::from_scene_boxes(&source).unwrap();
        preview.set_velocity(1, [2., 0., 0.]).unwrap();
        preview.step(1. / 60.).unwrap();
        source.objects[2].parent = Some(2);
        let before = source.clone();
        assert!(preview.apply_preview_poses(&mut source, 1.).is_err());
        assert_eq!(source, before);
        source.objects[2].parent = None;
        source.objects[2].id = 1;
        let before = source.clone();
        assert!(preview.apply_preview_poses(&mut source, 1.).is_err());
        assert_eq!(source, before);
    }

    #[test]
    fn frame_to_scene_commits_physics_and_render_poses_together() {
        let source = scene();
        let mut preview = SceneRigidBoxes::from_scene_boxes(&source).unwrap();
        preview.set_velocity(1, [3., 0., 0.]).unwrap();
        let mut expected = preview.clone();
        let mut clock = FixedClock::new(60., 4).unwrap();
        let mut expected_clock = clock.clone();
        let mut render = source.clone();
        let mut invalid = source.clone();
        invalid.box_colliders[0].body = None;
        let fingerprint = preview.world().state_fingerprint();
        let before = invalid.clone();
        assert!(preview
            .advance_frame_to_scene(&mut clock, 1. / 40., &mut invalid, None, false)
            .is_err());
        assert_eq!(clock.tick(), 0);
        assert_eq!(preview.world().state_fingerprint(), fingerprint);
        assert_eq!(invalid, before);
        let expected_plan = expected
            .advance_frame(&mut expected_clock, 1. / 40.)
            .unwrap();
        let (plan, stats) = preview
            .advance_frame_to_scene(&mut clock, 1. / 40., &mut render, None, false)
            .unwrap();
        assert_eq!(plan.steps, expected_plan.steps);
        assert_eq!(stats.substeps, 2);
        assert_eq!(
            preview.world().state_fingerprint(),
            expected.world().state_fingerprint()
        );
        assert_eq!(
            render.objects[0].transform,
            expected
                .interpolated_pose(1, plan.alpha as f32)
                .unwrap()
                .unwrap()
        );
        assert_eq!(clock.tick(), expected_clock.tick());
    }

    #[test]
    fn bound_preview_updates_report_changes_and_reject_stale_layouts() {
        let source = scene();
        let mut preview = SceneRigidBoxes::from_scene_boxes(&source).unwrap();
        let bindings = preview.bind_preview_poses(&source).unwrap();
        let mut bound = source.clone();
        let mut unbound = source.clone();
        preview.set_velocity(1, [2., 0., 0.]).unwrap();
        preview.step(1. / 60.).unwrap();
        preview.apply_preview_poses(&mut unbound, 0.5).unwrap();
        assert_eq!(
            preview
                .apply_bound_preview_poses(&mut bound, &bindings, 0.5)
                .unwrap(),
            vec![1]
        );
        assert_eq!(bound, unbound);
        assert!(preview
            .apply_bound_preview_poses(&mut bound, &bindings, 0.5)
            .unwrap()
            .is_empty());
        bound.objects.swap(0, 1);
        let before = bound.clone();
        assert!(preview
            .apply_bound_preview_poses(&mut bound, &bindings, 1.)
            .is_err());
        assert_eq!(bound, before);
        let rebound = preview.bind_preview_poses(&bound).unwrap();
        assert_eq!(
            preview
                .apply_bound_preview_poses(&mut bound, &rebound, 1.)
                .unwrap(),
            vec![1]
        );
    }

    #[test]
    fn bound_frame_rolls_back_on_stale_bindings() {
        let source = scene();
        let mut preview = SceneRigidBoxes::from_scene_boxes(&source).unwrap();
        preview.set_velocity(1, [3., 0., 0.]).unwrap();
        let bindings = preview.bind_preview_poses(&source).unwrap();
        let mut render = source.clone();
        render.objects.swap(0, 1);
        let before = render.clone();
        let fingerprint = preview.world().state_fingerprint();
        let mut clock = FixedClock::new(60., 4).unwrap();
        assert!(preview
            .advance_frame_to_bound_scene(&mut clock, 1. / 40., &mut render, &bindings, None, false)
            .is_err());
        assert_eq!(clock.tick(), 0);
        assert_eq!(preview.world().state_fingerprint(), fingerprint);
        assert_eq!(render, before);
        let bindings = preview.bind_preview_poses(&render).unwrap();
        let (plan, _, changed) = preview
            .advance_frame_to_bound_scene(&mut clock, 1. / 40., &mut render, &bindings, None, false)
            .unwrap();
        assert_eq!(plan.steps, 1);
        assert_eq!(changed, vec![1]);
        assert_eq!(
            render.objects[1].transform,
            preview
                .interpolated_pose(1, plan.alpha as f32)
                .unwrap()
                .unwrap()
        );
    }

    #[test]
    #[ignore = "synthetic CPU benchmark"]
    fn benchmark_rigid_preview_scene_updates() {
        use std::{hint::black_box, time::Instant};
        let mut source = scene();
        for id in 3..=10_000 {
            source.objects.push(object(
                id,
                None,
                Transform {
                    position: [id as f32 * 3., 0., 0.],
                    ..Default::default()
                },
            ));
            if id <= 129 {
                source.box_colliders.push(BoxCollider {
                    object: id,
                    half_extents: [0.5; 3],
                    trigger: false,
                    body: Some(BoxBody::default()),
                });
            }
        }
        let mut preview = SceneRigidBoxes::from_scene_boxes(&source).unwrap();
        for (id, _) in preview.interpolated_poses(1.).unwrap() {
            preview.set_velocity(id, [1., 0., 0.]).unwrap();
        }
        preview.step(1. / 60.).unwrap();
        let mut snapshot = source.clone();
        let mut bound_snapshot = source.clone();
        let bindings = preview.bind_preview_poses(&source).unwrap();
        let mut reuse = Vec::new();
        let mut bound = Vec::new();
        let mut copy = Vec::new();
        for iteration in 0..15 {
            let alpha = if iteration % 2 == 0 { 0.25 } else { 0.75 };
            let start = Instant::now();
            preview
                .apply_preview_poses(black_box(&mut snapshot), alpha)
                .unwrap();
            black_box(&snapshot);
            reuse.push(start.elapsed());
            let start = Instant::now();
            black_box(
                preview
                    .apply_bound_preview_poses(black_box(&mut bound_snapshot), &bindings, alpha)
                    .unwrap(),
            );
            bound.push(start.elapsed());
            let start = Instant::now();
            black_box(preview.preview_scene(black_box(&source), alpha).unwrap());
            copy.push(start.elapsed());
        }
        reuse.sort_unstable();
        bound.sort_unstable();
        copy.sort_unstable();
        eprintln!(
            "10k objects, 128 dynamic poses, median reuse {:?}, bound {:?}, clone {:?}",
            reuse[7], bound[7], copy[7]
        );
    }

    #[test]
    fn scene_adapter_rejects_unsupported_continuous_pair_setting() {
        let mut source = scene();
        source.continuous_box_collisions = true;
        let error = SceneRigidBoxes::from_scene_boxes(&source).unwrap_err();
        assert!(error.contains("continuous box-to-box"));
        assert!(source.continuous_box_collisions);
        source.continuous_box_collisions = false;
        assert!(SceneRigidBoxes::from_scene_boxes(&source).is_ok());
    }

    #[test]
    fn scene_adapter_rejects_unsupported_trigger_buoyancy_and_shear() {
        let mut s = scene();
        s.box_colliders[1].trigger = true;
        assert!(SceneRigidBoxes::from_scene_boxes(&s).is_err());
        s.box_colliders[1].trigger = false;
        s.box_colliders[0].body.as_mut().unwrap().buoyancy = Some(Buoyancy::default());
        assert!(SceneRigidBoxes::from_scene_boxes(&s).is_err());
        let mut s = scene();
        s.objects.push(object(
            3,
            None,
            Transform {
                scale: [2., 1., 1.],
                ..Transform::default()
            },
        ));
        s.objects[1].parent = Some(3);
        s.objects[1].transform.rotation[1] = 45.;
        assert!(SceneRigidBoxes::from_scene_boxes(&s).is_err());
    }

    #[test]
    fn static_hierarchical_boxes_use_world_space_bounds() {
        let mut s = scene();
        s.objects.push(object(
            3,
            None,
            Transform {
                position: [5., 0., 0.],
                rotation: [0., 90., 0.],
                ..Transform::default()
            },
        ));
        s.objects[1].parent = Some(3);
        let preview = SceneRigidBoxes::from_scene_boxes(&s).unwrap();
        let p = preview.world().body(2).unwrap().position();
        assert!((p[0] - 5.).abs() < 1e-5);
        assert!((p[1] + 0.5).abs() < 1e-5);
    }

    #[test]
    fn preview_interpolates_position_and_rotation_between_successful_steps() {
        let mut preview = SceneRigidBoxes::from_scene_boxes(&scene()).unwrap();
        preview
            .apply_impulse_at(1, [0., 2.5, 0.], [3., 0., 0.])
            .unwrap();
        preview.step(1. / 30.).unwrap();
        let start = preview.interpolated_pose(1, 0.).unwrap().unwrap();
        let mid = preview.interpolated_pose(1, 0.5).unwrap().unwrap();
        let end = preview.interpolated_pose(1, 1.).unwrap().unwrap();
        assert_eq!(end, preview.pose(1).unwrap().unwrap());
        for i in 0..3 {
            assert!((mid.position[i] - (start.position[i] + end.position[i]) * 0.5).abs() < 1e-5);
        }
        assert!((mid.rotation[2] - end.rotation[2] * 0.5).abs() < 1e-3);
        assert!(preview.interpolated_pose(1, f32::NAN).is_err());
        assert!(preview.interpolated_pose(2, 0.5).unwrap().is_none());
        assert!(preview.step(-1.).is_err());
        assert_eq!(preview.interpolated_pose(1, 0.5).unwrap().unwrap(), mid);
        preview.step(0.).unwrap();
        assert_eq!(preview.interpolated_pose(1, 0.5).unwrap().unwrap(), mid);
    }

    #[test]
    fn serialized_rigid_preview_replays_across_frame_schedules() {
        let source = scene();
        let encoded = gana_core::scene_io::encode(&source).unwrap();
        let decoded = gana_core::scene_io::decode(&encoded).unwrap();
        let mut a = SceneRigidBoxes::from_scene_boxes(&decoded).unwrap();
        let mut b = SceneRigidBoxes::from_scene_boxes(&decoded).unwrap();
        for preview in [&mut a, &mut b] {
            preview
                .apply_impulse_at(1, [0., 2.5, 0.], [1., 0., 0.])
                .unwrap();
        }
        let mut clock_a = FixedClock::new(60., 4).unwrap();
        let mut clock_b = FixedClock::new(60., 4).unwrap();
        for _ in 0..180 {
            a.advance_frame(&mut clock_a, 1. / 60.).unwrap();
        }
        for _ in 0..90 {
            b.advance_frame(&mut clock_b, 1. / 30.).unwrap();
        }
        assert_eq!(clock_a.tick(), 180);
        assert_eq!(clock_a.tick(), clock_b.tick());
        assert_eq!(a.world().state_fingerprint(), b.world().state_fingerprint());
        assert_eq!(a.pose(1).unwrap(), b.pose(1).unwrap());
    }

    #[test]
    fn frame_clock_drives_fixed_steps_and_render_alpha() {
        let mut a = SceneRigidBoxes::from_scene_boxes(&scene()).unwrap();
        let mut b = a.clone();
        let mut clock_a = FixedClock::new(60., 4).unwrap();
        let mut clock_b = FixedClock::new(60., 4).unwrap();
        for _ in 0..120 {
            let plan = a.advance_frame(&mut clock_a, 1. / 120.).unwrap();
            assert!((0. ..=1.).contains(&plan.alpha));
            a.interpolated_pose(1, plan.alpha as f32).unwrap();
        }
        for _ in 0..60 {
            b.advance_frame(&mut clock_b, 1. / 60.).unwrap();
        }
        assert_eq!(clock_a.tick(), 60);
        assert_eq!(clock_a.tick(), clock_b.tick());
        assert_eq!(a.pose(1).unwrap(), b.pose(1).unwrap());
    }

    #[test]
    fn failed_frame_preserves_clock_and_preview() {
        let mut s = scene();
        s.objects[0].transform.position[0] = 999_999.;
        let mut preview = SceneRigidBoxes::from_scene_boxes(&s).unwrap();
        preview
            .apply_impulse_at(1, [999_999., 2., 0.], [1000., 0., 0.])
            .unwrap();
        let before = preview.pose(1).unwrap();
        let mut clock = FixedClock::new(60., 4).unwrap();
        assert!(preview.advance_frame(&mut clock, 0.05).is_err());
        assert_eq!(clock.tick(), 0);
        assert_eq!(preview.pose(1).unwrap(), before);
        let mut slow = FixedClock::new(5., 1).unwrap();
        assert!(preview.advance_frame(&mut slow, 0.01).is_err());
        assert_eq!(slow.tick(), 0);
    }
}
