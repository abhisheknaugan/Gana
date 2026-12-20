use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Left,
    Right,
    Forward,
    Back,
    Jump,
    Interact,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InputFrame {
    /// World XZ movement, clamped to unit length.
    pub movement: [f32; 2],
    pub jump_pressed: bool,
    pub interact_pressed: bool,
}

/// Platform adapters supply key IDs. Multiple keys may bind to the same action.
#[derive(Clone, Default)]
pub struct InputMap {
    bindings: HashMap<u32, Action>,
    held: HashSet<u32>,
    jump_pending: bool,
    interact_pending: bool,
}

impl InputMap {
    pub fn bind(&mut self, key: u32, action: Action) {
        self.bindings.insert(key, action);
    }

    pub fn set_key(&mut self, key: u32, pressed: bool) {
        if pressed {
            let jump_was_down = self.action_down(Action::Jump);
            let interact_was_down = self.action_down(Action::Interact);
            self.held.insert(key);
            if !jump_was_down && self.action_down(Action::Jump) {
                self.jump_pending = true;
            }
            if !interact_was_down && self.action_down(Action::Interact) {
                self.interact_pending = true;
            }
        } else {
            self.held.remove(&key);
        }
    }

    pub fn clear(&mut self) {
        self.held.clear();
        self.jump_pending = false;
        self.interact_pending = false;
    }

    fn action_down(&self, action: Action) -> bool {
        self.held
            .iter()
            .any(|key| self.bindings.get(key) == Some(&action))
    }

    /// Call once per simulation tick. A press between ticks remains queued.
    pub fn tick(&mut self) -> InputFrame {
        let x = f32::from(u8::from(self.action_down(Action::Right)))
            - f32::from(u8::from(self.action_down(Action::Left)));
        let z = f32::from(u8::from(self.action_down(Action::Back)))
            - f32::from(u8::from(self.action_down(Action::Forward)));
        let length = x.hypot(z).max(1.);
        InputFrame {
            movement: [x / length, z / length],
            jump_pressed: std::mem::take(&mut self.jump_pending),
            interact_pressed: std::mem::take(&mut self.interact_pending),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn input_queues_edges_and_normalizes_diagonals() {
        let mut input = InputMap::default();
        for (key, action) in [
            (1, Action::Right),
            (2, Action::Forward),
            (3, Action::Jump),
            (4, Action::Jump),
        ] {
            input.bind(key, action);
        }
        input.set_key(1, true);
        input.set_key(2, true);
        input.set_key(3, true);
        input.set_key(3, false);
        let frame = input.tick();
        assert!(frame.jump_pressed);
        assert!((frame.movement[0].hypot(frame.movement[1]) - 1.).abs() < 1e-6);
        assert!(!input.tick().jump_pressed);
        input.set_key(3, true);
        input.tick();
        input.set_key(4, true);
        assert!(!input.tick().jump_pressed);
        input.clear();
        assert_eq!(input.tick(), InputFrame::default());
    }
}
