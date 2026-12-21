use gana_core::{Affine, HeightField, MeshAsset, Scene, TerrainRenderCache};
use std::collections::{BTreeMap, HashMap};

struct Entry {
    mesh: u64,
    field: HeightField,
    cache: TerrainRenderCache,
}

#[derive(Default)]
pub struct TerrainViewport {
    entries: HashMap<u64, Entry>,
}

impl TerrainViewport {
    /// Build tiles for visible terrain objects. Failed entries fall back to the source mesh.
    pub fn update(
        &mut self,
        scene: &Scene,
        transforms: &[Affine],
        visible: impl IntoIterator<Item = usize>,
        camera: [f32; 3],
        editing: Option<usize>,
    ) -> BTreeMap<usize, Vec<MeshAsset>> {
        let current: HashMap<_, _> = scene.objects.iter().map(|o| (o.id, o.mesh)).collect();
        self.entries
            .retain(|id, entry| current.get(id) == Some(&Some(entry.mesh)));
        let mut result = BTreeMap::new();
        for i in visible {
            if editing == Some(i) {
                continue;
            }
            let (Some(object), Some(&world)) = (scene.objects.get(i), transforms.get(i)) else {
                continue;
            };
            let Some(mesh) = object.mesh else { continue };
            let Some(field) = scene.terrain(mesh) else {
                continue;
            };
            let Some(inverse) = world.inverse() else {
                continue;
            };
            if self
                .entries
                .get(&object.id)
                .is_none_or(|entry| entry.field != *field)
            {
                let Ok(cache) = TerrainRenderCache::new(field, 16) else {
                    continue;
                };
                self.entries.insert(
                    object.id,
                    Entry {
                        mesh,
                        field: field.clone(),
                        cache,
                    },
                );
            }
            let entry = self
                .entries
                .get_mut(&object.id)
                .expect("terrain cache exists");
            let local = inverse.point(camera);
            let (width, depth, spacing) = field.dimensions();
            let half_x = (width - 1) as f32 * spacing * 0.5;
            let half_z = (depth - 1) as f32 * spacing * 0.5;
            // The ordinary viewport retains the whole terrain, with distant tiles at lower LOD.
            let radius = (local[0].abs() + half_x).hypot(local[2].abs() + half_z) + 1.;
            if entry
                .cache
                .update(field, local, radius, None, false)
                .is_ok()
            {
                result.insert(
                    i,
                    entry
                        .cache
                        .assets()
                        .map(|(_, asset)| asset.clone())
                        .collect(),
                );
            }
        }
        result
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{HeightField, SceneObject, Transform};

    #[test]
    fn tiles_follow_transforms_and_selected_terrain_keeps_source_mesh() {
        let field = HeightField::flat(33, 33, 1., 0.).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(gana_core::TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Terrain".into(),
            transform: Transform {
                position: [100., 0., 0.],
                ..Default::default()
            },
        });
        let transforms = scene.world_transforms().unwrap();
        let mut viewport = TerrainViewport::default();
        let tiles = viewport.update(&scene, &transforms, [0], [100., 0., 0.], None);
        assert_eq!(tiles[&0].len(), 4);
        assert!(viewport
            .update(&scene, &transforms, [0], [100., 0., 0.], Some(0))
            .is_empty());
        assert_eq!(viewport.entries.len(), 1);
        scene.objects.clear();
        viewport.update(&scene, &[], [], [0.; 3], None);
        assert!(viewport.entries.is_empty());
    }
}
