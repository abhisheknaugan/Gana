use crate::{CameraSequence, CinematicPose};

#[derive(Clone, Debug)]
pub struct TimelineEvent {
    pub time: f64,
    pub name: String,
}

pub struct CinematicTimeline {
    camera: CameraSequence,
    events: Vec<TimelineEvent>,
    duration: f64,
}
impl CinematicTimeline {
    pub fn new(
        camera: CameraSequence,
        mut events: Vec<TimelineEvent>,
        duration: f64,
    ) -> Result<Self, String> {
        if !duration.is_finite()
            || duration <= 0.
            || duration < camera.duration()
            || events.len() > 65_536
            || events.iter().any(|e| {
                !e.time.is_finite() || e.time < 0. || e.time > duration || e.name.is_empty()
            })
        {
            return Err("Invalid cinematic timeline".into());
        }
        events.sort_by(|a, b| a.time.total_cmp(&b.time));
        Ok(Self {
            camera,
            events,
            duration,
        })
    }
    pub fn duration(&self) -> f64 {
        self.duration
    }

    pub fn sample(&self, time: f64) -> Result<CinematicPose, String> {
        self.camera.sample(time)
    }
}

#[derive(Clone, Debug)]
pub struct TimelinePlayer {
    time: f64,
    compensation: f64,
    pub playing: bool,
    pub looping: bool,
}
impl Default for TimelinePlayer {
    fn default() -> Self {
        Self {
            time: 0.,
            compensation: 0.,
            playing: false,
            looping: false,
        }
    }
}
impl TimelinePlayer {
    pub fn time(&self) -> f64 {
        self.time
    }
    pub fn seek(&mut self, time: f64, timeline: &CinematicTimeline) -> Result<(), String> {
        if !time.is_finite() {
            return Err("Invalid timeline time".into());
        }
        self.time = time.clamp(0., timeline.duration);
        self.compensation = 0.;
        Ok(())
    }
    /// Return markers crossed in (previous time, next time]. Seeking emits no markers.
    pub fn advance(
        &mut self,
        dt: f64,
        timeline: &CinematicTimeline,
    ) -> Result<Vec<TimelineEvent>, String> {
        if !dt.is_finite() || dt < 0. {
            return Err("Invalid timeline delta".into());
        }
        if !self.playing || dt == 0. {
            return Ok(Vec::new());
        }
        // Compensated summation keeps fixed-step markers aligned over many frames.
        let delta = dt - self.compensation;
        let end = self.time + delta;
        let compensation = (end - self.time) - delta;
        if !end.is_finite() || (self.looping && end / timeline.duration > 4096.) {
            return Err("Timeline step exceeds limit".into());
        }
        let end = if self.looping {
            end
        } else {
            end.min(timeline.duration)
        };
        let cycles = if self.looping {
            (end / timeline.duration).floor() as usize
        } else {
            0
        };
        let mut events = Vec::new();
        for cycle in 0..=cycles {
            let offset = cycle as f64 * timeline.duration;
            let first = timeline
                .events
                .partition_point(|e| offset + e.time <= self.time);
            let last = timeline.events.partition_point(|e| offset + e.time <= end);
            for event in &timeline.events[first..last] {
                if events.len() >= 65_536 {
                    return Err("Too many timeline events".into());
                }
                events.push(event.clone());
            }
        }
        if self.looping {
            self.time = end.rem_euclid(timeline.duration);
            self.compensation = if end >= timeline.duration {
                0.
            } else {
                compensation
            };
        } else {
            self.time = end;
            self.compensation = compensation;
            if end >= timeline.duration {
                self.playing = false;
            }
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CameraInterpolation, CameraKey};
    use gana_core::Rotation;
    #[test]
    fn timeline_fires_crossed_markers_across_loops() {
        let camera = CameraSequence::new(
            vec![CameraKey {
                time: 0.,
                position: [0.; 3],
                rotation: Rotation::default(),
                vertical_fov: 60.,
            }],
            CameraInterpolation::Linear,
        )
        .unwrap();
        let timeline = CinematicTimeline::new(
            camera,
            vec![TimelineEvent {
                time: 1.,
                name: "cue".into(),
            }],
            2.,
        )
        .unwrap();
        let mut player = TimelinePlayer {
            playing: true,
            looping: true,
            ..Default::default()
        };
        assert_eq!(player.advance(5., &timeline).unwrap().len(), 3);
        assert_eq!(player.time(), 1.);
        player.seek(0., &timeline).unwrap();
        assert!(player.advance(0.5, &timeline).unwrap().is_empty());
    }
}
