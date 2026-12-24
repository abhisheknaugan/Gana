use crate::{Character, InputFrame, InputInbox, NetworkInput, PlaySession, PredictionBuffer};
use gana_core::Scene;

/// Fixed-tick authority for one player in a scene session.
/// A shared multi-player collision world requires a separate world coordinator.
pub struct PlayerAuthority {
    session: PlaySession,
    input: InputInbox,
    tick: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerState {
    pub tick: u64,
    pub processed_input: u64,
    pub character: Character,
}

/// Compact authoritative movement state. Character configuration stays local.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerSnapshot {
    pub tick: u64,
    pub processed_input: u64,
    pub position: [f32; 3],
    pub vertical_velocity: f32,
    pub grounded: bool,
}
impl From<&PlayerState> for PlayerSnapshot {
    fn from(state: &PlayerState) -> Self {
        Self {
            tick: state.tick,
            processed_input: state.processed_input,
            position: state.character.position,
            vertical_velocity: state.character.vertical_velocity,
            grounded: state.character.grounded,
        }
    }
}
impl PlayerSnapshot {
    pub(crate) fn validate_position(position: [f32; 3]) -> Result<(), String> {
        if !position.iter().all(|v| v.is_finite() && v.abs() <= 1e9) {
            return Err("Invalid player position".into());
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        Self::validate_position(self.position)?;
        if self.tick == 0
            || !self.vertical_velocity.is_finite()
            || self.vertical_velocity.abs() > 1e6
        {
            return Err("Invalid player snapshot".into());
        }
        Ok(())
    }
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        let mut bytes = b"GPS1".to_vec();
        bytes.extend(self.tick.to_le_bytes());
        bytes.extend(self.processed_input.to_le_bytes());
        for value in self.position.into_iter().chain([self.vertical_velocity]) {
            bytes.extend(value.to_le_bytes());
        }
        bytes.push(u8::from(self.grounded));
        Ok(bytes)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() != 37 || &bytes[..4] != b"GPS1" || bytes[36] > 1 {
            return Err("Invalid player snapshot packet".into());
        }
        let value = |i| f32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        let snapshot = Self {
            tick: u64::from_le_bytes(bytes[4..12].try_into().unwrap()),
            processed_input: u64::from_le_bytes(bytes[12..20].try_into().unwrap()),
            position: [value(20), value(24), value(28)],
            vertical_velocity: value(32),
            grounded: bytes[36] != 0,
        };
        snapshot.validate()?;
        Ok(snapshot)
    }
    /// Update movement state while retaining the client's character settings.
    pub fn apply_to(&self, character: &mut Character) -> Result<(), String> {
        self.validate()?;
        character.position = self.position;
        character.vertical_velocity = self.vertical_velocity;
        character.grounded = self.grounded;
        Ok(())
    }
}

/// Client movement prediction with wire-quantized inputs and snapshot ordering.
pub struct PlayerPrediction {
    buffer: PredictionBuffer<Character, InputFrame>,
    last_tick: u64,
    last_snap_tick: u64,
    last_snapshot: Option<PlayerSnapshot>,
}
impl PlayerPrediction {
    pub fn new(character: Character, capacity: usize) -> Result<Self, String> {
        Ok(Self {
            buffer: PredictionBuffer::new(character, capacity)?,
            last_tick: 0,
            last_snap_tick: 0,
            last_snapshot: None,
        })
    }
    pub fn character(&self) -> &Character {
        self.buffer.state()
    }
    pub fn pending(&self) -> usize {
        self.buffer.pending()
    }

    /// Apply an explicit authoritative discontinuity without replaying pending
    /// movement. The caller must coordinate in-flight inputs with the server.
    pub fn snap(&mut self, snapshot: PlayerSnapshot) -> Result<(), String> {
        snapshot.validate()?;
        if snapshot.tick <= self.last_snap_tick {
            return Err("Stale player snapshot".into());
        }
        let event_tick = snapshot.tick;
        let snapshot = self
            .last_snapshot
            .filter(|last| last.tick > snapshot.tick)
            .unwrap_or(snapshot);
        let mut character = self.buffer.state().clone();
        snapshot.apply_to(&mut character)?;
        self.buffer.reset(snapshot.processed_input, character)?;
        self.last_tick = snapshot.tick;
        self.last_snap_tick = event_tick;
        self.last_snapshot = Some(snapshot);
        Ok(())
    }

