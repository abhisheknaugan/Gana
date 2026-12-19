//! Shared scene data for the Gana editor and runtime.

pub mod scene_io;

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
