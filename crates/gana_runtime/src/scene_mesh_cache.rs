//! Incremental scene mesh uploads, independent of the graphics backend.
use crate::{GlMeshDevice, MeshDrawData};
use gana_core::{Mesh, Scene};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Upload replaces a mesh atomically on failure. Removal is idempotent.
pub trait MeshBufferDevice {
    fn upload_mesh(&mut self, id: u64, data: &MeshDrawData) -> Result<(), String>;
    fn remove_mesh(&mut self, id: u64);
}

impl MeshBufferDevice for GlMeshDevice {
    fn upload_mesh(&mut self, id: u64, data: &MeshDrawData) -> Result<(), String> {
        self.upload(id, data)
    }
    fn remove_mesh(&mut self, id: u64) {
        self.remove(id);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MeshSyncStats {
    pub uploaded: usize,
    pub reused: usize,
}

/// Retains source Arcs so pointer identity is safe across scene snapshots.
/// Successful uploads are recorded individually and can be reused on retry.
pub struct SceneMeshCache<D> {
    device: D,
    sources: BTreeMap<u64, Arc<Mesh>>,
}

impl<D: MeshBufferDevice> SceneMeshCache<D> {
    pub fn new(device: D) -> Self {
        Self {
            device,
            sources: BTreeMap::new(),
        }
    }
    pub fn device(&self) -> &D {
        &self.device
    }
    /// Source corresponding to a resident buffer.
    pub fn source(&self, id: u64) -> Option<&Mesh> {
        self.sources.get(&id).map(Arc::as_ref)
    }

    pub fn len(&self) -> usize {
        self.sources.len()
    }
    pub fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }

    pub fn contains(&self, id: u64) -> bool {
        self.sources.contains_key(&id)
    }

    /// Validate all requested IDs before uploading. Unrequested meshes stay
    /// resident until explicitly evicted, avoiding streaming boundary churn.
    pub fn sync(
        &mut self,
        scene: &Scene,
        ids: impl IntoIterator<Item = u64>,
    ) -> Result<MeshSyncStats, String> {
        let ids: BTreeSet<_> = ids.into_iter().collect();
        let sources = self.resolve_sources(scene, &ids)?;
        self.upload_sources(sources)
    }

    /// Validate requested meshes before evicting anything. Requested IDs are
    /// always retained, even if omitted from the caller's keep set.
    pub fn sync_retained(
        &mut self,
        scene: &Scene,
        ids: impl IntoIterator<Item = u64>,
        keep: impl IntoIterator<Item = u64>,
    ) -> Result<MeshSyncStats, String> {
        let ids: BTreeSet<_> = ids.into_iter().collect();
        let sources = self.resolve_sources(scene, &ids)?;
        self.retain(keep.into_iter().chain(ids));
        self.upload_sources(sources)
    }

    fn resolve_sources(
        &self,
        scene: &Scene,
        ids: &BTreeSet<u64>,
    ) -> Result<Vec<(u64, Arc<Mesh>)>, String> {
        // Resolve requested assets in one scene pass. Reject ambiguous IDs
        // before issuing any device calls.
        let mut assets = BTreeMap::new();
        for asset in &scene.assets {
            if ids.contains(&asset.id) && assets.insert(asset.id, &asset.mesh).is_some() {
                return Err("Duplicate scene mesh ID".into());
            }
        }
        let cube = gana_core::builtin_cube_asset();
        if ids.contains(&cube.id) {
            assets.entry(cube.id).or_insert(&cube.mesh);
        }
        let mut sources = Vec::with_capacity(ids.len());
        for &id in ids {
            let mesh = *assets.get(&id).ok_or("Missing scene mesh")?;
            if !self
                .sources
                .get(&id)
                .is_some_and(|old| Arc::ptr_eq(old, mesh))
            {
                if mesh.content_id() != id {
                    return Err("Scene mesh ID mismatch".into());
                }
                if self
                    .sources
                    .get(&id)
                    .is_some_and(|old| old.as_ref() != mesh.as_ref())
                {
                    return Err("Scene mesh ID collision".into());
                }
            }
            sources.push((id, Arc::clone(mesh)));
        }
        Ok(sources)
    }

    fn upload_sources(&mut self, sources: Vec<(u64, Arc<Mesh>)>) -> Result<MeshSyncStats, String> {
        let mut stats = MeshSyncStats::default();
        for (id, mesh) in sources {
            if self.sources.contains_key(&id) {
                self.sources.insert(id, mesh);
                stats.reused += 1;
            } else {
                self.device
                    .upload_mesh(id, &MeshDrawData::from_mesh(&mesh)?)?;
                self.sources.insert(id, mesh);
                stats.uploaded += 1;
            }
        }
        Ok(stats)
    }

    pub fn evict(&mut self, id: u64) {
        if self.sources.remove(&id).is_some() {
            self.device.remove_mesh(id);
        }
    }

    /// Evict meshes outside the retained set before allocating new resources.
    pub fn retain(&mut self, ids: impl IntoIterator<Item = u64>) -> usize {
        let keep: BTreeSet<_> = ids.into_iter().collect();
        let removed: Vec<_> = self
            .sources
            .keys()
            .copied()
            .filter(|id| !keep.contains(id))
            .collect();
        let count = removed.len();
        for id in removed {
            self.evict(id);
        }
        count
    }

    pub fn clear(&mut self) {
        for id in self.sources.keys().copied() {
            self.device.remove_mesh(id);
        }
        self.sources.clear();
    }
}

impl SceneMeshCache<GlMeshDevice> {
    pub fn set_budget(&mut self, budget: usize) -> Result<(), String> {
        self.device.set_budget(budget)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::MeshAsset;

    #[derive(Default)]
    struct Device {
        uploaded: Vec<u64>,
        removed: Vec<u64>,
        fail: Option<u64>,
    }
    impl MeshBufferDevice for Device {
        fn upload_mesh(&mut self, id: u64, _: &MeshDrawData) -> Result<(), String> {
            if self.fail == Some(id) {
                return Err("Upload failed".into());
            }
            self.uploaded.push(id);
            Ok(())
        }
        fn remove_mesh(&mut self, id: u64) {
            self.removed.push(id);
        }
    }

    fn scene() -> (Scene, [u64; 2]) {
        let mut scene = Scene::default();
        let mut ids = [0; 2];
        for (i, id) in ids.iter_mut().enumerate() {
            let mesh = Mesh::new(
                vec![[0.; 3], [1., 0., 0.], [0., 1., i as f32]],
                vec![[0, 1, 2]],
            )
            .unwrap();
            *id = scene
                .add_asset(MeshAsset::new("mesh".into(), mesh).unwrap())
                .unwrap();
        }
        ids.sort();
        (scene, ids)
    }

    #[test]
    fn duplicate_scene_ids_are_rejected_before_upload() {
        let (mut scene, ids) = scene();
        scene.assets.push(scene.assets[0].clone());
        let mut cache = SceneMeshCache::new(Device::default());
        assert!(cache.sync(&scene, ids).is_err());
        assert!(cache.device().uploaded.is_empty());
    }

    #[test]
    fn retain_evicts_only_unreferenced_meshes() {
        let (scene, ids) = scene();
        let mut cache = SceneMeshCache::new(Device::default());
        cache.sync(&scene, ids).unwrap();
        assert_eq!(cache.retain([ids[1], ids[1]]), 1);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.device().removed, [ids[0]]);
        assert_eq!(cache.sync(&scene, [ids[1]]).unwrap().reused, 1);
    }

