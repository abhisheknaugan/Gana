use crate::{
    probe_foot_contact, FootContact, FootLock, FootLockFrame, FootLockRig, FootLockSettings,
    IkResult, LockedFoot, TerrainCollision, TerrainFootProbe,
};
use gana_core::{JointPose, Skeleton};

/// World-space thresholds for detecting a planted foot from the uncorrected animation.
#[derive(Clone, Copy, Debug)]
pub struct FootPlantSettings {
    pub enter_speed: f32,
    pub exit_speed: f32,
    pub enter_height: f32,
    pub exit_height: f32,
    pub enter_seconds: f32,
}

#[derive(Clone, Debug)]
pub struct FootPlantDetector {
    settings: FootPlantSettings,
    previous: Option<[f32; 3]>,
    candidate_seconds: f32,
    planted: bool,
}

/// World-space inputs from the uncorrected animation and ground query.
#[derive(Clone, Copy, Debug)]
pub struct FootPlantFrame {
    pub dt: f32,
    pub sole_world: [f32; 3],
    pub contact: Option<FootContact>,
    pub skeleton_world: JointPose,
    pub rig: FootLockRig,
}

/// Inputs for a plant frame using cached world terrain.
#[derive(Clone, Copy, Debug)]
pub struct TerrainPlantFrame {
    pub dt: f32,
    pub sole_world: [f32; 3],
    pub skeleton_world: JointPose,
    pub rig: FootLockRig,
    pub probe: TerrainFootProbe,
}

/// A terrain frame whose sole sample is derived from the uncorrected pose.
#[derive(Clone, Copy, Debug)]
pub struct TerrainPosePlantFrame {
    pub dt: f32,
    pub skeleton_world: JointPose,
    pub rig: FootLockRig,
    pub probe: TerrainFootProbe,
}

/// Find the sole point in world space before applying foot correction.
pub fn animated_sole_world(
    skeleton: &Skeleton,
    pose: &[JointPose],
    skeleton_world: JointPose,
    rig: FootLockRig,
) -> Result<[f32; 3], String> {
    skeleton_world.validate()?;
    let norm = rig.sole_up.iter().map(|v| v * v).sum::<f32>().sqrt();
    if skeleton_world.scale.iter().any(|v| (*v - 1.).abs() > 1e-5)
        || !norm.is_finite()
        || norm < 1e-7
        || !rig.sole_height.is_finite()
        || rig.sole_height < 0.
    {
        return Err("Invalid animated sole transform".into());
    }
    let global = skeleton.global_pose(pose)?;
    let foot = JointPose::from_affine(*global.get(rig.chain[2]).ok_or("Invalid foot joint")?)?;
    if foot.scale.iter().any(|v| (*v - 1.).abs() > 1e-5) {
        return Err("Animated sole requires unit foot scale".into());
    }
    let up = foot.rotation.rotate_vector(rig.sole_up.map(|v| v / norm));
    let sole = std::array::from_fn(|i| foot.translation[i] - up[i] * rig.sole_height);
    let world = skeleton_world.rotation.rotate_vector(sole);
    let world = std::array::from_fn(|i| world[i] + skeleton_world.translation[i]);
    if !world.iter().all(|v| v.is_finite()) {
        return Err("Animated sole overflow".into());
    }
    Ok(world)
}

/// Detect plants and retain their contacts before applying foot IK.
#[derive(Clone, Debug)]
pub struct FootPlantController {
    detector: FootPlantDetector,
    lock: FootLock,
}

/// Detection and lock state can differ while a contact fades out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootPlantStatus {
    pub planted: bool,
    pub lock: Option<LockedFoot>,
}

/// Apply two independently tracked feet to a single pose.
#[derive(Clone, Debug)]
pub struct BipedFootPlants {
    feet: [FootPlantController; 2],
}

impl BipedFootPlants {
    pub fn new(plant: [FootPlantSettings; 2], lock: [FootLockSettings; 2]) -> Result<Self, String> {
        Ok(Self {
            feet: [
                FootPlantController::new(plant[0], lock[0])?,
                FootPlantController::new(plant[1], lock[1])?,
            ],
        })
    }

    pub fn reset(&mut self) {
        for foot in &mut self.feet {
            foot.reset();
        }
    }

    pub fn status(&self) -> [FootPlantStatus; 2] {
        [self.feet[0].status(), self.feet[1].status()]
    }

