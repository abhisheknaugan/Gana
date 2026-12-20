//! Editor-independent simulation systems.
mod character;
mod clock;
mod input;

pub use character::{Character, CharacterConfig};
pub use clock::{FixedClock, StepPlan};
pub use input::{Action, InputFrame, InputMap};
