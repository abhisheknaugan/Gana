use crate::editor::Editor;
use crate::math::Camera;
use gana_core::{Affine, HeightField, Scene, SceneObject, TerrainRenderCache, Transform};
use gana_runtime::{QualityTier, StreamConfig, StreamedWorld, WorldBundle};
use std::collections::{HashMap, HashSet};

struct TerrainInstance {
    object: u64,
    mesh: u64,
    material: Option<gana_core::Material>,
    inverse: Affine,
    field: HeightField,
    cache: TerrainRenderCache,
}

/// A separate, read-only editor view of a streamed bundle.
pub struct WorldPreview {
    world: StreamedWorld,
    source: Scene,
    terrain: Vec<TerrainInstance>,
    pub view: Editor,
    pub saved_camera: Camera,
}

impl WorldPreview {
    pub fn new(bundle: WorldBundle, camera: Camera) -> Result<Self, String> {
        let world = StreamedWorld::with_asset_caches(
            bundle,
            StreamConfig {
                load_distance: 256.,
                unload_distance: 320.,
                max_resident: 32,
                max_in_flight: 4,
            },
            gana_runtime::WorldStreamOptions {
                estimated_cell_bytes: Some(QualityTier::Medium.settings().world_decoded_bytes),
                ..Default::default()
            },
            None,
            gana_runtime::WorldMeshCacheBudget {
                serialized_bytes: 64 * 1024 * 1024,
                estimated_bytes: 128 * 1024 * 1024,
            },
        )?;
        let source = world.snapshot()?;
        let mut view = Editor::default();
        view.scene = source.clone();
        view.camera = camera;
        view.selected = None;
        view.dock.toggle();
        view.status = "World preview | right drag to fly | Esc to close".into();
        Ok(Self {
            world,
            source,
            terrain: Vec::new(),
            view,
            saved_camera: camera,
        })
    }

    fn set_source(&mut self, source: Scene) -> Result<(), String> {
        let transforms = source.world_transforms()?;
        let mut previous: HashMap<_, _> = std::mem::take(&mut self.terrain)
            .into_iter()
            .map(|terrain| (terrain.object, terrain))
            .collect();
        let mut terrain = Vec::new();
        for (object, transform) in source.objects.iter().zip(transforms) {
            let Some(mesh) = object.mesh else {
                continue;
            };
            let Some(field) = source.terrain(mesh) else {
                continue;
            };
            let Some(inverse) = transform.inverse() else {
                continue;
            };
            if let Some(mut existing) = previous
                .remove(&object.id)
                .filter(|old| old.mesh == mesh && old.field == *field)
            {
                existing.inverse = inverse;
                existing.material = object.material;
                terrain.push(existing);
                continue;
            }
            terrain.push(TerrainInstance {
                object: object.id,
                mesh,
                material: object.material,
                inverse,
                field: field.clone(),
                cache: TerrainRenderCache::new(field, 16)?,
            });
        }
        self.source = source;
        self.terrain = terrain;
        Ok(())
    }

    fn rebuild_view(&mut self) -> Result<(), String> {
        let mut scene = self.source.clone();
        let mut ids: HashSet<_> = scene.assets.iter().map(|asset| asset.id).collect();
        let mut next = scene
            .objects
            .iter()
            .map(|object| object.id)
            .max()
            .unwrap_or(0);
        let mut hidden = HashSet::new();
        for terrain in &self.terrain {
            hidden.insert(terrain.object);
            for (coordinate, asset) in terrain.cache.assets() {
                if ids.insert(asset.id) {
                    scene.assets.push(asset.clone());
                }
                next = next
                    .checked_add(1)
                    .ok_or("Preview object ID limit reached")?;
                scene.objects.push(SceneObject {
                    id: next,
                    parent: Some(terrain.object),
                    mesh: Some(asset.id),
                    material: terrain.material,
                    name: format!("Terrain chunk {}, {}", coordinate[0], coordinate[1]),
                    transform: Transform::default(),
                });
            }
        }
        self.view.scene = scene;
        self.view.hidden_objects = hidden;
        Ok(())
    }

