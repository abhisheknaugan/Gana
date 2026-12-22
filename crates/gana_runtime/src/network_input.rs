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
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
