use gana_core::{Affine, HeightField, MeshAsset, Scene, TerrainEdgeNormalSet, TerrainRenderCache};
use std::collections::{BTreeMap, HashMap};

// Larger editor tiles reduce repeated surface binding and asset hashing after
// paint strokes. The cache still selects detail independently for each tile.
const VIEWPORT_TILE_CELLS: usize = 64;

struct Entry {
    mesh: u64,
    field: HeightField,
    cache: TerrainRenderCache,
    normals: Option<TerrainEdgeNormalSet>,
}

#[derive(Default)]
pub struct TerrainViewport {
    entries: HashMap<u64, Entry>,
    seams: crate::terrain_seam_preview::TerrainSeamPreview,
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
        let visible: Vec<_> = visible.into_iter().collect();
        self.seams.update_viewport(scene, &visible);
        let seams = &self.seams;
        self.entries
            .retain(|id, entry| seams.mesh_for(*id) == Some(entry.mesh));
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
                let Ok(cache) = TerrainRenderCache::new(field, VIEWPORT_TILE_CELLS) else {
                    continue;
                };
                self.entries.insert(
                    object.id,
                    Entry {
                        mesh,
                        field: field.clone(),
                        cache,
                        normals: None,
                    },
                );
            }
            let entry = self
                .entries
                .get_mut(&object.id)
                .expect("terrain cache exists");
            let normals = self.seams.normals(object.id);
            let unchanged = match (&entry.normals, normals) {
                (Some(a), Some(b)) => a.shares_storage(b),
                (None, None) => true,
                _ => false,
            };
            if !unchanged {
                let (w, d, _) = field.dimensions();
                let set = normals
                    .cloned()
                    .or_else(|| TerrainEdgeNormalSet::new(w, d, Default::default()).ok());
                if let Some(set) = set {
                    if entry.cache.set_shared_edge_normals(set).is_ok() {
                        entry.normals = normals.cloned();
                    }
                }
            }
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
        self.seams = Default::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{HeightField, SceneObject, Transform};

    #[test]
    fn tiles_follow_transforms_and_selected_terrain_keeps_source_mesh() {
        let field = HeightField::flat(129, 129, 1., 0.).unwrap();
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

    #[test]
    fn painted_surface_refreshes_viewport_tiles() {
        let field = HeightField::flat(129, 129, 1., 0.).unwrap();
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
            transform: Transform::default(),
        });
        let transforms = scene.world_transforms().unwrap();
        let mut viewport = TerrainViewport::default();
        let before = viewport.update(&scene, &transforms, [0], [0., 10., 0.], None);
        scene
            .paint_terrain_tiles(&[1], [0., 0.], 8., 1., 1)
            .unwrap();
        let after = viewport.update(&scene, &transforms, [0], [0., 10., 0.], None);
        assert_eq!(after[&0].len(), before[&0].len());
        assert!(before[&0].iter().zip(&after[&0]).any(|(a, b)| a.id != b.id));
    }
}
