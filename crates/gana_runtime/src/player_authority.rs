use crate::{Character, InputInbox, NetworkInput, PlaySession};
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
