use crate::{blend_poses, AnimationPlayer, PlaybackMode, RootMotion};
use gana_core::{AnimationClip, AnimationEvent, JointPose, Skeleton};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct AnimationState {
    pub name: String,
    pub clip: usize,
    pub speed: f64,
    pub mode: PlaybackMode,
}

#[derive(Clone, Debug)]
pub enum Condition {
    Flag { name: String, value: bool },
    Greater { name: String, value: f32 },
    Less { name: String, value: f32 },
    Trigger(String),
}

#[derive(Clone, Debug)]
pub struct Transition {
    pub from: usize,
    pub to: usize,
    pub conditions: Vec<Condition>,
    pub fade_seconds: f64,
}

#[derive(Clone, Debug)]
struct Fade {
    from: usize,
    player: AnimationPlayer,
    elapsed: f64,
    duration: f64,
}

/// Deterministic state machine. Transitions are checked in declaration order.
/// A fade completes before another transition can begin.
pub struct AnimationMachine {
    clips: Vec<AnimationClip>,
    states: Vec<AnimationState>,
    transitions: Vec<Transition>,
    current: usize,
    player: AnimationPlayer,
    fade: Option<Fade>,
    flags: HashMap<String, bool>,
    numbers: HashMap<String, f32>,
    triggers: HashSet<String>,
    phase_sync: HashSet<usize>,
}

pub(crate) struct PlaybackCheckpoint {
    current: usize,
    player: AnimationPlayer,
    fade: Option<Fade>,
    triggers: HashSet<String>,
}

impl AnimationMachine {
    pub(crate) fn checkpoint(&self) -> PlaybackCheckpoint {
        PlaybackCheckpoint {
            current: self.current,
            player: self.player.clone(),
            fade: self.fade.clone(),
            triggers: self.triggers.clone(),
        }
    }

    pub(crate) fn restore(&mut self, checkpoint: PlaybackCheckpoint) {
        self.current = checkpoint.current;
        self.player = checkpoint.player;
        self.fade = checkpoint.fade;
        self.triggers = checkpoint.triggers;
    }
    pub fn new(
        clips: Vec<AnimationClip>,
        states: Vec<AnimationState>,
        transitions: Vec<Transition>,
        initial: usize,
    ) -> Result<Self, String> {
        if states.is_empty()
            || initial >= states.len()
            || states
                .iter()
                .any(|s| s.name.is_empty() || s.clip >= clips.len() || !s.speed.is_finite())
        {
            return Err("Invalid animation states".into());
        }
        let mut names = HashSet::new();
        if states.iter().any(|s| !names.insert(s.name.as_str())) {
            return Err("Duplicate animation state name".into());
        }
        for t in &transitions {
            if t.from >= states.len()
                || t.to >= states.len()
                || t.from == t.to
                || !t.fade_seconds.is_finite()
                || t.fade_seconds < 0.
            {
                return Err("Invalid animation transition".into());
            }
            for c in &t.conditions {
                let (name, value) = match c {
                    Condition::Flag { name, .. } | Condition::Trigger(name) => (name, None),
                    Condition::Greater { name, value } | Condition::Less { name, value } => {
                        (name, Some(*value))
                    }
                };
                if name.is_empty() || value.is_some_and(|v| !v.is_finite()) {
                    return Err("Invalid transition condition".into());
                }
            }
        }
        let player = Self::player_for(&states[initial])?;
        Ok(Self {
            clips,
            states,
            transitions,
            current: initial,
            player,
            fade: None,
            flags: HashMap::new(),
            numbers: HashMap::new(),
            triggers: HashSet::new(),
            phase_sync: HashSet::new(),
        })
    }
    fn player_for(state: &AnimationState) -> Result<AnimationPlayer, String> {
        let mut player = AnimationPlayer::default();
        player.set_mode(state.mode);
        player.set_speed(state.speed)?;
        Ok(player)
    }
    pub fn current_state(&self) -> &str {
        &self.states[self.current].name
    }
    /// Start a transition at the source clip's normalized phase. Disabled by default.
    pub fn set_transition_phase_sync(
        &mut self,
        transition: usize,
        enabled: bool,
    ) -> Result<(), String> {
        if transition >= self.transitions.len() {
            return Err("Animation transition does not exist".into());
        }
        if enabled {
            self.phase_sync.insert(transition);
        } else {
            self.phase_sync.remove(&transition);
        }
        Ok(())
    }
    pub fn set_flag(&mut self, name: String, value: bool) {
        self.flags.insert(name, value);
    }
    pub fn set_number(&mut self, name: String, value: f32) -> Result<(), String> {
        if !value.is_finite() {
            return Err("Invalid animation parameter".into());
        }
        self.numbers.insert(name, value);
        Ok(())
    }
    pub fn trigger(&mut self, name: String) {
        self.triggers.insert(name);
    }
    fn matches(&self, c: &Condition) -> bool {
        match c {
            Condition::Flag { name, value } => self.flags.get(name).is_some_and(|v| v == value),
            Condition::Greater { name, value } => self.numbers.get(name).is_some_and(|v| v > value),
            Condition::Less { name, value } => self.numbers.get(name).is_some_and(|v| v < value),
            Condition::Trigger(name) => self.triggers.contains(name),
        }
    }
    pub fn advance(&mut self, dt: f64) -> Result<(), String> {
        self.advance_inner(dt, false, None).map(|_| ())
    }

