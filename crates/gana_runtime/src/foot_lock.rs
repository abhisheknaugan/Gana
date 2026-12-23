use crate::{place_foot, FootPlacement, IkResult};
use gana_core::{JointPose, Skeleton};

/// A world-space foot contact. The normal is normalized when a lock is acquired.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootContact {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LockedFoot {
    pub contact: FootContact,
    pub weight: f32,
}

/// Skeleton-space settings for applying a world-space foot lock to a limb.
#[derive(Clone, Copy, Debug)]
pub struct FootLockRig {
    pub chain: [usize; 3],
    pub sole_up: [f32; 3],
    pub sole_height: f32,
    pub pole: [f32; 3],
}

/// Inputs for one animation frame of foot locking.
#[derive(Clone, Copy, Debug)]
pub struct FootLockFrame {
    pub dt: f32,
    pub planted: bool,
    pub contact: Option<FootContact>,
    pub skeleton_world: JointPose,
    pub rig: FootLockRig,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootLockSettings {
    pub blend_in_seconds: f32,
    pub blend_out_seconds: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Free,
    Locked,
    Releasing,
}

/// Retain a world-space contact while a foot is planted, then fade it out.
#[derive(Clone, Debug)]
pub struct FootLock {
    settings: FootLockSettings,
    phase: Phase,
    contact: Option<FootContact>,
    weight: f32,
}

impl FootLock {
    pub fn new(settings: FootLockSettings) -> Result<Self, String> {
        if !settings.blend_in_seconds.is_finite()
            || !settings.blend_out_seconds.is_finite()
            || settings.blend_in_seconds < 0.
            || settings.blend_out_seconds < 0.
        {
            return Err("Invalid foot lock blend times".into());
        }
        Ok(Self {
            settings,
            phase: Phase::Free,
            contact: None,
            weight: 0.,
        })
    }

    pub fn reset(&mut self) {
        self.phase = Phase::Free;
        self.contact = None;
        self.weight = 0.;
    }

    /// Current anchor and blend weight, including a fading release.
    pub fn current(&self) -> Option<LockedFoot> {
        self.contact.map(|contact| LockedFoot {
            contact,
            weight: self.weight,
        })
    }

    /// Update the lock and apply it to the pose as one operation.
    /// Failed application leaves both the lock and pose unchanged.
    pub fn update_and_apply(
        &mut self,
        skeleton: &Skeleton,
        pose: &mut [JointPose],
        frame: FootLockFrame,
    ) -> Result<Option<IkResult>, String> {
        let previous = self.clone();
        self.update(frame.dt, frame.planted, frame.contact)?;
        match self.apply(skeleton, pose, frame.skeleton_world, frame.rig) {
            Ok(result) => Ok(result),
            Err(error) => {
                *self = previous;
                Err(error)
            }
        }
    }

    /// Apply the current world-space anchor to a skeleton with a rigid world transform.
    pub fn apply(
        &self,
        skeleton: &Skeleton,
        pose: &mut [JointPose],
        skeleton_world: JointPose,
        rig: FootLockRig,
    ) -> Result<Option<IkResult>, String> {
        let Some(contact) = self.contact else {
            return Ok(None);
        };
        skeleton_world.validate()?;
        if skeleton_world.scale.iter().any(|v| (*v - 1.).abs() > 1e-5) {
            return Err("Foot lock requires unit world scale".into());
        }
        let inverse = skeleton_world.rotation.inverse();
        let delta = std::array::from_fn(|i| contact.position[i] - skeleton_world.translation[i]);
        let placement = FootPlacement {
            contact: inverse.rotate_vector(delta),
            normal: inverse.rotate_vector(contact.normal),
            sole_up: rig.sole_up,
            sole_height: rig.sole_height,
            pole: rig.pole,
            weight: self.weight,
        };
        place_foot(skeleton, pose, rig.chain, placement).map(Some)
    }