    /// Update the preview only when the resident set changes.
    pub fn update(&mut self, camera: Camera) -> Result<bool, String> {
        self.view.camera = camera;
        let update = self
            .world
            .update([f64::from(camera.position.0), f64::from(camera.position.2)])?;
        let mut changed = !update.loaded.is_empty() || !update.unloaded.is_empty();
        if changed {
            self.set_source(self.world.snapshot()?)?;
        }
        for terrain in &mut self.terrain {
            let local = terrain.inverse.point(camera.position.array());
            // Bound the world-space radius in the local horizontal plane.
            let scale = terrain
                .inverse
                .basis
                .iter()
                .map(|axis| axis[0] * axis[0] + axis[2] * axis[2])
                .sum::<f32>()
                .sqrt();
            let update = terrain
                .cache
                .update(&terrain.field, local, 256. * scale, None, false)?;
            changed |= update.built != 0 || update.removed != 0;
        }
        if changed {
            self.rebuild_view()?;
        }
        let status = if let Some((cell, error)) = update.failed.last() {
            format!("World cell {}, {}: {error} | Esc to close", cell.x, cell.z)
        } else {
            let diagnostics = self.world.diagnostics();
            let mesh_cache = self
                .world
                .mesh_cache_stats()
                .map_or(String::new(), |cache| {
                    format!(
                        " | mesh cache {:.1} MiB, {} reused",
                        cache.estimated_bytes as f64 / (1024. * 1024.),
                        cache.reused_documents
                    )
                });
            format!(
                "World preview | {} cells | {} pending | {:.1} MiB estimated | {} budget excluded{mesh_cache} | Esc to close",
                diagnostics.resident_cells,
                diagnostics.pending_loads,
                diagnostics.estimated_bytes as f64 / (1024. * 1024.),
                diagnostics.excluded_cells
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
    fn preview_replaces_terrain_draws_with_transformed_chunks() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-preview-terrain-{nonce}"));
        let field = HeightField::flat(33, 33, 1., 0.).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(
                gana_core::MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap(),
            )
            .unwrap();
        scene.terrains.push(gana_core::TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Terrain".into(),
            transform: Transform {
                position: [10., 3., 5.],
                rotation: [0., 30., 0.],
                scale: [2., 1., 2.],
            },
        });
        let bundle = WorldBundle::export_new(&root, &scene, 128.).unwrap();
        let camera = Camera::default();
        let mut preview = WorldPreview::new(bundle, camera).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while preview.view.scene.objects.len() <= 1 {
            preview.update(camera).unwrap();
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(preview.view.hidden_objects.contains(&1));
        let transforms = preview.view.scene.world_transforms().unwrap();
        assert_eq!(preview.view.scene.objects.len(), 5);
        for (object, transform) in preview.view.scene.objects.iter().zip(&transforms).skip(1) {
            assert_eq!(object.parent, Some(1));
            assert_eq!(*transform, transforms[0]);
        }
        let terrain = &mut preview.terrain[0];
        terrain
            .cache
            .update(&terrain.field, [0.; 3], 256., None, false)
            .unwrap();
        let mut source = preview.source.clone();
        source.objects[0].transform.position[0] += 5.;
        preview.set_source(source).unwrap();
        let terrain = &mut preview.terrain[0];
        let update = terrain
            .cache
            .update(&terrain.field, [0.; 3], 256., None, false)
            .unwrap();
        assert_eq!(update.built, 0, "unchanged terrain retains its tile cache");
        assert_eq!(update.retained, 4);
        let far = Camera {
            position: V3(1000., 0., 1000.),
            ..camera
        };
        preview.update(far).unwrap();
        assert!(preview.view.scene.objects.is_empty());
        drop(preview);
        std::fs::remove_dir_all(root).unwrap();
    }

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
