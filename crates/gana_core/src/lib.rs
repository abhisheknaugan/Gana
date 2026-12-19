//! Shared scene data for the Gana editor and runtime.

mod affine;
mod hierarchy;
pub mod scene_io;
pub use affine::Affine;

#[derive(Clone, Debug, PartialEq)]
pub struct Transform {
    pub position: [f32; 3],
    /// Euler angles in degrees, applied in X, Y, Z order.
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            rotation: [0.0; 3],
            scale: [1.0; 3],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneObject {
    /// Stable within a scene, even when objects are reordered.
    pub id: u64,
    pub parent: Option<u64>,
    pub name: String,
    pub transform: Transform,
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Scene {
    pub objects: Vec<SceneObject>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_objects_have_identity_transform() {
        let object = SceneObject {
            id: 1,
            parent: None,
            name: "Cube".into(),
            transform: Transform::default(),
        };
        assert_eq!(object.transform.position, [0.0; 3]);
        assert_eq!(object.transform.rotation, [0.0; 3]);
        assert_eq!(object.transform.scale, [1.0; 3]);
    }

    #[test]
    fn new_scene_is_empty() {
        assert!(Scene::default().objects.is_empty());
    }
}
