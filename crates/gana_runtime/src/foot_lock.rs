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
