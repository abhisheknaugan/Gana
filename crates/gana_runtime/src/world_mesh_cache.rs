//! Verified external mesh reuse across streamed bundle cells.
use gana_core::scene_io::{BundleMeshEntry, BundleSceneLoad, VerifiedBundleMesh};
use std::collections::{BTreeMap, VecDeque};

/// Separate limits for serialized documents and estimated decoded mesh storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldMeshCacheBudget {
    pub serialized_bytes: u64,
    pub estimated_bytes: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldMeshCacheStats {
    pub resident_documents: usize,
    pub serialized_bytes: u64,
    pub estimated_bytes: u64,
    pub documents_read: u64,
    pub reused_documents: u64,
    pub evicted_documents: u64,
    pub budget_bypasses: u64,
}

struct CachedMesh {
    document: VerifiedBundleMesh,
    estimated_bytes: u64,
}

/// LRU cache of verified revisions. Budgets cover cache ownership only.
/// Returned scenes may retain shared meshes after eviction.
pub struct WorldMeshCache {
    budget: WorldMeshCacheBudget,
    entries: BTreeMap<BundleMeshEntry, CachedMesh>,
    order: VecDeque<BundleMeshEntry>,
    stats: WorldMeshCacheStats,
}

impl WorldMeshCache {
    pub fn new(budget: WorldMeshCacheBudget) -> Result<Self, String> {
        if budget.serialized_bytes == 0 || budget.estimated_bytes == 0 {
            return Err("World mesh cache budgets must be positive".into());
        }
        Ok(Self {
            budget,
            entries: BTreeMap::new(),
            order: VecDeque::new(),
            stats: WorldMeshCacheStats::default(),
        })
    }

    pub fn stats(&self) -> WorldMeshCacheStats {
        self.stats
    }