    /// Predict the exact quantized frame sent over the wire.
    pub fn predict(
        &mut self,
        frame: InputFrame,
        step: impl FnOnce(&Character, &InputFrame) -> Result<Character, String>,
    ) -> Result<NetworkInput, String> {
        let canonical = NetworkInput::decode(&NetworkInput { sequence: 1, frame }.encode()?)?.frame;
        let sequence = self.buffer.predict(canonical, step)?;
        Ok(NetworkInput {
            sequence,
            frame: canonical,
        })
    }

    /// Replay unacknowledged inputs after a newer authoritative snapshot.
    pub fn reconcile(
        &mut self,
        snapshot: PlayerSnapshot,
        step: impl FnMut(&Character, &InputFrame) -> Result<Character, String>,
    ) -> Result<usize, String> {
        if snapshot.tick <= self.last_tick {
            return Err("Stale player snapshot".into());
        }
        let mut character = self.buffer.state().clone();
        snapshot.apply_to(&mut character)?;
        let replayed = self
            .buffer
            .reconcile(snapshot.processed_input, character, step)?;
        self.last_tick = snapshot.tick;
        self.last_snapshot = Some(snapshot);
        Ok(replayed)
    }
}

impl PlayerAuthority {
    pub fn new(scene: &Scene, spawn: [f32; 3], input_timeout: u32) -> Result<Self, String> {
        Ok(Self {
            session: PlaySession::new(scene, spawn)?,
            input: InputInbox::new(input_timeout)?,
            tick: 0,
        })
    }

    pub fn receive(&mut self, input: NetworkInput) -> Result<bool, String> {
        self.input.receive(input)
    }

    /// Consume input only after a successful simulation step.
    pub fn tick(&mut self) -> Result<PlayerState, String> {
        let tick = self.tick.checked_add(1).ok_or("Authority tick exhausted")?;
        let mut input = self.input.clone();
        let frame = input.tick();
        let plan = self.session.advance_network_tick(frame)?;
        if plan.steps != 1 {
            return Err("Authority did not advance one tick".into());
        }
        self.input = input;
        self.tick = tick;
        Ok(self.state())
    }

    pub fn state(&self) -> PlayerState {
        PlayerState {
            tick: self.tick,
            processed_input: self.input.processed_sequence(),
            character: self.session.character().clone(),
        }
    }

