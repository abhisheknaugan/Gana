use crate::{CameraSequence, CinematicPose};
use std::fmt::Write;

const MAX_TIMELINE_BYTES: usize = 32 * 1024 * 1024;
const MAX_EVENT_NAME_BYTES: usize = 4096;

/// Stable FNV-1a identifier for a UTF-8 cue name. Renaming a cue changes its ID.
pub fn cinematic_marker_id(name: &str) -> u64 {
    name.bytes().fold(0xcbf29ce484222325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    })
}

#[derive(Clone, Debug)]
pub struct TimelineEvent {
    pub time: f64,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct CinematicTimeline {
    camera: CameraSequence,
    events: Vec<TimelineEvent>,
    duration: f64,
}
impl CinematicTimeline {
    /// Shift camera keys while preserving duration and marker names and times.
    pub fn shifted_origin(&self, delta: [f32; 3]) -> Result<Self, String> {
        Self::new(
            self.camera.shifted_origin(delta)?,
            self.events.clone(),
            self.duration,
        )
    }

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
                !e.time.is_finite()
                    || e.time < 0.
                    || e.time > duration
                    || e.name.is_empty()
                    || e.name.len() > MAX_EVENT_NAME_BYTES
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
    pub fn camera(&self) -> &CameraSequence {
        &self.camera
    }

    pub fn events(&self) -> &[TimelineEvent] {
        &self.events
    }

    /// Encode markers and the embedded camera in a versioned portable file.
    pub fn encode(&self) -> Result<String, String> {
        let mut out = format!("gana-cinematic 1\nduration {}\n", self.duration);
        for event in &self.events {
            write!(out, "event {} ", event.time).map_err(|e| e.to_string())?;
            for byte in event.name.as_bytes() {
                write!(out, "{byte:02x}").map_err(|e| e.to_string())?;
            }
            out.push('\n');
            if out.len() > MAX_TIMELINE_BYTES {
                return Err("Cinematic timeline exceeds size limit".into());
            }
        }
        out.push_str("camera\n");
        out.push_str(&self.camera.encode()?);
        if out.len() > MAX_TIMELINE_BYTES {
            return Err("Cinematic timeline exceeds size limit".into());
        }
        Ok(out)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_TIMELINE_BYTES {
            return Err("Cinematic timeline exceeds size limit".into());
        }
        let normalized;
        let text = if text.contains("\r\n") {
            normalized = text.replace("\r\n", "\n");
            normalized.as_str()
        } else {
            text
        };
        let (header, camera) = text
            .split_once("\ncamera\n")
            .ok_or("Missing cinematic camera")?;
        let mut lines = header.lines();
        if lines.next() != Some("gana-cinematic 1") {
            return Err("Unsupported cinematic timeline format".into());
        }
        let duration = lines
            .next()
            .and_then(|s| s.strip_prefix("duration "))
            .ok_or("Missing cinematic duration")?
            .parse::<f64>()
            .map_err(|_| "Invalid cinematic duration")?;
        let mut events = Vec::new();
        for line in lines {
            if events.len() >= 65_536 {
                return Err("Too many cinematic events".into());
            }
            let record = line
                .strip_prefix("event ")
                .ok_or("Invalid cinematic event")?;
            let (time, name) = record.split_once(' ').ok_or("Invalid cinematic event")?;
            let time = time
                .parse::<f64>()
                .map_err(|_| "Invalid cinematic event time")?;
            if name.is_empty() || name.len() % 2 != 0 || name.len() > MAX_EVENT_NAME_BYTES * 2 {
                return Err("Invalid cinematic event name".into());
            }
            let digit = |b: u8| match b {
                b'0'..=b'9' => Ok(b - b'0'),
                b'a'..=b'f' => Ok(b - b'a' + 10),
                b'A'..=b'F' => Ok(b - b'A' + 10),
                _ => Err("Invalid cinematic event name"),
            };
            let bytes = name
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| Ok((digit(pair[0])? << 4) | digit(pair[1])?))
                .collect::<Result<Vec<_>, &str>>()
                .map_err(|e| e.to_string())?;
            let name = String::from_utf8(bytes).map_err(|_| "Invalid cinematic event UTF-8")?;
            events.push(TimelineEvent { time, name });
        }
        Self::new(CameraSequence::decode(camera)?, events, duration)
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
    initial_markers_pending: bool,
    pub playing: bool,
    pub looping: bool,
}
impl Default for TimelinePlayer {
    fn default() -> Self {
        Self {
            time: 0.,
            compensation: 0.,
            initial_markers_pending: true,
            playing: false,
            looping: false,
        }
    }
}
impl TimelinePlayer {
    pub(crate) fn encode_checkpoint(&self) -> String {
        format!(
            "gana-timeline-player 1\n{} {} {} {} {}\n",
            self.time.to_bits(),
            self.compensation.to_bits(),
            u8::from(self.initial_markers_pending),
            u8::from(self.playing),
            u8::from(self.looping)
        )
    }