    /// The caller supplies the animation's planted state and the latest ground contact.
    /// A releasing lock finishes fading before it can acquire a new contact.
    pub fn update(
        &mut self,
        dt: f32,
        planted: bool,
        contact: Option<FootContact>,
    ) -> Result<Option<LockedFoot>, String> {
        if !dt.is_finite() || dt < 0. {
            return Err("Invalid foot lock time step".into());
        }
        let contact = contact
            .map(|mut c| {
                let length = c.normal.iter().map(|v| v * v).sum::<f32>().sqrt();
                if !c.position.iter().all(|v| v.is_finite()) || !length.is_finite() || length < 1e-7
                {
                    return Err("Invalid foot lock contact".to_string());
                }
                c.normal = c.normal.map(|v| v / length);
                Ok(c)
            })
            .transpose()?;
        if self.phase == Phase::Free && planted && contact.is_some() {
            self.contact = contact;
            self.phase = Phase::Locked;
        }
        if self.phase == Phase::Locked && (!planted || contact.is_none()) {
            self.phase = Phase::Releasing;
        }
        match self.phase {
            Phase::Locked => {
                self.weight = if self.settings.blend_in_seconds == 0. {
                    1.
                } else {
                    (self.weight + dt / self.settings.blend_in_seconds).min(1.)
                };
            }
            Phase::Releasing => {
                self.weight = if self.settings.blend_out_seconds == 0. {
                    0.
                } else {
                    (self.weight - dt / self.settings.blend_out_seconds).max(0.)
                };
                if self.weight == 0. {
                    self.reset();
                }
            }
            Phase::Free => {}
        }
        Ok(self.contact.map(|contact| LockedFoot {
            contact,
            weight: self.weight,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locked_foot_stays_at_world_contact_as_actor_moves() {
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
        let mut lock = FootLock::new(FootLockSettings {
            blend_in_seconds: 0.,
            blend_out_seconds: 0.2,
        })
        .unwrap();
        let contact = FootContact {
            position: [1., 1., 0.],
            normal: [0., 1., 0.],
        };
        let rig = FootLockRig {
            chain: [0, 1, 2],
            sole_up: [0., 1., 0.],
            sole_height: 0.,
            pole: [0., 1., 0.],
        };
        lock.update(0.1, true, Some(contact)).unwrap();
        for x in [0., 0.2] {
            let world = JointPose {
                translation: [x, 0., 0.],
                ..Default::default()
            };
            let mut pose = skeleton.rest_pose();
            let result = lock
                .apply(&skeleton, &mut pose, world, rig)
                .unwrap()
                .unwrap();
            assert!(result.target_error < 1e-4);
            assert!((result.end[0] + x - contact.position[0]).abs() < 1e-4);
        }
        let mut pose = skeleton.rest_pose();
        let before = pose.clone();
        let invalid = JointPose {
            scale: [2.; 3],
            ..Default::default()
        };
        assert!(lock.apply(&skeleton, &mut pose, invalid, rig).is_err());
        assert_eq!(pose, before);
        lock.reset();
        assert!(lock
            .apply(&skeleton, &mut pose, JointPose::default(), rig)
            .unwrap()
            .is_none());
        let frame = FootLockFrame {
            dt: 0.1,
            planted: true,
            contact: Some(contact),
            skeleton_world: invalid,
            rig,
        };
        assert!(lock.update_and_apply(&skeleton, &mut pose, frame).is_err());
        assert_eq!(pose, before);
        assert!(lock
            .apply(&skeleton, &mut pose, JointPose::default(), rig)
            .unwrap()
            .is_none());
        assert!(lock
            .update_and_apply(
                &skeleton,
                &mut pose,
                FootLockFrame {
                    skeleton_world: JointPose::default(),
                    ..frame
                }
            )
            .unwrap()
            .is_some());
    }

    #[test]
    fn lock_retains_anchor_until_release_finishes() {
        let mut lock = FootLock::new(FootLockSettings {
            blend_in_seconds: 0.2,
            blend_out_seconds: 0.4,
        })
        .unwrap();
        let a = FootContact {
            position: [1., 0., 0.],
            normal: [0., 2., 0.],
        };
        let b = FootContact {
            position: [2., 0., 0.],
            ..a
        };
        let first = lock.update(0.1, true, Some(a)).unwrap().unwrap();
        assert_eq!(first.weight, 0.5);
        assert_eq!(first.contact.normal, [0., 1., 0.]);
        assert_eq!(
            lock.update(0.1, true, Some(b)).unwrap().unwrap().contact,
            first.contact
        );
        assert_eq!(lock.update(0.2, false, None).unwrap().unwrap().weight, 0.5);
        assert!(lock.update(0.2, true, Some(b)).unwrap().is_none());
        assert_eq!(
            lock.update(0.2, true, Some(b))
                .unwrap()
                .unwrap()
                .contact
                .position,
            b.position
        );
    }

    #[test]
    fn invalid_updates_leave_lock_unchanged() {
        let mut lock = FootLock::new(FootLockSettings {
            blend_in_seconds: 0.,
            blend_out_seconds: 0.,
        })
        .unwrap();
        let contact = FootContact {
            position: [0.; 3],
            normal: [0., 1., 0.],
        };
        let before = lock.update(0., true, Some(contact)).unwrap();
        assert!(lock.update(f32::NAN, false, None).is_err());
        assert!(lock
            .update(
                0.,
                false,
                Some(FootContact {
                    normal: [0.; 3],
                    ..contact
                })
            )
            .is_err());
        assert_eq!(lock.update(0., true, Some(contact)).unwrap(), before);
        assert!(lock.update(0., false, None).unwrap().is_none());
        assert!(FootLock::new(FootLockSettings {
            blend_in_seconds: -1.,
            blend_out_seconds: 1.
        })
        .is_err());
    }
}