    pub(crate) fn load_cell(
        &mut self,
        store: &crate::WorldCellStore,
        cell: gana_core::CellCoord,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(gana_core::Scene, u64), String> {
        let Some(mut load) = store.bundle_load_cancellable(cell, cancelled)? else {
            return store.load_with_size_cancellable(cell, cancelled);
        };
        self.stage(&mut load, cancelled)?;
        loop {
            if load.step_cancellable(1, u64::MAX, cancelled)?.remaining == 0 {
                break;
            }
        }
        if cancelled() {
            return Err("World cell load cancelled".into());
        }
        load.finish_with_size()
    }

    fn evict(&mut self) -> Result<(), String> {
        let key = self
            .order
            .pop_front()
            .ok_or("Mesh cache accounting mismatch")?;
        let entry = self
            .entries
            .remove(&key)
            .ok_or("Mesh cache accounting mismatch")?;
        self.stats.resident_documents -= 1;
        self.stats.serialized_bytes -= key.serialized_bytes;
        self.stats.estimated_bytes -= entry.estimated_bytes;
        self.stats.evicted_documents = self.stats.evicted_documents.saturating_add(1);
        Ok(())
    }

    /// Stage all external meshes for a cell, reusing matching verified revisions.
    /// A failure leaves the scene load unchanged. Verified cache entries may remain.
    pub fn stage(
        &mut self,
        load: &mut BundleSceneLoad,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let pending: Vec<_> = load.pending_mesh_entries().collect();
        let mut documents = Vec::with_capacity(pending.len());
        for key in pending {
            if cancelled() {
                return Err("World mesh staging cancelled".into());
            }
            if let Some(entry) = self.entries.get(&key) {
                documents.push(entry.document.clone());
                self.order.retain(|old| *old != key);
                self.order.push_back(key);
                self.stats.reused_documents = self.stats.reused_documents.saturating_add(1);
                continue;
            }
            let document = load
                .mesh_reader()
                .load_verified_cancellable(key.mesh, cancelled)?;
            self.stats.documents_read = self.stats.documents_read.saturating_add(1);
            let estimated_bytes = document.asset().estimated_heap_bytes();
            if key.serialized_bytes <= self.budget.serialized_bytes
                && estimated_bytes <= self.budget.estimated_bytes
            {
                while self.stats.serialized_bytes
                    > self.budget.serialized_bytes - key.serialized_bytes
                    || self.stats.estimated_bytes > self.budget.estimated_bytes - estimated_bytes
                {
                    self.evict()?;
                }
                self.stats.serialized_bytes += key.serialized_bytes;
                self.stats.estimated_bytes += estimated_bytes;
                self.stats.resident_documents += 1;
                self.entries.insert(
                    key,
                    CachedMesh {
                        document: document.clone(),
                        estimated_bytes,
                    },
                );
                self.order.push_back(key);
            } else {
                self.stats.budget_bypasses = self.stats.budget_bypasses.saturating_add(1);
            }
            documents.push(document);
        }
        if cancelled() {
            return Err("World mesh staging cancelled".into());
        }
        load.stage_verified_meshes(&documents.iter().collect::<Vec<_>>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{CellCoord, Mesh, MeshAsset, Scene};

    #[test]
    #[ignore = "synthetic mesh cache timing and retained allocation benchmark"]
    fn shared_textured_mesh_cache_benchmark() {
        use std::time::Instant;
        let root =
            std::env::temp_dir().join(format!("gana-mesh-cache-bench-{}", std::process::id()));
        let store = crate::WorldCellStore::create(&root).unwrap();
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap()
        .with_materials(vec![gana_core::Material::default()], vec![0])
        .unwrap()
        .with_textures(
            vec![[0., 0.], [1., 0.], [0., 1.]],
            vec![gana_core::Texture::new(256, 256, vec![127; 256 * 256 * 4]).unwrap()],
            vec![Some(0)],
        )
        .unwrap();
        let asset = MeshAsset::new("Shared".into(), mesh).unwrap();
        let per_mesh = asset.estimated_heap_bytes();
        let mut scene = Scene::default();
        scene.add_asset(asset).unwrap();
        let cells: Vec<_> = (0..16).map(|x| CellCoord { x, z: 0 }).collect();
        for &cell in &cells {
            store.save_bundle_new(cell, &scene).unwrap();
        }
        let start = Instant::now();
        let baseline: Vec<_> = cells
            .iter()
            .map(|&cell| store.load(cell).unwrap())
            .collect();
        let baseline_time = start.elapsed();
        let start = Instant::now();
        let mut cache = WorldMeshCache::new(WorldMeshCacheBudget {
            serialized_bytes: 8_000_000,
            estimated_bytes: 8_000_000,
        })
        .unwrap();
        let cached: Vec<_> = cells
            .iter()
            .map(|&cell| cache.load_cell(&store, cell, &|| false).unwrap().0)
            .collect();
        let cached_time = start.elapsed();
        assert!(std::sync::Arc::ptr_eq(
            &cached[0].assets[0].mesh,
            &cached[15].assets[0].mesh
        ));
        assert!(!std::sync::Arc::ptr_eq(
            &baseline[0].assets[0].mesh,
            &baseline[15].assets[0].mesh
        ));
        println!("16 cells, shared 256x256 texture: baseline {:?}, cached {:?}, independent mesh estimates {} bytes, cache {:?}",
            baseline_time, cached_time, per_mesh * cells.len() as u64, cache.stats());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cache_reuses_revisions_evicts_and_bypasses_oversized_meshes() {
        let root =
            std::env::temp_dir().join(format!("gana-world-mesh-cache-{}", std::process::id()));
        let store = crate::WorldCellStore::create(&root).unwrap();
        let make = |size| {
            MeshAsset::new(
                "Triangle".into(),
                Mesh::new(
                    vec![[0., 0., 0.], [size, 0., 0.], [0., 1., 0.]],
                    vec![[0, 1, 2]],
                )
                .unwrap(),
            )
            .unwrap()
        };
        let first = make(1.);
        let second = make(2.);
        let budget = WorldMeshCacheBudget {
            serialized_bytes: 1_000_000,
            estimated_bytes: first
                .estimated_heap_bytes()
                .max(second.estimated_heap_bytes()),
        };
        let cells = [
            CellCoord { x: 0, z: 0 },
            CellCoord { x: 1, z: 0 },
            CellCoord { x: 2, z: 0 },
        ];
        for (cell, asset) in cells.into_iter().zip([first.clone(), first, second]) {
            let mut scene = Scene::default();
            scene.add_asset(asset).unwrap();
            store.save_bundle_new(cell, &scene).unwrap();
        }
        let mut cache = WorldMeshCache::new(budget).unwrap();
        let (a, _) = cache.load_cell(&store, cells[0], &|| false).unwrap();
        let (b, _) = cache.load_cell(&store, cells[1], &|| false).unwrap();
        assert!(std::sync::Arc::ptr_eq(&a.assets[0].mesh, &b.assets[0].mesh));
        assert_eq!(cache.stats().documents_read, 1);
        assert_eq!(cache.stats().reused_documents, 1);
        cache.load_cell(&store, cells[2], &|| false).unwrap();
        assert_eq!(cache.stats().evicted_documents, 1);
        assert_eq!(cache.stats().resident_documents, 1);
        assert!(cache.load_cell(&store, cells[0], &|| true).is_err());
        let mut tiny = WorldMeshCache::new(WorldMeshCacheBudget {
            serialized_bytes: 1,
            estimated_bytes: 1,
        })
        .unwrap();
        tiny.load_cell(&store, cells[0], &|| false).unwrap();
        assert_eq!(tiny.stats().budget_bypasses, 1);
        assert_eq!(tiny.stats().resident_documents, 0);
        assert!(WorldMeshCache::new(WorldMeshCacheBudget {
            serialized_bytes: 0,
            estimated_bytes: 1
        })
        .is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