    pub(crate) fn decode_checkpoint(
        text: &str,
        timeline: &CinematicTimeline,
    ) -> Result<Self, String> {
        let mut lines = text.lines();
        if lines.next() != Some("gana-timeline-player 1") {
            return Err("Unsupported timeline player checkpoint".into());
        }
        let fields: Vec<_> = lines
            .next()
            .ok_or("Missing timeline player state")?
            .split_whitespace()
            .collect();
        let [time, compensation, initial, playing, looping] = fields.as_slice() else {
            return Err("Invalid timeline player state".into());
        };
        if lines.next().is_some() {
            return Err("Unexpected timeline player data".into());
        }
        let float = |s: &str| -> Result<f64, String> {
            Ok(f64::from_bits(
                s.parse().map_err(|_| "Invalid timeline number")?,
            ))
        };
        let boolean = |s: &str| match s {
            "0" => Ok(false),
            "1" => Ok(true),
            _ => Err("Invalid timeline flag".to_string()),
        };
        let time = float(time)?;
        let compensation = float(compensation)?;
        let initial_markers_pending = boolean(initial)?;
        if !time.is_finite()
            || !(0.0..=timeline.duration()).contains(&time)
            || !compensation.is_finite()
            || compensation.abs() > time.max(1.) * f64::EPSILON * 2.
            || (initial_markers_pending && (time != 0. || compensation != 0.))
        {
            return Err("Invalid timeline player time".into());
        }
        Ok(Self {
            time,
            compensation,
            initial_markers_pending,
            playing: boolean(playing)?,
            looping: boolean(looping)?,
        })
    }

    pub fn time(&self) -> f64 {
        self.time
    }
    pub fn seek(&mut self, time: f64, timeline: &CinematicTimeline) -> Result<(), String> {
        if !time.is_finite() {
            return Err("Invalid timeline time".into());
        }
        self.time = time.clamp(0., timeline.duration);
        self.compensation = 0.;
        self.initial_markers_pending = false;
        Ok(())
    }
    /// Return crossed markers. The first advance includes time-zero markers.
    /// Seeking emits no markers and suppresses initial markers.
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
        if self.initial_markers_pending {
            let count = timeline.events.partition_point(|e| e.time == 0.);
            events.extend_from_slice(&timeline.events[..count]);
        }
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
        self.initial_markers_pending = false;
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CameraInterpolation, CameraKey};
    use gana_core::Rotation;

