use crate::InputFrame;

const MAGIC: &[u8; 4] = b"GIN1";
const MAX_SEQUENCE_GAP: u64 = 1024;

/// One sequenced input sample. Simulation time is controlled by the server.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NetworkInput {
    pub sequence: u64,
    pub frame: InputFrame,
}
impl NetworkInput {
    pub fn encode(self) -> Result<Vec<u8>, String> {
        let [x, z] = self.frame.movement;
        if self.sequence == 0 || !x.is_finite() || !z.is_finite() || x.hypot(z) > 1.0001 {
            return Err("Invalid network input".into());
        }
        let mut bytes = MAGIC.to_vec();
        bytes.extend(self.sequence.to_le_bytes());
        for axis in [x, z] {
            bytes.extend(((axis.clamp(-1., 1.) * 32767.).round() as i16).to_le_bytes());
        }
        bytes
            .push(u8::from(self.frame.jump_pressed) | (u8::from(self.frame.interact_pressed) << 1));
        Ok(bytes)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() != 17 || &bytes[..4] != MAGIC || bytes[16] & !3 != 0 {
            return Err("Invalid network input packet".into());
        }
        let sequence = u64::from_le_bytes(bytes[4..12].try_into().unwrap());
        let x = i16::from_le_bytes(bytes[12..14].try_into().unwrap());
        let z = i16::from_le_bytes(bytes[14..16].try_into().unwrap());
        if sequence == 0 || x == i16::MIN || z == i16::MIN {
            return Err("Invalid network input values".into());
        }
        let (x, z) = (f32::from(x) / 32767., f32::from(z) / 32767.);
        let length = x.hypot(z).max(1.);
        Ok(Self {
            sequence,
            frame: InputFrame {
                movement: [x / length, z / length],
                jump_pressed: bytes[16] & 1 != 0,
                interact_pressed: bytes[16] & 2 != 0,
            },
        })
    }
}

/// Input and view direction for server-side interaction rays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerCommand {
    pub input: NetworkInput,
    pub yaw: f32,
    pub pitch: f32,
}
impl PlayerCommand {
    pub fn encode(self) -> Result<Vec<u8>, String> {
        if !self.yaw.is_finite()
            || !self.pitch.is_finite()
            || self.yaw.abs() > std::f32::consts::PI
            || self.pitch.abs() > std::f32::consts::FRAC_PI_2
        {
            return Err("Invalid player view".into());
        }
        let mut bytes = b"GPC1".to_vec();
        bytes.extend(self.input.encode()?);
        for (angle, limit) in [
            (self.yaw, std::f32::consts::PI),
            (self.pitch, std::f32::consts::FRAC_PI_2),
        ] {
            bytes.extend(((angle / limit * 32767.).round() as i16).to_le_bytes());
        }
        Ok(bytes)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() != 25 || &bytes[..4] != b"GPC1" {
            return Err("Invalid player command".into());
        }
        let input = NetworkInput::decode(&bytes[4..21])?;
        let yaw = i16::from_le_bytes(bytes[21..23].try_into().unwrap());
        let pitch = i16::from_le_bytes(bytes[23..25].try_into().unwrap());
        if yaw == i16::MIN || pitch == i16::MIN {
            return Err("Invalid player view".into());
        }
        Ok(Self {
            input,
            yaw: f32::from(yaw) / 32767. * std::f32::consts::PI,
            pitch: f32::from(pitch) / 32767. * std::f32::consts::FRAC_PI_2,
        })
    }
}

/// A command scoped to the input generation assigned by the server.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeneratedPlayerCommand {
    pub generation: u64,
    pub command: PlayerCommand,
}

impl GeneratedPlayerCommand {
    pub fn encode(self) -> Result<Vec<u8>, String> {
        if self.generation == 0 {
            return Err("Invalid input generation".into());
        }
        let mut bytes = b"GPC2".to_vec();
        bytes.extend(self.generation.to_le_bytes());
        bytes.extend(self.command.encode()?);
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() != 37 || &bytes[..4] != b"GPC2" {
            return Err("Invalid generated player command".into());
        }
        let command = Self {
            generation: u64::from_le_bytes(bytes[4..12].try_into().unwrap()),
            command: PlayerCommand::decode(&bytes[12..])?,
        };
        if command.generation == 0 {
            return Err("Invalid input generation".into());
        }
        Ok(command)
    }
}

