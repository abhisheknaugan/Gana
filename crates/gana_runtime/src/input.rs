use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Control {
    Key(u32),
    Button { device: u32, button: u32 },
}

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
    bindings: HashMap<Control, Action>,
    held: HashSet<Control>,
    jump_pending: bool,
    interact_pending: bool,
    sticks: BTreeMap<u32, [f32; 2]>,
}

impl InputMap {
    pub fn bind(&mut self, key: u32, action: Action) {
        self.bindings.insert(Control::Key(key), action);
    }

    /// Bind one digital control from a platform-assigned device ID.
    pub fn bind_button(&mut self, device: u32, button: u32, action: Action) {
        self.bindings
            .insert(Control::Button { device, button }, action);
    }

    pub fn set_key(&mut self, key: u32, pressed: bool) {
        self.set_control(Control::Key(key), pressed);
    }

    /// Update a device button. Press edges are queued until the next simulation tick.
    pub fn set_button(&mut self, device: u32, button: u32, pressed: bool) {
        self.set_control(Control::Button { device, button }, pressed);
    }

    fn set_control(&mut self, control: Control, pressed: bool) {
        if pressed {
            let jump_was_down = self.action_down(Action::Jump);
            let interact_was_down = self.action_down(Action::Interact);
            self.held.insert(control);
            if !jump_was_down && self.action_down(Action::Jump) {
                self.jump_pending = true;
            }
            if !interact_was_down && self.action_down(Action::Interact) {
                self.interact_pending = true;
            }
        } else {
            self.held.remove(&control);
        }
    }

    pub fn clear(&mut self) {
        self.held.clear();
        self.sticks.clear();
        self.jump_pending = false;
        self.interact_pending = false;
    }

    /// Supply a device's XZ movement stick with a radial dead zone. Disconnect with `remove_stick`.
    pub fn set_stick(&mut self, device: u32, axes: [f32; 2], dead_zone: f32) -> Result<(), String> {
        if !axes.iter().all(|v| (-1.0..=1.0).contains(v))
            || !dead_zone.is_finite()
            || !(0.0..1.0).contains(&dead_zone)
        {
            return Err("Invalid movement stick".into());
        }
        let length = axes[0].hypot(axes[1]);
        let value = if length <= dead_zone {
            [0.; 2]
        } else {
            let magnitude = (length.min(1.) - dead_zone) / (1. - dead_zone);
            axes.map(|v| v / length * magnitude)
        };
        self.sticks.insert(device, value);
        Ok(())
    }

    pub fn remove_stick(&mut self, device: u32) {
        self.sticks.remove(&device);
    }

    /// Release every held digital control and movement stick owned by a removed device.
    pub fn remove_device(&mut self, device: u32) {
        self.held.retain(
            |control| !matches!(control, Control::Button { device: owner, .. } if *owner == device),
        );
        self.remove_stick(device);
    }

    fn action_down(&self, action: Action) -> bool {
        self.held
            .iter()
            .any(|control| self.bindings.get(control) == Some(&action))
    }

    /// Call once per simulation tick. A press between ticks remains queued.
    pub fn tick(&mut self) -> InputFrame {
        let mut x = f32::from(u8::from(self.action_down(Action::Right)))
            - f32::from(u8::from(self.action_down(Action::Left)));
        let mut z = f32::from(u8::from(self.action_down(Action::Back)))
            - f32::from(u8::from(self.action_down(Action::Forward)));
        for stick in self.sticks.values() {
            x += stick[0];
            z += stick[1];
        }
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
    fn sticks_apply_radial_dead_zones_and_disconnect_cleanly() {
        let mut input = InputMap::default();
        input.set_stick(1, [0.1, 0.1], 0.2).unwrap();
        assert_eq!(input.tick().movement, [0.; 2]);
        input.set_stick(1, [0.6, 0.], 0.2).unwrap();
        assert!((input.tick().movement[0] - 0.5).abs() < 1e-6);
        assert!(input.set_stick(1, [f32::NAN, 0.], 0.).is_err());
        input.remove_stick(1);
        assert_eq!(input.tick().movement, [0.; 2]);
    }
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

    #[test]
    fn device_buttons_queue_action_edges_across_multiple_controllers() {
        let mut input = InputMap::default();
        input.bind_button(7, 1, Action::Jump);
        input.bind_button(8, 1, Action::Jump);
        input.set_button(7, 1, true);
        input.set_button(8, 1, true);
        assert!(input.tick().jump_pressed);
        input.set_button(7, 1, false);
        assert!(!input.tick().jump_pressed);
        input.set_button(8, 1, false);
        input.set_button(8, 1, true);
        assert!(input.tick().jump_pressed);
    }

    #[test]
    fn removing_device_releases_its_buttons_and_stick_only() {
        let mut input = InputMap::default();
        input.bind_button(4, 2, Action::Forward);
        input.bind_button(9, 2, Action::Back);
        input.set_button(4, 2, true);
        input.set_button(9, 2, true);
        input.set_stick(4, [0.5, 0.], 0.2).unwrap();
        input.set_stick(9, [0.5, 0.], 0.2).unwrap();
        input.remove_device(4);
        let frame = input.tick();
        assert!(frame.movement[0] > 0.);
        assert!(frame.movement[1] > 0.);
        input.remove_device(9);
        assert_eq!(input.tick().movement, [0.; 2]);
    }
}