    /// Derive both sole samples from the original pose before either foot is corrected.
    pub fn update_from_pose_on_terrain(
        &mut self,
        skeleton: &Skeleton,
        pose: &mut [JointPose],
        terrain: &TerrainCollision,
        frames: [TerrainPosePlantFrame; 2],
    ) -> Result<[Option<IkResult>; 2], String> {
        let mut samples = Vec::with_capacity(2);
        for frame in frames {
            samples.push(TerrainPlantFrame {
                dt: frame.dt,
                sole_world: animated_sole_world(skeleton, pose, frame.skeleton_world, frame.rig)?,
                skeleton_world: frame.skeleton_world,
                rig: frame.rig,
                probe: frame.probe,
            });
        }
        self.update_on_terrain(skeleton, pose, terrain, [samples[0], samples[1]])
    }

    /// Probe both feet against the uncorrected pose, then solve in array order.
    /// A failure leaves both controllers and the input pose unchanged.
    pub fn update_on_terrain(
        &mut self,
        skeleton: &Skeleton,
        pose: &mut [JointPose],
        terrain: &TerrainCollision,
        frames: [TerrainPlantFrame; 2],
    ) -> Result<[Option<IkResult>; 2], String> {
        let mut contacts = [None; 2];
        for i in 0..2 {
            contacts[i] = probe_foot_contact(
                skeleton,
                pose,
                frames[i].rig.chain,
                terrain,
                frames[i].skeleton_world,
                frames[i].probe,
            )?;
        }
        let mut next = self.clone();
        let mut next_pose = pose.to_vec();
        let mut results = [None; 2];
        for i in 0..2 {
            results[i] = next.feet[i].update_and_apply(
                skeleton,
                &mut next_pose,
                FootPlantFrame {
                    dt: frames[i].dt,
                    sole_world: frames[i].sole_world,
                    contact: contacts[i],
                    skeleton_world: frames[i].skeleton_world,
                    rig: frames[i].rig,
                },
            )?;
        }
        pose.copy_from_slice(&next_pose);
        *self = next;
        Ok(results)
    }
}

impl FootPlantController {
    pub fn new(plant: FootPlantSettings, lock: FootLockSettings) -> Result<Self, String> {
        Ok(Self {
            detector: FootPlantDetector::new(plant)?,
            lock: FootLock::new(lock)?,
        })
    }

    pub fn reset(&mut self) {
        self.detector.reset();
        self.lock.reset();
    }

    pub fn status(&self) -> FootPlantStatus {
        FootPlantStatus {
            planted: self.detector.planted,
            lock: self.lock.current(),
        }
    }

    /// Derive the sole sample from the uncorrected pose before probing terrain.
    pub fn update_from_pose_on_terrain(
        &mut self,
        skeleton: &Skeleton,
        pose: &mut [JointPose],
        terrain: &TerrainCollision,
        frame: TerrainPosePlantFrame,
    ) -> Result<Option<IkResult>, String> {
        let sole_world = animated_sole_world(skeleton, pose, frame.skeleton_world, frame.rig)?;
        self.update_on_terrain(
            skeleton,
            pose,
            terrain,
            TerrainPlantFrame {
                dt: frame.dt,
                sole_world,
                skeleton_world: frame.skeleton_world,
                rig: frame.rig,
                probe: frame.probe,
            },
        )
    }

    /// Query terrain, detect a plant and apply the retained contact.
    pub fn update_on_terrain(
        &mut self,
        skeleton: &Skeleton,
        pose: &mut [JointPose],
        terrain: &TerrainCollision,
        frame: TerrainPlantFrame,
    ) -> Result<Option<IkResult>, String> {
        let contact = probe_foot_contact(
            skeleton,
            pose,
            frame.rig.chain,
            terrain,
            frame.skeleton_world,
            frame.probe,
        )?;
        self.update_and_apply(
            skeleton,
            pose,
            FootPlantFrame {
                dt: frame.dt,
                sole_world: frame.sole_world,
                contact,
                skeleton_world: frame.skeleton_world,
                rig: frame.rig,
            },
        )
    }

    /// The sole sample must come from the pose before foot correction.
    /// Failed IK restores both the detector and the lock.
    pub fn update_and_apply(
        &mut self,
        skeleton: &Skeleton,
        pose: &mut [JointPose],
        frame: FootPlantFrame,
    ) -> Result<Option<IkResult>, String> {
        let previous = self.clone();
        let planted = self
            .detector
            .update(frame.dt, frame.sole_world, frame.contact)?;
        let result = self.lock.update_and_apply(
            skeleton,
            pose,
            FootLockFrame {
                dt: frame.dt,
                planted,
                contact: frame.contact,
                skeleton_world: frame.skeleton_world,
                rig: frame.rig,
            },
        );
        if result.is_err() {
            *self = previous;
        }
        result
    }
}