    /// Emit events from the destination state during a crossfade. Source events are suppressed.
    pub fn advance_with_events(&mut self, dt: f64) -> Result<Vec<AnimationEvent>, String> {
        self.advance_inner(dt, true, None).map(|(events, _)| events)
    }

    /// Advance and extract motion from the destination state, including during fades.
    /// Source motion and events are suppressed during crossfades.
    pub fn advance_with_root_motion(
        &mut self,
        dt: f64,
        skeleton: &Skeleton,
        root: usize,
    ) -> Result<(RootMotion, Vec<AnimationEvent>), String> {
        self.advance_inner(dt, true, Some((skeleton, root)))
            .map(|(events, motion)| (motion.expect("root motion requested"), events))
    }

    fn advance_inner(
        &mut self,
        dt: f64,
        emit: bool,
        root: Option<(&Skeleton, usize)>,
    ) -> Result<(Vec<AnimationEvent>, Option<RootMotion>), String> {
        if !dt.is_finite() || dt < 0. {
            return Err("Invalid animation delta".into());
        }
        let mut current = self.current;
        let mut player = self.player.clone();
        let mut fade = self.fade.clone();
        if fade.is_none() {
            if let Some((transition, t)) = self.transitions.iter().enumerate().find(|(_, t)| {
                t.from == self.current && t.conditions.iter().all(|c| self.matches(c))
            }) {
                let next = t.to;
                let duration = t.fade_seconds;
                if duration > 0. {
                    fade = Some(Fade {
                        from: self.current,
                        player: self.player.clone(),
                        elapsed: 0.,
                        duration,
                    });
                }
                current = next;
                player = Self::player_for(&self.states[next])?;
                if self.phase_sync.contains(&transition) {
                    let source_duration =
                        f64::from(self.clips[self.states[self.current].clip].duration());
                    let destination = &self.clips[self.states[next].clip];
                    if source_duration > 0. {
                        let phase = (self.player.time() / source_duration).clamp(0., 1.);
                        player.seek(phase * f64::from(destination.duration()), destination)?;
                    }
                }
            }
        }
        let clip = &self.clips[self.states[current].clip];
        let (events, motion) = if let Some((skeleton, root)) = root {
            let (motion, events) = player.advance_with_root_motion(dt, clip, skeleton, root)?;
            (events, Some(motion))
        } else if emit {
            (player.advance_with_events(dt, clip)?, None)
        } else {
            player.advance(dt, clip)?;
            (Vec::new(), None)
        };
        if let Some(active) = &mut fade {
            active
                .player
                .advance(dt, &self.clips[self.states[active.from].clip])?;
            active.elapsed = (active.elapsed + dt).min(active.duration);
            if active.elapsed >= active.duration {
                fade = None;
            }
        }
        self.current = current;
        self.player = player;
        self.fade = fade;
        self.triggers.clear();
        Ok((events, motion))
    }
    pub fn sample(&self, skeleton: &Skeleton) -> Result<Vec<JointPose>, String> {
        self.sample_inner(skeleton, None)
    }

