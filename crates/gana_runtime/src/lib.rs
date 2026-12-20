//! Editor-independent simulation systems.
mod camera;
mod character;
mod clock;
mod collision;
mod dynamics;
mod input;
mod session;

pub use camera::{CameraMode, CameraPose, CameraRig};
pub use character::{Character, CharacterConfig};
pub use clock::{FixedClock, StepPlan};
pub use collision::{BoxCastHit, BoxCollider, ColliderHit, CollisionWorld, TriggerEvent};
pub use dynamics::{BoxDynamics, DynamicBox};
pub use input::{Action, InputFrame, InputMap};
pub use session::PlaySession;
