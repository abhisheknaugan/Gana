use crate::editor::Editor;
use crate::math::Camera;
use gana_runtime::{StreamConfig, StreamedWorld, WorldBundle};

/// A separate, read-only editor view of a streamed bundle.
pub struct WorldPreview {
    world: StreamedWorld,
    pub view: Editor,
    pub saved_camera: Camera,
}

impl WorldPreview {
    pub fn new(bundle: WorldBundle, camera: Camera) -> Result<Self, String> {
        let world = StreamedWorld::new(
            bundle,
            StreamConfig {
                load_distance: 256.,
                unload_distance: 320.,
                max_resident: 32,
                max_in_flight: 4,
            },
        )?;
        let mut view = Editor::default();
        view.scene = world.snapshot()?;
        view.camera = camera;
        view.selected = None;
        view.dock.toggle();
        view.status = "World preview | right drag to fly | Esc to close".into();
        Ok(Self {
            world,
            view,
            saved_camera: camera,
        })
    }

    /// Update the preview only when the resident set changes.
    pub fn update(&mut self, camera: Camera) -> Result<bool, String> {
        self.view.camera = camera;
        let update = self
            .world
            .update([f64::from(camera.position.0), f64::from(camera.position.2)])?;
        let changed = !update.loaded.is_empty() || !update.unloaded.is_empty();
        if changed {
            self.view.scene = self.world.snapshot()?;
        }
        let status = if let Some((cell, error)) = update.failed.last() {
            format!("World cell {}, {}: {error} | Esc to close", cell.x, cell.z)
        } else {
            format!(
                "World preview | {} cells | right drag to fly | Esc to close",
                self.world.cells().len()
            )
        };
        let status_changed = self.view.status != status;
        self.view.status = status;
        Ok(changed || status_changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::V3;
    use gana_core::{Scene, SceneObject, Transform};
    use std::time::{Duration, Instant, SystemTime};

    #[test]
    fn preview_streams_without_modifying_the_source_scene() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-preview-{nonce}"));
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Test".into(),
                transform: Transform::default(),
            }],
            ..Default::default()
        };
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let camera = Camera {
            position: V3(1., 2., 1.),
            ..Camera::default()
        };
        let mut preview = WorldPreview::new(bundle, camera).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while preview.view.scene.objects.is_empty() {
            preview.update(camera).unwrap();
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(preview.view.scene.objects, scene.objects);
        assert_eq!(preview.saved_camera.position, camera.position);
        let far = Camera {
            position: V3(1000., 2., 1000.),
            ..camera
        };
        preview.update(far).unwrap();
        assert!(preview.view.scene.objects.is_empty());
        assert_eq!(scene.objects.len(), 1);
        drop(preview);
        std::fs::remove_dir_all(root).unwrap();
    }
}