/// Keeps the newest input per client. Edges survive until the next server tick.
#[derive(Clone)]
pub struct InputInbox {
    latest: u64,
    processed: u64,
    frame: InputFrame,
    idle_ticks: u32,
    timeout_ticks: u32,
}
impl InputInbox {
    pub fn new(timeout_ticks: u32) -> Result<Self, String> {
        if !(1..=600).contains(&timeout_ticks) {
            return Err("Invalid input timeout".into());
        }
        Ok(Self {
            latest: 0,
            processed: 0,
            frame: InputFrame::default(),
            idle_ticks: 0,
            timeout_ticks,
        })
    }
    /// Return false for duplicate or reordered input.
    pub fn receive(&mut self, input: NetworkInput) -> Result<bool, String> {
        input.encode()?;
        if input.sequence <= self.latest {
            return Ok(false);
        }
        if input.sequence - self.latest > MAX_SEQUENCE_GAP {
            return Err("Input sequence gap exceeds limit".into());
        }
        self.latest = input.sequence;
        self.frame.movement = input.frame.movement;
        self.frame.jump_pressed |= input.frame.jump_pressed;
        self.frame.interact_pressed |= input.frame.interact_pressed;
        self.idle_ticks = 0;
        Ok(true)
    }
    /// Consume edges once per authoritative tick. Held movement expires.
    pub fn tick(&mut self) -> InputFrame {
        self.processed = self.latest;
        self.idle_ticks = self.idle_ticks.saturating_add(1);
        let frame = self.frame;
        self.frame.jump_pressed = false;
        self.frame.interact_pressed = false;
        if self.idle_ticks >= self.timeout_ticks {
            self.frame.movement = [0.; 2];
        }
        frame
    }
    pub fn processed_sequence(&self) -> u64 {
        self.processed
    }

    /// Discard held movement and queued edges while retaining replay protection.
    pub fn clear_pending(&mut self) {
        self.frame = InputFrame::default();
        self.processed = self.latest;
        self.idle_ticks = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn generated_commands_validate_generation_and_payload() {
        let command = GeneratedPlayerCommand {
            generation: 3,
            command: PlayerCommand {
                input: NetworkInput {
                    sequence: 7,
                    frame: InputFrame::default(),
                },
                yaw: 0.,
                pitch: 0.,
            },
        };
        let bytes = command.encode().unwrap();
        assert_eq!(GeneratedPlayerCommand::decode(&bytes).unwrap(), command);
        assert!(GeneratedPlayerCommand {
            generation: 0,
            ..command
        }
        .encode()
        .is_err());
        let mut invalid = bytes;
        invalid[4..12].fill(0);
        assert!(GeneratedPlayerCommand::decode(&invalid).is_err());
        assert!(GeneratedPlayerCommand::decode(&invalid[..36]).is_err());
    }
    #[test]
    fn input_codec_and_inbox_bound_replay_and_held_movement() {
        let input = NetworkInput {
            sequence: 1,
            frame: InputFrame {
                movement: [0.6, 0.8],
                jump_pressed: true,
                interact_pressed: false,
            },
        };
        let bytes = input.encode().unwrap();
        let decoded = NetworkInput::decode(&bytes).unwrap();
        assert!((decoded.frame.movement[0] - 0.6).abs() < 0.001);
        let mut invalid = bytes.clone();
        invalid[16] = 4;
        assert!(NetworkInput::decode(&invalid).is_err());
        let mut inbox = InputInbox::new(2).unwrap();
        assert!(inbox.receive(decoded).unwrap());
        assert!(!inbox.receive(decoded).unwrap());
        assert!(inbox.tick().jump_pressed);
        assert!(!inbox.tick().jump_pressed);
        assert_eq!(inbox.tick().movement, [0.; 2]);
        assert_eq!(inbox.processed_sequence(), 1);
        assert!(inbox
            .receive(NetworkInput {
                sequence: 2000,
                ..decoded
            })
            .is_err());
    }

    #[test]
    fn player_command_round_trips_view_and_rejects_invalid_angles() {
        let command = PlayerCommand {
            input: NetworkInput {
                sequence: 2,
                frame: InputFrame::default(),
            },
            yaw: 1.,
            pitch: -0.5,
        };
        let decoded = PlayerCommand::decode(&command.encode().unwrap()).unwrap();
        assert_eq!(decoded.input, command.input);
        assert!((decoded.yaw - command.yaw).abs() < 0.0001);
        assert!((decoded.pitch - command.pitch).abs() < 0.0001);
        assert!(PlayerCommand {
            pitch: f32::NAN,
            ..command
        }
        .encode()
        .is_err());
    }
}