    #[test]
    fn timeline_checkpoint_preserves_marker_boundaries_and_playback_flags() {
        let camera = CameraSequence::new(
            vec![CameraKey {
                time: 0.,
                position: [0.; 3],
                rotation: Rotation::default(),
                vertical_fov: 45.,
            }],
            CameraInterpolation::Linear,
        )
        .unwrap();
        let timeline = CinematicTimeline::new(
            camera,
            vec![
                TimelineEvent {
                    time: 0.,
                    name: "start".into(),
                },
                TimelineEvent {
                    time: 0.5,
                    name: "middle".into(),
                },
            ],
            1.,
        )
        .unwrap();
        let player = TimelinePlayer {
            playing: true,
            looping: true,
            ..Default::default()
        };
        let initial = player.encode_checkpoint();
        let mut restored = TimelinePlayer::decode_checkpoint(&initial, &timeline).unwrap();
        assert_eq!(restored.advance(0.25, &timeline).unwrap()[0].name, "start");
        let saved = restored.encode_checkpoint();
        let mut resumed = TimelinePlayer::decode_checkpoint(&saved, &timeline).unwrap();
        assert!(resumed.looping && resumed.playing);
        assert_eq!(resumed.advance(0.25, &timeline).unwrap()[0].name, "middle");
        resumed.playing = false;
        let paused =
            TimelinePlayer::decode_checkpoint(&resumed.encode_checkpoint(), &timeline).unwrap();
        assert!(!paused.playing);
        assert!(TimelinePlayer::decode_checkpoint(
            "gana-timeline-player 1\n18446744073709551615 0 0 1 0\n",
            &timeline
        )
        .is_err());
    }

    #[test]
    fn timeline_emits_initial_markers_once_and_seek_suppresses_them() {
        let camera = CameraSequence::new(
            vec![CameraKey {
                time: 0.,
                position: [0.; 3],
                rotation: Rotation::default(),
                vertical_fov: 45.,
            }],
            CameraInterpolation::Linear,
        )
        .unwrap();
        let timeline = CinematicTimeline::new(
            camera,
            vec![
                TimelineEvent {
                    time: 0.,
                    name: "start".into(),
                },
                TimelineEvent {
                    time: 1.,
                    name: "end".into(),
                },
            ],
            1.,
        )
        .unwrap();
        let mut player = TimelinePlayer {
            playing: true,
            looping: true,
            ..Default::default()
        };
        assert!(player.advance(0., &timeline).unwrap().is_empty());
        let names: Vec<_> = player
            .advance(0.25, &timeline)
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["start"]);
        let names: Vec<_> = player
            .advance(0.75, &timeline)
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["end", "start"]);
        assert!(player.advance(0.1, &timeline).unwrap().is_empty());
        player.seek(0., &timeline).unwrap();
        assert!(player.advance(0.1, &timeline).unwrap().is_empty());
    }
    #[test]
    fn cinematic_timeline_file_round_trips_markers_and_camera() {
        let camera = CameraSequence::new(
            vec![CameraKey {
                time: 0.,
                position: [1., 2., 3.],
                rotation: Rotation::default(),
                vertical_fov: 60.,
            }],
            CameraInterpolation::Cubic,
        )
        .unwrap();
        let timeline = CinematicTimeline::new(
            camera,
            vec![
                TimelineEvent {
                    time: 1.,
                    name: "Door\nopen".into(),
                },
                TimelineEvent {
                    time: 0.25,
                    name: "start".into(),
                },
            ],
            2.,
        )
        .unwrap();
        let text = timeline.encode().unwrap();
        let decoded = CinematicTimeline::decode(&text).unwrap();
        assert_eq!(decoded.duration(), 2.);
        assert_eq!(decoded.events()[0].name, "start");
        assert_eq!(decoded.events()[1].name, "Door\nopen");
        assert_eq!(decoded.encode().unwrap(), text);
        assert!(CinematicTimeline::decode(&text.replace('\n', "\r\n")).is_ok());
        assert!(
            CinematicTimeline::decode(&text.replace("gana-cinematic 1", "gana-cinematic 2"))
                .is_err()
        );
        assert!(CinematicTimeline::decode(&text.replace("7374617274", "ff")).is_err());
        assert!(CinematicTimeline::decode(&text.replace("duration 2", "duration NaN")).is_err());
    }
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