    #[test]
    fn retained_sync_validates_before_evicting_and_keeps_requested_ids() {
        let (scene, ids) = scene();
        let mut cache = SceneMeshCache::new(Device::default());
        cache.sync(&scene, ids).unwrap();
        assert!(cache.sync_retained(&scene, [u64::MAX], []).is_err());
        assert!(cache.device().removed.is_empty());
        assert_eq!(cache.len(), 2);
        let stats = cache.sync_retained(&scene, [ids[1]], []).unwrap();
        assert_eq!(
            stats,
            MeshSyncStats {
                uploaded: 0,
                reused: 1
            }
        );
        assert_eq!(cache.device().removed, [ids[0]]);
        assert!(cache.contains(ids[1]));
    }

    #[test]
    fn sync_reuses_sources_and_retries_partial_failure() {
        let (scene, ids) = scene();
        let mut cache = SceneMeshCache::new(Device {
            fail: Some(ids[1]),
            ..Default::default()
        });
        assert!(cache.sync(&scene, [ids[0], u64::MAX]).is_err());
        assert!(cache.is_empty());
        assert!(cache.sync(&scene, ids).is_err());
        assert_eq!(cache.len(), 1);
        cache.device.fail = None;
        assert_eq!(
            cache.sync(&scene, ids).unwrap(),
            MeshSyncStats {
                uploaded: 1,
                reused: 1
            }
        );
        assert_eq!(cache.sync(&scene.clone(), ids).unwrap().reused, 2);
        cache.evict(ids[0]);
        cache.evict(ids[0]);
        cache.clear();
        assert_eq!(cache.device().removed.len(), 2);
        assert!(cache.is_empty());
    }
}