impl FootPlantDetector {
    pub fn new(settings: FootPlantSettings) -> Result<Self, String> {
        let values = [
            settings.enter_speed,
            settings.exit_speed,
            settings.enter_height,
            settings.exit_height,
            settings.enter_seconds,
        ];
        if values.iter().any(|v| !v.is_finite() || *v < 0.)
            || settings.enter_speed > settings.exit_speed
            || settings.enter_height > settings.exit_height
        {
            return Err("Invalid foot plant thresholds".into());
        }
        Ok(Self {
            settings,
            previous: None,
            candidate_seconds: 0.,
            planted: false,
        })
    }

    pub fn reset(&mut self) {
        self.previous = None;
        self.candidate_seconds = 0.;
        self.planted = false;
    }

    /// Use the animated sole position before IK. A missing contact releases the plant.
    /// The first sample establishes velocity history and cannot plant.
    pub fn update(
        &mut self,
        dt: f32,
        sole: [f32; 3],
        contact: Option<FootContact>,
    ) -> Result<bool, String> {
        if !dt.is_finite() || dt <= 0. || !sole.iter().all(|v| v.is_finite()) {
            return Err("Invalid foot plant sample".into());
        }
        let height = contact
            .map(|c| {
                let norm = c.normal.iter().map(|v| v * v).sum::<f32>().sqrt();
                if !c.position.iter().all(|v| v.is_finite()) || !norm.is_finite() || norm < 1e-7 {
                    return Err("Invalid foot plant contact".to_string());
                }
                let height = (0..3)
                    .map(|i| (sole[i] - c.position[i]) * c.normal[i] / norm)
                    .sum::<f32>()
                    .abs();
                if !height.is_finite() {
                    return Err("Foot plant height overflow".into());
                }
                Ok(height)
            })
            .transpose()?;
        let speed = self
            .previous
            .map(|p| (0..3).map(|i| (sole[i] - p[i]).powi(2)).sum::<f32>().sqrt() / dt);
        if speed.is_some_and(|v| !v.is_finite()) {
            return Err("Foot plant speed overflow".into());
        }
        self.previous = Some(sole);
        if self.planted {
            if speed.is_none_or(|s| s > self.settings.exit_speed)
                || height.is_none_or(|h| h > self.settings.exit_height)
            {
                self.planted = false;
                self.candidate_seconds = 0.;
            }
        } else if speed.is_some_and(|s| s <= self.settings.enter_speed)
            && height.is_some_and(|h| h <= self.settings.enter_height)
        {
            self.candidate_seconds = (self.candidate_seconds + dt).min(self.settings.enter_seconds);
            if self.candidate_seconds >= self.settings.enter_seconds {
                self.planted = true;
            }
        } else {
            self.candidate_seconds = 0.;
        }
        Ok(self.planted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn animated_sole_uses_foot_and_world_rotations() {
        use gana_core::{Joint, Rotation};
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let turn = Rotation::from_xyzw([0., 0., half, half]).unwrap();
        let skeleton = Skeleton::new(vec![Joint {
            name: "foot".into(),
            parent: None,
            rest: JointPose {
                translation: [1., 2., 0.],
                rotation: turn,
                ..Default::default()
            },
        }])
        .unwrap();
        let world = JointPose {
            translation: [3., 4., 0.],
            rotation: turn,
            ..Default::default()
        };
        let rig = FootLockRig {
            chain: [0, 0, 0],
            sole_up: [0., 2., 0.],
            sole_height: 0.2,
            pole: [0.; 3],
        };
        let sole = animated_sole_world(&skeleton, &skeleton.rest_pose(), world, rig).unwrap();
        assert!((sole[0] - 1.).abs() < 1e-5 && (sole[1] - 5.2).abs() < 1e-5);
        assert!(animated_sole_world(
            &skeleton,
            &skeleton.rest_pose(),
            JointPose {
                scale: [2.; 3],
                ..world
            },
            rig
        )
        .is_err());
    }
    #[test]
    fn terrain_controller_keeps_contact_when_actor_moves() {
        use gana_core::{HeightField, Joint, MeshAsset, Scene, SceneObject, TerrainAsset};
        let field = HeightField::flat(5, 5, 1., 0.).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Ground".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Ground".into(),
            transform: Default::default(),
        });
        let terrain = TerrainCollision::new(&scene).unwrap();
        let skeleton = Skeleton::new(
            (0_usize..3)
                .map(|i| Joint {
                    name: i.to_string(),
                    parent: i.checked_sub(1),
                    rest: JointPose {
                        translation: if i == 0 { [0.; 3] } else { [1., 0., 0.] },
                        ..Default::default()
                    },
                })
                .collect(),
        )
        .unwrap();
        let mut controller = FootPlantController::new(
            FootPlantSettings {
                enter_speed: 1.,
                exit_speed: 2.,
                enter_height: 0.1,
                exit_height: 0.2,
                enter_seconds: 0.,
            },
            FootLockSettings {
                blend_in_seconds: 0.,
                blend_out_seconds: 0.,
            },
        )
        .unwrap();
        let frame = TerrainPlantFrame {
            dt: 0.1,
            sole_world: [0., 0.05, 0.],
            skeleton_world: JointPose {
                translation: [-2., 0.05, 0.],
                ..Default::default()
            },
            rig: FootLockRig {
                chain: [0, 1, 2],
                sole_up: [0., 1., 0.],
                sole_height: 0.05,
                pole: [0., 1., 0.],
            },
            probe: TerrainFootProbe {
                up: 0.1,
                down: 0.2,
                sole_up: [0., 1., 0.],
                sole_height: 0.05,
                pole: [0., 1., 0.],
                weight: 1.,
                max_slope_degrees: 45.,
                exclude: None,
            },
        };
        let mut pose = skeleton.rest_pose();
        assert!(controller
            .update_on_terrain(&skeleton, &mut pose, &terrain, frame)
            .unwrap()
            .is_none());
        assert!(controller
            .update_on_terrain(&skeleton, &mut pose, &terrain, frame)
            .unwrap()
            .is_some());
        pose = skeleton.rest_pose();
        let moved = TerrainPlantFrame {
            sole_world: [0.05, 0.05, 0.],
            skeleton_world: JointPose {
                translation: [-1.95, 0.05, 0.],
                ..Default::default()
            },
            ..frame
        };
        let result = controller
            .update_on_terrain(&skeleton, &mut pose, &terrain, moved)
            .unwrap()
            .unwrap();
        assert!((result.end[0] + moved.skeleton_world.translation[0]).abs() < 1e-4);
        let excluded = TerrainPlantFrame {
            probe: TerrainFootProbe {
                exclude: Some(1),
                ..frame.probe
            },
            ..moved
        };
        assert!(controller
            .update_on_terrain(&skeleton, &mut pose, &terrain, excluded)
            .unwrap()
            .is_none());
        let plant = FootPlantSettings {
            enter_speed: 1.,
            exit_speed: 2.,
            enter_height: 0.1,
            exit_height: 0.2,
            enter_seconds: 0.,
        };
        let lock = FootLockSettings {
            blend_in_seconds: 0.,
            blend_out_seconds: 0.,
        };
        let mut biped = BipedFootPlants::new([plant; 2], [lock; 2]).unwrap();
        pose = skeleton.rest_pose();
        assert!(biped
            .update_on_terrain(&skeleton, &mut pose, &terrain, [frame; 2])
            .unwrap()
            .iter()
            .all(Option::is_none));
        let bad = TerrainPlantFrame {
            rig: FootLockRig {
                sole_height: -1.,
                ..frame.rig
            },
            ..frame
        };
        assert!(biped
            .update_on_terrain(&skeleton, &mut pose, &terrain, [frame, bad])
            .is_err());
        assert_eq!(pose, skeleton.rest_pose());
        assert!(biped
            .update_on_terrain(&skeleton, &mut pose, &terrain, [frame; 2])
            .unwrap()
            .iter()
            .all(Option::is_some));
        biped.reset();
        pose = skeleton.rest_pose();
        let derived = TerrainPosePlantFrame {
            dt: frame.dt,
            skeleton_world: frame.skeleton_world,
            rig: frame.rig,
            probe: frame.probe,
        };
        let sole =
            animated_sole_world(&skeleton, &pose, derived.skeleton_world, derived.rig).unwrap();
        assert!(sole.iter().all(|v| v.abs() < 1e-5));
        assert!(biped
            .update_from_pose_on_terrain(&skeleton, &mut pose, &terrain, [derived; 2])
            .unwrap()
            .iter()
            .all(Option::is_none));
        assert!(biped
            .update_from_pose_on_terrain(&skeleton, &mut pose, &terrain, [derived; 2])
            .unwrap()
            .iter()
            .all(Option::is_some));
        assert!(biped
            .status()
            .iter()
            .all(|s| s.planted && s.lock.is_some_and(|l| l.weight == 1.)));
        biped.reset();
        assert!(biped
            .status()
            .iter()
            .all(|s| !s.planted && s.lock.is_none()));
    }
    #[test]
    fn controller_locks_detected_contact_and_rolls_back_failed_frames() {
        use gana_core::Joint;
        let skeleton = Skeleton::new(
            (0_usize..3)
                .map(|i| Joint {
                    name: i.to_string(),
                    parent: i.checked_sub(1),
                    rest: JointPose {
                        translation: if i == 0 { [0.; 3] } else { [1., 0., 0.] },
                        ..Default::default()
                    },
                })
                .collect(),
        )
        .unwrap();
        let mut controller = FootPlantController::new(
            FootPlantSettings {
                enter_speed: 2.,
                exit_speed: 3.,
                enter_height: 0.05,
                exit_height: 0.1,
                enter_seconds: 0.,
            },
            FootLockSettings {
                blend_in_seconds: 0.,
                blend_out_seconds: 0.2,
            },
        )
        .unwrap();
        let frame = FootPlantFrame {
            dt: 0.1,
            sole_world: [2., 0., 0.],
            contact: Some(FootContact {
                position: [2., 0., 0.],
                normal: [0., 1., 0.],
            }),
            skeleton_world: JointPose::default(),
            rig: FootLockRig {
                chain: [0, 1, 2],
                sole_up: [0., 1., 0.],
                sole_height: 0.,
                pole: [0., 1., 0.],
            },
        };
        let mut pose = skeleton.rest_pose();
        assert!(controller
            .update_and_apply(&skeleton, &mut pose, frame)
            .unwrap()
            .is_none());
        let invalid = FootPlantFrame {
            skeleton_world: JointPose {
                scale: [2.; 3],
                ..Default::default()
            },
            ..frame
        };
        assert!(controller
            .update_and_apply(&skeleton, &mut pose, invalid)
            .is_err());
        assert_eq!(pose, skeleton.rest_pose());
        assert!(controller
            .update_and_apply(&skeleton, &mut pose, frame)
            .unwrap()
            .is_some());
        pose = skeleton.rest_pose();
        let moved = FootPlantFrame {
            sole_world: [2.1, 0., 0.],
            skeleton_world: JointPose {
                translation: [0.1, 0., 0.],
                ..Default::default()
            },
            ..frame
        };
        let result = controller
            .update_and_apply(&skeleton, &mut pose, moved)
            .unwrap()
            .unwrap();
        assert!((result.end[0] + 0.1 - 2.).abs() < 1e-4);
        controller.reset();
        assert!(controller
            .update_and_apply(&skeleton, &mut pose, frame)
            .unwrap()
            .is_none());
    }
    fn settings() -> FootPlantSettings {
        FootPlantSettings {
            enter_speed: 0.2,
            exit_speed: 0.8,
            enter_height: 0.03,
            exit_height: 0.08,
            enter_seconds: 0.1,
        }
    }
    #[test]
    fn plant_hysteresis_and_contact_loss() {
        let mut detector = FootPlantDetector::new(settings()).unwrap();
        let ground = Some(FootContact {
            position: [0.; 3],
            normal: [0., 1., 0.],
        });
        assert!(!detector.update(0.05, [0.; 3], ground).unwrap());
        assert!(!detector.update(0.05, [0.; 3], ground).unwrap());
        assert!(detector.update(0.05, [0.; 3], ground).unwrap());
        assert!(!detector.update(0.05, [0.02, 0.04, 0.], ground).unwrap());
        detector.reset();
        assert!(!detector.update(0.1, [0.; 3], ground).unwrap());
        assert!(detector.update(0.1, [0.; 3], ground).unwrap());
        assert!(!detector.update(0.1, [0.; 3], None).unwrap());
    }
    #[test]
    fn invalid_plant_samples_do_not_change_history() {
        let mut detector = FootPlantDetector::new(settings()).unwrap();
        detector.update(0.1, [0.; 3], None).unwrap();
        assert!(detector.update(f32::NAN, [1.; 3], None).is_err());
        assert!(detector
            .update(
                0.1,
                [0.; 3],
                Some(FootContact {
                    position: [0.; 3],
                    normal: [0.; 3]
                })
            )
            .is_err());
        assert_eq!(detector.previous, Some([0.; 3]));
        assert!(FootPlantDetector::new(FootPlantSettings {
            exit_speed: 0.1,
            ..settings()
        })
        .is_err());
    }
}