    pub fn session(&self) -> &PlaySession {
        &self.session
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InputFrame;

    #[test]
    fn player_snap_preserves_config_and_rejects_stale_snapshots() {
        let mut character = Character::new([0.; 3]).unwrap();
        character.config.speed = 9.;
        let mut prediction = PlayerPrediction::new(character, 4).unwrap();
        let step = |character: &Character, _: &InputFrame| Ok(character.clone());
        prediction.predict(InputFrame::default(), step).unwrap();
        prediction.predict(InputFrame::default(), step).unwrap();
        let snapshot = PlayerSnapshot {
            tick: 10,
            processed_input: 1,
            position: [20., 1., 0.],
            vertical_velocity: 0.,
            grounded: false,
        };
        prediction.snap(snapshot).unwrap();
        assert_eq!(prediction.character().position, snapshot.position);
        assert_eq!(prediction.character().config.speed, 9.);
        assert_eq!(prediction.pending(), 0);
        assert_eq!(
            prediction
                .predict(InputFrame::default(), step)
                .unwrap()
                .sequence,
            3
        );
        assert!(prediction.snap(snapshot).is_err());
        assert_eq!(prediction.pending(), 1);
        assert!(prediction
            .snap(PlayerSnapshot {
                tick: 9,
                ..snapshot
            })
            .is_err());
        assert_eq!(prediction.character().position, snapshot.position);
    }

    #[test]
    fn late_snap_uses_latest_authority_without_rewinding() {
        let mut prediction = PlayerPrediction::new(Character::new([0.; 3]).unwrap(), 4).unwrap();
        let latest = PlayerSnapshot {
            tick: 20,
            processed_input: 0,
            position: [30., 0., 0.],
            vertical_velocity: 0.,
            grounded: true,
        };
        prediction.reconcile(latest, |c, _| Ok(c.clone())).unwrap();
        prediction
            .snap(PlayerSnapshot {
                tick: 15,
                position: [10., 0., 0.],
                ..latest
            })
            .unwrap();
        assert_eq!(prediction.character().position, latest.position);
        assert!(prediction
            .snap(PlayerSnapshot { tick: 15, ..latest })
            .is_err());
        assert!(prediction.reconcile(latest, |c, _| Ok(c.clone())).is_err());
    }

    #[test]
    fn prediction_replays_quantized_inputs_and_rejects_stale_snapshots() {
        let step = |c: &Character, frame: &InputFrame| {
            let mut next = c.clone();
            next.position[0] += frame.movement[0];
            Ok(next)
        };
        let mut prediction = PlayerPrediction::new(Character::new([0.; 3]).unwrap(), 4).unwrap();
        let frame = InputFrame {
            movement: [0.3, 0.4],
            ..Default::default()
        };
        let first = prediction.predict(frame, step).unwrap();
        let second = prediction.predict(frame, step).unwrap();
        let snapshot = PlayerSnapshot {
            tick: 1,
            processed_input: first.sequence,
            position: [10., 0., 0.],
            vertical_velocity: 0.,
            grounded: true,
        };
        assert_eq!(prediction.reconcile(snapshot, step).unwrap(), 1);
        assert_eq!(prediction.pending(), 1);
        assert!((prediction.character().position[0] - 10. - second.frame.movement[0]).abs() < 1e-5);
        assert!(prediction.reconcile(snapshot, step).is_err());
        assert!(prediction
            .reconcile(
                PlayerSnapshot {
                    tick: 2,
                    processed_input: 99,
                    ..snapshot
                },
                step
            )
            .is_err());
        assert_eq!(prediction.pending(), 1);
    }

    #[test]
    fn player_snapshot_round_trips_and_rejects_invalid_values() {
        let mut player = PlayerAuthority::new(&Scene::default(), [1., 2., 3.], 2).unwrap();
        let snapshot = PlayerSnapshot::from(&player.tick().unwrap());
        let bytes = snapshot.encode().unwrap();
        assert_eq!(PlayerSnapshot::decode(&bytes).unwrap(), snapshot);
        let mut invalid = bytes.clone();
        invalid[20..24].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(PlayerSnapshot::decode(&invalid).is_err());
        invalid = bytes;
        invalid[36] = 2;
        assert!(PlayerSnapshot::decode(&invalid).is_err());
        let mut character = Character::new([0.; 3]).unwrap();
        let config = character.config;
        snapshot.apply_to(&mut character).unwrap();
        assert_eq!(character.position, snapshot.position);
        assert_eq!(character.config, config);
    }

    #[test]
    fn authority_consumes_inputs_once_and_expires_movement() {
        let mut player = PlayerAuthority::new(&Scene::default(), [0.; 3], 2).unwrap();
        let input = NetworkInput {
            sequence: 1,
            frame: InputFrame {
                movement: [1., 0.],
                ..Default::default()
            },
        };
        assert!(player.receive(input).unwrap());
        assert!(!player.receive(input).unwrap());
        assert_eq!(player.state().processed_input, 0);
        let first = player.tick().unwrap();
        assert_eq!(first.processed_input, 1);
        let second = player.tick().unwrap();
        let third = player.tick().unwrap();
        assert!(second.character.position[0] > first.character.position[0]);
        assert_eq!(third.character.position[0], second.character.position[0]);
        assert_eq!(third.tick, 3);
    }
}