    /// Sample each participating clip in place before blending during a fade.
    pub fn sample_in_place(
        &self,
        skeleton: &Skeleton,
        root: usize,
    ) -> Result<Vec<JointPose>, String> {
        self.sample_inner(skeleton, Some(root))
    }

    fn sample_inner(
        &self,
        skeleton: &Skeleton,
        root: Option<usize>,
    ) -> Result<Vec<JointPose>, String> {
        let sample = |player: &AnimationPlayer, state: usize| {
            let clip = &self.clips[self.states[state].clip];
            match root {
                Some(root) => player.sample_in_place(clip, skeleton, root),
                None => player.sample(clip, skeleton),
            }
        };
        let pose = sample(&self.player, self.current)?;
        if let Some(fade) = &self.fade {
            let source = sample(&fade.player, fade.from)?;
            blend_poses(&source, &pose, (fade.elapsed / fade.duration) as f32, None)
        } else {
            Ok(pose)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{AnimationTrack, Interpolation, Joint, Keyframe, TrackProperty};
    fn clip(x: f32) -> AnimationClip {
        AnimationClip::new(
            "clip".into(),
            1,
            vec![AnimationTrack::new(
                0,
                TrackProperty::Translation,
                Interpolation::Step,
                vec![Keyframe::new(0., [x, 0., 0., 0.])],
            )
            .unwrap()],
        )
        .unwrap()
    }
    #[test]
    fn root_motion_uses_destination_during_fades_and_rolls_back_errors() {
        let moving = |distance| {
            AnimationClip::new(
                "walk".into(),
                1,
                vec![AnimationTrack::new(
                    0,
                    TrackProperty::Translation,
                    Interpolation::Linear,
                    vec![
                        Keyframe::new(0., [0.; 4]),
                        Keyframe::new(2., [distance, 0., 0., 0.]),
                    ],
                )
                .unwrap()],
            )
            .unwrap()
            .with_events(vec![AnimationEvent {
                time: 0.5,
                name: "step".into(),
            }])
            .unwrap()
        };
        let states = (0..2)
            .map(|i| AnimationState {
                name: i.to_string(),
                clip: i,
                speed: 1.,
                mode: PlaybackMode::Loop,
            })
            .collect();
        let transition = Transition {
            from: 0,
            to: 1,
            conditions: vec![Condition::Trigger("go".into())],
            fade_seconds: 1.,
        };
        let mut machine =
            AnimationMachine::new(vec![moving(20.), moving(4.)], states, vec![transition], 0)
                .unwrap();
        let skeleton = Skeleton::new(vec![Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap();
        machine.trigger("go".into());
        assert!(machine.advance_with_root_motion(0.5, &skeleton, 1).is_err());
        assert_eq!(machine.current_state(), "0");
        let (motion, events) = machine.advance_with_root_motion(0.5, &skeleton, 0).unwrap();
        assert_eq!(machine.current_state(), "1");
        assert_eq!(motion.translation, [1., 0., 0.]);
        assert_eq!(events[0].name, "step");
    }
    #[test]
    fn in_place_crossfade_removes_each_clips_root_travel() {
        let moving = |start: f32| {
            AnimationClip::new(
                "walk".into(),
                1,
                vec![AnimationTrack::new(
                    0,
                    TrackProperty::Translation,
                    Interpolation::Linear,
                    vec![
                        Keyframe::new(0., [start, 0., 0., 0.]),
                        Keyframe::new(2., [start + 4., 0., 0., 0.]),
                    ],
                )
                .unwrap()],
            )
            .unwrap()
        };
        let states = (0..2)
            .map(|i| AnimationState {
                name: i.to_string(),
                clip: i,
                speed: 1.,
                mode: PlaybackMode::Loop,
            })
            .collect();
        let transition = Transition {
            from: 0,
            to: 1,
            conditions: vec![Condition::Trigger("go".into())],
            fade_seconds: 1.,
        };
        let mut machine =
            AnimationMachine::new(vec![moving(0.), moving(4.)], states, vec![transition], 0)
                .unwrap();
        let skeleton = Skeleton::new(vec![Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap();
        machine.trigger("go".into());
        machine.advance(0.5).unwrap();
        assert_eq!(machine.sample(&skeleton).unwrap()[0].translation[0], 3.);
        assert_eq!(
            machine.sample_in_place(&skeleton, 0).unwrap()[0].translation[0],
            2.
        );
        assert!(machine.sample_in_place(&skeleton, 1).is_err());
    }
    #[test]
    fn trigger_crossfades_and_consumes_once() {
        let states = (0..2)
            .map(|i| AnimationState {
                name: i.to_string(),
                clip: i,
                speed: 1.,
                mode: PlaybackMode::Loop,
            })
            .collect();
        let t = Transition {
            from: 0,
            to: 1,
            conditions: vec![Condition::Trigger("go".into())],
            fade_seconds: 1.,
        };
        let mut m = AnimationMachine::new(vec![clip(0.), clip(4.)], states, vec![t], 0).unwrap();
        let s = Skeleton::new(vec![Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap();
        m.trigger("go".into());
        m.advance(0.5).unwrap();
        assert_eq!(m.current_state(), "1");
        assert_eq!(m.sample(&s).unwrap()[0].translation[0], 2.);
        m.advance(0.5).unwrap();
        assert_eq!(m.sample(&s).unwrap()[0].translation[0], 4.);
    }

    #[test]
    fn phase_sync_aligns_different_clip_durations_without_replaying_skipped_events() {
        let timed = |duration| {
            AnimationClip::new(
                "walk".into(),
                1,
                vec![AnimationTrack::new(
                    0,
                    TrackProperty::Translation,
                    Interpolation::Linear,
                    vec![
                        Keyframe::new(0., [0.; 4]),
                        Keyframe::new(duration, [1., 0., 0., 0.]),
                    ],
                )
                .unwrap()],
            )
            .unwrap()
            .with_events(vec![AnimationEvent {
                time: 0.5,
                name: "step".into(),
            }])
            .unwrap()
        };
        let states = (0..2)
            .map(|i| AnimationState {
                name: i.to_string(),
                clip: i,
                speed: 1.,
                mode: PlaybackMode::Loop,
            })
            .collect();
        let transition = Transition {
            from: 0,
            to: 1,
            conditions: vec![Condition::Trigger("go".into())],
            fade_seconds: 0.5,
        };
        let mut machine =
            AnimationMachine::new(vec![timed(2.), timed(4.)], states, vec![transition], 0).unwrap();
        assert!(machine.set_transition_phase_sync(1, true).is_err());
        machine.set_transition_phase_sync(0, true).unwrap();
        machine.advance(0.5).unwrap();
        machine.trigger("go".into());
        assert!(machine.advance_with_events(0.25).unwrap().is_empty());
        assert_eq!(machine.player.time(), 1.25);
        assert_eq!(machine.current_state(), "1");
    }

    #[test]
    fn state_machine_emits_destination_events_once_during_fade() {
        let destination = AnimationClip::new(
            "walk".into(),
            1,
            vec![AnimationTrack::new(
                0,
                TrackProperty::Translation,
                Interpolation::Linear,
                vec![
                    Keyframe::new(0., [0.; 4]),
                    Keyframe::new(2., [1., 0., 0., 0.]),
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
        let states = (0..2)
            .map(|i| AnimationState {
                name: i.to_string(),
                clip: i,
                speed: 1.,
                mode: PlaybackMode::Loop,
            })
            .collect();
        let transition = Transition {
            from: 0,
            to: 1,
            conditions: vec![Condition::Trigger("go".into())],
            fade_seconds: 1.,
        };
        let mut machine =
            AnimationMachine::new(vec![clip(0.), destination], states, vec![transition], 0)
                .unwrap();
        machine.trigger("go".into());
        assert!(machine.advance_with_events(f64::NAN).is_err());
        assert_eq!(machine.advance_with_events(0.5).unwrap()[0].name, "step");
        assert_eq!(machine.current_state(), "1");
        assert!(machine.advance_with_events(0.5).unwrap().is_empty());
    }
}
