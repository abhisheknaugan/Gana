//! Optional serialized-byte-bounded terrain reuse for world cell loading.
use crate::{BundleTerrainResidency, WorldCellStore};
use gana_core::scene_io::BundleTerrainEntry;
use gana_core::{CellCoord, Scene, TerrainAsset};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

type RevisionKey = (u64, u64, u64);

fn revision_key(entry: BundleTerrainEntry) -> RevisionKey {
    (entry.mesh, entry.fingerprint, entry.serialized_bytes)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldTerrainCacheStats {
    pub resident_cells: usize,
    /// Serialized-byte budget currently applied by the cache worker.
    pub budget_bytes: u64,
    /// Optional limit on estimated decoded field backing storage.
    pub field_budget_bytes: Option<u64>,
    pub serialized_bytes: u64,
    /// Estimated decoded field backing storage, deduplicated across cached cells.
    /// Excludes meshes, GPU resources and scenes retained by callers.
    pub estimated_field_heap_bytes: u64,
    pub reused_documents: u64,
    /// Documents read into the cache, excluding uncached scene staging.
    pub documents_read: u64,
    pub evicted_cells: u64,
    /// Loaded cells skipped because their decoded fields exceed the limit.
    pub field_budget_bypasses: u64,
}

/// Reuses verified terrain documents across cell loads. The budget covers
/// serialized bytes retained by the cache, excluding scenes held by callers.
pub struct WorldTerrainCache {
    budget: u64,
    field_budget: Option<u64>,
    cells: BTreeMap<CellCoord, BundleTerrainResidency>,
    revisions: BTreeMap<RevisionKey, BTreeSet<CellCoord>>,
    order: VecDeque<CellCoord>,
    stats: WorldTerrainCacheStats,
}

impl WorldTerrainCache {
    pub fn new(budget: u64) -> Result<Self, String> {
        if budget == 0 {
            return Err("World terrain cache budget must be nonzero".into());
        }
        Ok(Self {
            budget,
            field_budget: None,
            cells: BTreeMap::new(),
            revisions: BTreeMap::new(),
            order: VecDeque::new(),
            stats: WorldTerrainCacheStats::default(),
        })
    }

    pub fn stats(&self) -> WorldTerrainCacheStats {
        WorldTerrainCacheStats {
            resident_cells: self.cells.len(),
            budget_bytes: self.budget,
            field_budget_bytes: self.field_budget,
            serialized_bytes: self.cells.values().map(|cell| cell.resident_bytes()).sum(),
            estimated_field_heap_bytes: TerrainAsset::estimated_shared_field_heap_bytes(
                self.cells
                    .values()
                    .flat_map(|cell| cell.residents().map(|(_, terrain)| terrain)),
            ),
            ..self.stats
        }
    }

    fn field_bytes_with(&self, candidate: Option<&BundleTerrainResidency>) -> u64 {
        TerrainAsset::estimated_shared_field_heap_bytes(
            self.cells
                .values()
                .chain(candidate)
                .flat_map(|cell| cell.residents().map(|(_, terrain)| terrain)),
        )
    }

    fn remove_cell(&mut self, cell: CellCoord) -> Option<BundleTerrainResidency> {
        let removed = self.cells.remove(&cell)?;
        for (&id, _) in removed.residents() {
            let key = revision_key(removed.verified(id).unwrap().entry());
            let sources = self
                .revisions
                .get_mut(&key)
                .expect("Missing terrain revision index");
            sources.remove(&cell);
            if sources.is_empty() {
                self.revisions.remove(&key);
            }
        }
        Some(removed)
    }

    fn insert_cell(&mut self, cell: CellCoord, residency: BundleTerrainResidency) {
        assert!(!self.cells.contains_key(&cell));
        for (&id, _) in residency.residents() {
            let key = revision_key(residency.verified(id).unwrap().entry());
            self.revisions.entry(key).or_default().insert(cell);
        }
        self.cells.insert(cell, residency);
    }

    fn evict_oldest(&mut self) -> Result<CellCoord, String> {
        let cell = self
            .order
            .pop_front()
            .ok_or("World terrain cache accounting mismatch")?;
        self.remove_cell(cell)
            .ok_or("World terrain cache accounting mismatch")?;
        self.stats.evicted_cells = self.stats.evicted_cells.saturating_add(1);
        Ok(cell)
    }

    /// Remove a cached cell without affecting scenes already returned to callers.
    /// Explicit invalidation does not count as a budget eviction.
    pub fn invalidate_cell(&mut self, cell: CellCoord) -> bool {
        let removed = self.remove_cell(cell).is_some();
        if removed {
            self.order.retain(|key| *key != cell);
        }
        removed
    }

    /// Remove every cached cell containing this exact verified terrain revision.
    /// Other revisions and caller-owned scenes remain intact. Returns cells in
    /// least-recently-used order.
    pub fn invalidate_revision(
        &mut self,
        mesh: u64,
        fingerprint: u64,
        serialized_bytes: u64,
    ) -> Vec<CellCoord> {
        let Some(cells) = self
            .revisions
            .get(&(mesh, fingerprint, serialized_bytes))
            .cloned()
        else {
            return Vec::new();
        };
        let ordered: Vec<_> = self
            .order
            .iter()
            .copied()
            .filter(|cell| cells.contains(cell))
            .collect();
        for &cell in &ordered {
            self.invalidate_cell(cell);
        }
        ordered
    }

    /// Limit estimated decoded field storage. `None` removes the limit.
    /// Evicts least-recently-used cells immediately and returns their IDs.
    pub fn set_field_budget(&mut self, budget: Option<u64>) -> Result<Vec<CellCoord>, String> {
        if budget == Some(0) {
            return Err("World terrain field budget must be positive".into());
        }
        let mut evicted = Vec::new();
        while budget.is_some_and(|limit| self.field_bytes_with(None) > limit) {
            evicted.push(self.evict_oldest()?);
        }
        self.field_budget = budget;
        Ok(evicted)
    }

    /// Change the serialized-byte cache budget and evict least recently used
    /// cells immediately. Loaded scenes owned by callers are unaffected.
    /// Returns evicted cells in eviction order. A zero budget changes nothing.
    pub fn set_budget(&mut self, budget: u64) -> Result<Vec<CellCoord>, String> {
        if budget == 0 {
            return Err("World terrain cache budget must be nonzero".into());
        }
        let mut retained: u64 = self.cells.values().map(|cell| cell.resident_bytes()).sum();
        let mut evicted = Vec::new();
        while retained > budget {
            let cell = self.order.pop_front().expect("Terrain cache LRU is empty");
            retained -= self
                .remove_cell(cell)
                .expect("Terrain cache LRU is inconsistent")
                .resident_bytes();
            self.stats.evicted_cells = self.stats.evicted_cells.saturating_add(1);
            evicted.push(cell);
        }
        self.budget = budget;
        Ok(evicted)
    }

    /// Load a complete cell, retaining only terrain that fits the cache.
    /// Cancellation or failure retains the previous cache entry and returns no scene.
    pub fn load(
        &mut self,
        store: &WorldCellStore,
        cell: CellCoord,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Scene, u64), String> {
        self.load_with_mesh_cache(store, cell, cancelled, None)
    }

    pub(crate) fn load_with_mesh_cache(
        &mut self,
        store: &WorldCellStore,
        cell: CellCoord,
        cancelled: &dyn Fn() -> bool,
        mut mesh_cache: Option<&mut crate::WorldMeshCache>,
    ) -> Result<(Scene, u64), String> {
        if cancelled() {
            return Err("World cell load cancelled".into());
        }
        // Field storage is shared on clone. Keep the old snapshot and LRU
        // position until the replacement scene has been validated successfully.
        let previous = self.cells.get(&cell).cloned();
        let Some(reader) = store.terrain_reader_cancellable(cell, cancelled)? else {
            let result = if let Some(cache) = mesh_cache.as_mut() {
                cache.load_cell(store, cell, cancelled)?
            } else {
                store.load_with_size_cancellable(cell, cancelled)?
            };
            self.remove_cell(cell);
            self.order.retain(|key| *key != cell);
            return Ok(result);
        };
        let ids: Vec<_> = reader.terrain_ids().collect();
        let mut reused_documents = 0u64;
        let mut residency = if let Some(mut previous) = previous {
            previous.set_budget(self.budget)?;
            let refresh = previous.refresh(reader, &ids)?;
            reused_documents = refresh.reused_documents as u64;
            previous
        } else {
            let mut residency = BundleTerrainResidency::new(reader, self.budget)?;
            residency.request(&ids)?;
            residency
        };
        // A document can be referenced by several cells. Reuse only revisions
        // verified against the receiving snapshot, before issuing more reads.
        let mut shared = Vec::new();
        for entry in residency.pending_entries() {
            if cancelled() {
                return Err("World cell load cancelled".into());
            }
            if let Some(sources) = self.revisions.get(&revision_key(entry)) {
                if let Some(document) = sources
                    .iter()
                    .filter(|&&source| source != cell)
                    .find_map(|source| self.cells.get(source)?.verified(entry.mesh))
                {
                    shared.push(document);
                }
            }
        }
        reused_documents =
            reused_documents.saturating_add(residency.reuse_verified(&shared)? as u64);
        let status = residency.status();
        let required = status.resident_bytes + status.pending_bytes;
        while residency.status().pending_documents != 0 {
            let step = residency.step_cancellable(1, u64::MAX, cancelled)?;
            self.stats.documents_read = self
                .stats
                .documents_read
                .saturating_add(step.loaded_documents as u64);
        }
        let mut load = store
            .bundle_load_reusing_cancellable(cell, &residency, cancelled)?
            .ok_or("World cell storage changed")?;
        if let Some(cache) = mesh_cache.as_mut() {
            cache.stage(&mut load, cancelled)?;
        }
        loop {
            if cancelled() {
                return Err("World cell load cancelled".into());
            }
            if load.step_cancellable(1, u64::MAX, cancelled)?.remaining == 0 {
                break;
            }
        }
        let result = load.finish_with_size()?;
        if cancelled() {
            return Err("World cell load cancelled".into());
        }
        self.stats.reused_documents = self.stats.reused_documents.saturating_add(reused_documents);
        self.remove_cell(cell);
        self.order.retain(|key| *key != cell);
        let candidate_fits = self.field_budget.is_none_or(|limit| {
            TerrainAsset::estimated_shared_field_heap_bytes(
                residency.residents().map(|(_, terrain)| terrain),
            ) <= limit
        });
        if residency.resident_bytes() != 0 && !candidate_fits {
            self.stats.field_budget_bypasses = self.stats.field_budget_bypasses.saturating_add(1);
        }
        if residency.resident_bytes() != 0 && candidate_fits {
            let mut retained: u64 = self.cells.values().map(|cell| cell.resident_bytes()).sum();
            while retained > self.budget - required
                || self
                    .field_budget
                    .is_some_and(|limit| self.field_bytes_with(Some(&residency)) > limit)
            {
                let oldest = *self
                    .order
                    .front()
                    .ok_or("World terrain cache accounting mismatch")?;
                retained -= self
                    .cells
                    .get(&oldest)
                    .ok_or("World terrain cache accounting mismatch")?
                    .resident_bytes();
                self.evict_oldest()?;
            }
            self.insert_cell(cell, residency);
            self.order.push_back(cell);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{HeightField, TerrainAsset};
    use std::path::PathBuf;

    struct Directory(PathBuf);
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scene(height: f32) -> Scene {
        let field = HeightField::flat(9, 9, 1., height).unwrap();
        let mesh = field.to_mesh().unwrap().content_id();
        let mut scene = Scene::default();
        scene
            .add_terrain_asset("Ground".into(), TerrainAsset { mesh, field })
            .unwrap();
        scene
    }

    #[test]
    fn invalidating_a_revision_preserves_other_cells_and_returned_scenes() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = Directory(std::env::temp_dir().join(format!(
            "gana-terrain-invalidate-{}-{nonce}",
            std::process::id()
        )));
        let store = WorldCellStore::create(&directory.0).unwrap();
        let a = CellCoord { x: 0, z: 0 };
        let b = CellCoord { x: 1, z: 0 };
        let c = CellCoord { x: 2, z: 0 };
        let original = scene(0.);
        store.save_bundle_new(a, &original).unwrap();
        store.save_bundle_new(b, &original).unwrap();
        store.save_bundle_new(c, &scene(1.)).unwrap();
        let mut cache = WorldTerrainCache::new(u64::MAX).unwrap();
        let retained = cache.load(&store, a, &|| false).unwrap().0;
        cache.load(&store, b, &|| false).unwrap();
        cache.load(&store, c, &|| false).unwrap();
        let key = revision_key(
            cache.cells[&a]
                .verified(original.terrains[0].mesh)
                .unwrap()
                .entry(),
        );
        assert!(cache
            .invalidate_revision(key.0, key.1, key.2 + 1)
            .is_empty());
        assert_eq!(cache.invalidate_revision(key.0, key.1, key.2), vec![a, b]);
        assert_eq!(cache.stats().resident_cells, 1);
        assert_eq!(cache.stats().evicted_cells, 0);
        assert_eq!(retained, original);
        assert!(!cache.invalidate_cell(a));
        assert!(cache.invalidate_cell(c));
        assert!(cache.revisions.is_empty());
        cache.load(&store, a, &|| false).unwrap();
        assert_eq!(cache.stats().documents_read, 3);
    }

    #[test]
    fn shares_verified_documents_across_cells_but_rejects_changed_terrain() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = Directory(std::env::temp_dir().join(format!(
            "gana-world-terrain-shared-{}-{nonce}",
            std::process::id()
        )));
        let store = WorldCellStore::create(&directory.0).unwrap();
        let a = CellCoord { x: 0, z: 0 };
        let b = CellCoord { x: 1, z: 0 };
        let c = CellCoord { x: 2, z: 0 };
        let original = scene(0.);
        let changed = scene(1.);
        assert_ne!(changed.terrains[0].mesh, original.terrains[0].mesh);
        store.save_bundle_new(a, &original).unwrap();
        store.save_bundle_new(b, &original).unwrap();
        store.save_bundle_new(c, &changed).unwrap();
        let mut cache = WorldTerrainCache::new(u64::MAX).unwrap();
        let first = cache.load(&store, a, &|| false).unwrap().0;
        let before = cache.stats();
        let checks = std::cell::Cell::new(0);
        assert!(cache
            .load(&store, b, &|| {
                checks.set(checks.get() + 1);
                checks.get() >= 2
            })
            .is_err());
        assert_eq!(cache.stats().reused_documents, before.reused_documents);
        assert_eq!(cache.stats().resident_cells, before.resident_cells);
        let second = cache.load(&store, b, &|| false).unwrap().0;
        assert!(first.terrains[0]
            .field
            .shares_storage(&second.terrains[0].field));
        assert_eq!(cache.stats().documents_read, 1);
        assert_eq!(cache.stats().reused_documents, 1);
        assert_eq!(cache.stats().estimated_field_heap_bytes, 9 * 9 * 4);
        assert_eq!(cache.load(&store, c, &|| false).unwrap().0, changed);
        assert_eq!(cache.stats().documents_read, 2);
        let id = original.terrains[0].mesh;
        let key = revision_key(cache.cells[&a].verified(id).unwrap().entry());
        assert_eq!(cache.revisions[&key], BTreeSet::from([a, b]));
        assert_eq!(cache.evict_oldest().unwrap(), a);
        assert_eq!(cache.revisions[&key], BTreeSet::from([b]));
        cache.load(&store, a, &|| false).unwrap();
        assert_eq!(cache.stats().documents_read, 2);
        assert_eq!(cache.evict_oldest().unwrap(), b);
        assert_eq!(cache.evict_oldest().unwrap(), c);
        assert_eq!(cache.evict_oldest().unwrap(), a);
        assert!(cache.revisions.is_empty());
        cache.load(&store, b, &|| false).unwrap();
        assert_eq!(cache.stats().documents_read, 3);
    }

    #[test]
    #[ignore = "synthetic cross-cell terrain cache benchmark"]
    fn benchmark_shared_terrain_revisions() {
        use std::time::Instant;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = Directory(std::env::temp_dir().join(format!(
            "gana-world-terrain-bench-{}-{nonce}",
            std::process::id()
        )));
        let store = WorldCellStore::create(&directory.0).unwrap();
        let field = HeightField::flat(33, 33, 1., 0.).unwrap();
        let mesh = field.to_mesh().unwrap().content_id();
        let mut scene = Scene::default();
        scene
            .add_terrain_asset("Ground".into(), TerrainAsset { mesh, field })
            .unwrap();
        let cells: Vec<_> = (0..12).map(|x| CellCoord { x, z: 0 }).collect();
        for &cell in &cells {
            store.save_bundle_new(cell, &scene).unwrap();
        }
        let start = Instant::now();
        let mut cold_reads = 0;
        for &cell in &cells {
            let mut cache = WorldTerrainCache::new(u64::MAX).unwrap();
            std::hint::black_box(cache.load(&store, cell, &|| false).unwrap());
            cold_reads += cache.stats().documents_read;
        }
        let cold = start.elapsed();
        let mut cache = WorldTerrainCache::new(u64::MAX).unwrap();
        let start = Instant::now();
        for &cell in &cells {
            std::hint::black_box(cache.load(&store, cell, &|| false).unwrap());
        }
        let shared = start.elapsed();
        assert_eq!(cold_reads, 12);
        assert_eq!(cache.stats().documents_read, 1);
        assert_eq!(cache.stats().reused_documents, 11);
        eprintln!("12 cell loads, cold {cold:?} ({cold_reads} reads), shared {shared:?} (1 read)");
    }

    #[test]
    fn cache_reuses_revisions_evicts_and_respects_cancellation() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = Directory(std::env::temp_dir().join(format!(
            "gana-world-terrain-cache-{}-{nonce}",
            std::process::id()
        )));
        let store = WorldCellStore::create(&directory.0).unwrap();
        let a = CellCoord { x: 0, z: 0 };
        let b = CellCoord { x: 1, z: 0 };
        let first = scene(0.);
        let second = scene(1.);
        store.save_bundle_new(a, &first).unwrap();
        store.save_bundle_new(b, &second).unwrap();
        let size = |cell| {
            store
                .terrain_reader(cell)
                .unwrap()
                .unwrap()
                .entries()
                .next()
                .unwrap()
                .serialized_bytes
        };
        let budget = size(a).max(size(b));
        assert!(budget < size(a) + size(b));
        assert!(WorldTerrainCache::new(0).is_err());
        let mut cache = WorldTerrainCache::new(budget).unwrap();
        assert_eq!(cache.load(&store, a, &|| false).unwrap().0, first);
        let first_field_bytes = cache.stats().estimated_field_heap_bytes;
        assert!(first_field_bytes >= 9 * 9 * 4);
        assert_eq!(cache.load(&store, a, &|| false).unwrap().0, first);
        assert_eq!(cache.stats().estimated_field_heap_bytes, first_field_bytes);
        assert_eq!(cache.stats().reused_documents, 1);
        assert_eq!(cache.stats().documents_read, 1);
        assert!(cache.load(&store, b, &|| true).is_err());
        assert_eq!(cache.load(&store, b, &|| false).unwrap().0, second);
        assert_eq!(cache.stats().evicted_cells, 1);
        assert!(cache.stats().estimated_field_heap_bytes >= 9 * 9 * 4);
        assert!(cache.stats().serialized_bytes <= budget);
        assert_eq!(cache.load(&store, a, &|| false).unwrap().0, first);
        let changed = scene(2.);
        store.save(a, &changed).unwrap();
        assert_eq!(cache.load(&store, a, &|| false).unwrap().0, changed);
        assert_eq!(cache.stats().reused_documents, 1);
        assert!(cache.stats().serialized_bytes <= budget);
        let mut tiny = WorldTerrainCache::new(1).unwrap();
        assert_eq!(tiny.load(&store, a, &|| false).unwrap().0, changed);
        assert_eq!(tiny.stats().resident_cells, 0);
        assert_eq!(tiny.stats().estimated_field_heap_bytes, 0);
    }

    #[test]
    fn resizing_evicts_least_recent_cells_without_changing_loaded_scenes() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = Directory(std::env::temp_dir().join(format!(
            "gana-world-terrain-resize-{}-{nonce}",
            std::process::id()
        )));
        let store = WorldCellStore::create(&directory.0).unwrap();
        let a = CellCoord { x: 0, z: 0 };
        let b = CellCoord { x: 1, z: 0 };
        let first = scene(0.);
        let second = scene(1.);
        store.save_bundle_new(a, &first).unwrap();
        store.save_bundle_new(b, &second).unwrap();
        let size = |cell| {
            store
                .terrain_reader(cell)
                .unwrap()
                .unwrap()
                .entries()
                .next()
                .unwrap()
                .serialized_bytes
        };
        let single = size(a).max(size(b));
        let mut cache = WorldTerrainCache::new(size(a) + size(b)).unwrap();
        let held = cache.load(&store, a, &|| false).unwrap().0;
        cache.load(&store, b, &|| false).unwrap();
        cache.load(&store, a, &|| false).unwrap();
        let before = cache.stats();
        assert!(cache.set_budget(0).is_err());
        assert_eq!(cache.stats(), before);
        assert_eq!(cache.set_budget(single).unwrap(), vec![b]);
        assert_eq!(cache.stats().resident_cells, 1);
        assert_eq!(held, first);
        assert!(cache.set_budget(size(a) + size(b)).unwrap().is_empty());
        cache.load(&store, b, &|| false).unwrap();
        assert_eq!(cache.stats().resident_cells, 2);
        let field_bytes = 9 * 9 * 4;
        let before = cache.stats();
        assert!(cache.set_field_budget(Some(0)).is_err());
        assert_eq!(cache.stats(), before);
        assert_eq!(cache.set_field_budget(Some(field_bytes)).unwrap(), vec![a]);
        assert_eq!(cache.stats().estimated_field_heap_bytes, field_bytes);
        cache.load(&store, a, &|| false).unwrap();
        assert_eq!(cache.stats().resident_cells, 1);
        assert!(cache.set_field_budget(Some(1)).unwrap().contains(&a));
        assert_eq!(cache.load(&store, b, &|| false).unwrap().0, second);
        assert_eq!(cache.stats().resident_cells, 0);
        assert!(cache.set_field_budget(None).unwrap().is_empty());
        cache.load(&store, b, &|| false).unwrap();
        assert_eq!(cache.stats().resident_cells, 1);
    }

    #[test]
    fn oversized_field_bypasses_cache_without_evicting_other_cells() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = Directory(std::env::temp_dir().join(format!(
            "gana-world-terrain-field-limit-{}-{nonce}",
            std::process::id()
        )));
        let store = WorldCellStore::create(&directory.0).unwrap();
        let small = CellCoord { x: 0, z: 0 };
        let large = CellCoord { x: 1, z: 0 };
        let first = scene(0.);
        let field = HeightField::flat(17, 17, 1., 2.).unwrap();
        let mesh = field.to_mesh().unwrap().content_id();
        let mut second = Scene::default();
        second
            .add_terrain_asset("Large".into(), TerrainAsset { mesh, field })
            .unwrap();
        store.save_bundle_new(small, &first).unwrap();
        store.save_bundle_new(large, &second).unwrap();
        let mut cache = WorldTerrainCache::new(u64::MAX).unwrap();
        cache.set_field_budget(Some(9 * 9 * 4)).unwrap();
        cache.load(&store, small, &|| false).unwrap();
        let before = cache.stats();
        assert_eq!(cache.load(&store, large, &|| false).unwrap().0, second);
        let after = cache.stats();
        assert_eq!(after.resident_cells, before.resident_cells);
        assert_eq!(after.serialized_bytes, before.serialized_bytes);
        assert_eq!(
            after.estimated_field_heap_bytes,
            before.estimated_field_heap_bytes
        );
        assert_eq!(after.evicted_cells, before.evicted_cells);
        assert_eq!(
            after.field_budget_bypasses,
            before.field_budget_bypasses + 1
        );
        cache.load(&store, small, &|| false).unwrap();
        assert_eq!(cache.stats().reused_documents, 1);
    }

    #[test]
    fn cancelled_load_preserves_unrelated_cached_cells() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = Directory(std::env::temp_dir().join(format!(
            "gana-world-terrain-cancel-{}-{nonce}",
            std::process::id()
        )));
        let store = WorldCellStore::create(&directory.0).unwrap();
        let a = CellCoord { x: 0, z: 0 };
        let b = CellCoord { x: 1, z: 0 };
        store.save_bundle_new(a, &scene(0.)).unwrap();
        store.save_bundle_new(b, &scene(1.)).unwrap();
        let mut cache = WorldTerrainCache::new(u64::MAX).unwrap();
        cache.load(&store, a, &|| false).unwrap();
        let before = cache.stats();
        let checks = std::cell::Cell::new(0);
        assert!(cache
            .load(&store, a, &|| {
                checks.set(checks.get() + 1);
                checks.get() >= 3
            })
            .is_err());
        assert_eq!(cache.stats().resident_cells, before.resident_cells);
        assert_eq!(cache.stats().serialized_bytes, before.serialized_bytes);
        checks.set(0);
        assert!(cache
            .load(&store, b, &|| {
                checks.set(checks.get() + 1);
                checks.get() >= 3
            })
            .is_err());
        assert_eq!(cache.stats().resident_cells, before.resident_cells);
        assert_eq!(cache.stats().serialized_bytes, before.serialized_bytes);
        cache.load(&store, a, &|| false).unwrap();
        assert!(cache.stats().reused_documents >= 1);
    }

    #[test]
    fn cancellation_at_each_cached_load_checkpoint_preserves_residency() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = Directory(std::env::temp_dir().join(format!(
            "gana-world-cache-checkpoints-{}-{nonce}",
            std::process::id()
        )));
        let store = WorldCellStore::create(&directory.0).unwrap();
        let a = CellCoord { x: 0, z: 0 };
        let b = CellCoord { x: 1, z: 0 };
        store.save_bundle_new(a, &scene(0.)).unwrap();
        store.save_bundle_new(b, &scene(1.)).unwrap();
        let mut cancelled_steps = 0;
        let mut completed = false;
        for checkpoint in 1..128 {
            let mut cache = WorldTerrainCache::new(u64::MAX).unwrap();
            cache.load(&store, a, &|| false).unwrap();
            let before = cache.stats();
            let calls = std::cell::Cell::new(0);
            let result = cache.load(&store, b, &|| {
                calls.set(calls.get() + 1);
                calls.get() >= checkpoint
            });
            if result.is_ok() {
                completed = true;
                break;
            }
            cancelled_steps += 1;
            assert_eq!(cache.stats().resident_cells, before.resident_cells);
            assert_eq!(cache.stats().serialized_bytes, before.serialized_bytes);
            assert_eq!(cache.stats().reused_documents, before.reused_documents);
            assert_eq!(cache.order, VecDeque::from([a]));
            assert!(cache.cells.contains_key(&a));
            assert!(!cache.cells.contains_key(&b));
        }
        assert!(completed && cancelled_steps >= 10);
    }
}
