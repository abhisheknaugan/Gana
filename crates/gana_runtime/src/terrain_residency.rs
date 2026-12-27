//! Incremental residency for immutable terrain documents in a scene bundle.
use gana_core::{
    scene_io::{BundleSceneLoad, BundleTerrainEntry, BundleTerrainReader, VerifiedBundleTerrain},
    TerrainAsset,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Work performed by one synchronous, document-bounded residency step.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TerrainResidencyStep {
    pub loaded_documents: usize,
    pub loaded_bytes: u64,
    pub pending_documents: usize,
    /// The next document did not fit the step's byte budget.
    pub next_required_bytes: Option<u64>,
}

/// Result of replacing the bundle snapshot and reselecting documents.
#[derive(Debug, PartialEq, Eq)]
pub struct TerrainResidencyRefresh {
    pub reused_documents: usize,
    pub discarded_documents: usize,
    pub excluded: Vec<u64>,
}

/// Serialized-byte accounting for the current selection, excluding rejected IDs.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TerrainResidencyStatus {
    pub resident_documents: usize,
    pub resident_bytes: u64,
    pub pending_documents: usize,
    pub pending_bytes: u64,
    pub budget_bytes: u64,
}

/// Owns decoded terrain from one immutable bundle snapshot. The budget counts
/// serialized document bytes, not decoded heap allocations. Call step on an IO
/// worker when blocking file reads are inappropriate on the frame thread.
#[derive(Clone)]
pub struct BundleTerrainResidency {
    reader: BundleTerrainReader,
    entries: BTreeMap<u64, BundleTerrainEntry>,
    sizes: BTreeMap<u64, u64>,
    resident: BTreeMap<u64, VerifiedBundleTerrain>,
    pending: VecDeque<u64>,
    requested: Vec<u64>,
    budget: u64,
    resident_bytes: u64,
}

impl BundleTerrainResidency {
    pub fn new(reader: BundleTerrainReader, budget: u64) -> Result<Self, String> {
        if budget == 0 {
            return Err("Terrain residency budget must be nonzero".into());
        }
        let entries: BTreeMap<_, _> = reader.entries().map(|entry| (entry.mesh, entry)).collect();
        let sizes = entries
            .values()
            .map(|entry| (entry.mesh, entry.serialized_bytes))
            .collect();
        Ok(Self {
            reader,
            entries,
            sizes,
            resident: BTreeMap::new(),
            pending: VecDeque::new(),
            requested: Vec::new(),
            budget,
            resident_bytes: 0,
        })
    }

    /// Select documents in priority order, admitting those that fit the total
    /// budget. Unknown or duplicate IDs leave the current selection unchanged.
    /// Returns IDs excluded by the budget. Unselected residents are evicted.
    pub fn request(&mut self, ids: &[u64]) -> Result<Vec<u64>, String> {
        let mut seen = BTreeSet::new();
        let mut selected = BTreeSet::new();
        let mut ordered = VecDeque::new();
        let mut excluded = Vec::new();
        let mut bytes = 0u64;
        for &id in ids {
            if !seen.insert(id) {
                return Err("Duplicate terrain residency request".into());
            }
            let size = *self.sizes.get(&id).ok_or("Unknown terrain document")?;
            if size > self.budget - bytes {
                excluded.push(id);
            } else {
                bytes += size;
                selected.insert(id);
                if !self.resident.contains_key(&id) {
                    ordered.push_back(id);
                }
            }
        }
        self.resident.retain(|id, _| selected.contains(id));
        self.resident_bytes = self.resident.keys().map(|id| self.sizes[id]).sum();
        self.pending = ordered;
        self.requested = ids.to_vec();
        Ok(excluded)
    }

    /// Reconsider the last request under a new serialized-byte budget. Shrinking
    /// may evict residents and growing can admit previously excluded documents.
    pub fn set_budget(&mut self, budget: u64) -> Result<Vec<u64>, String> {
        if budget == 0 {
            return Err("Terrain residency budget must be nonzero".into());
        }
        let requested = self.requested.clone();
        let previous_budget = self.budget;
        self.budget = budget;
        match self.request(&requested) {
            Ok(excluded) => Ok(excluded),
            Err(error) => {
                self.budget = previous_budget;
                Err(error)
            }
        }
    }

    /// Load at most the given document and serialized-byte limits. A failed
    /// step installs none of its newly read documents.
    pub fn step(
        &mut self,
        max_documents: usize,
        max_bytes: u64,
    ) -> Result<TerrainResidencyStep, String> {
        self.step_cancellable(max_documents, max_bytes, &|| false)
    }

    /// Check cancellation between documents and bounded read chunks. Decoding
    /// cannot be interrupted. Cancelled steps install no new documents.
    pub fn step_cancellable(
        &mut self,
        max_documents: usize,
        max_bytes: u64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<TerrainResidencyStep, String> {
        if max_documents == 0 || max_bytes == 0 {
            return Err("Terrain residency step limits must be nonzero".into());
        }
        if cancelled() {
            return Err("Terrain residency step cancelled".into());
        }
        let mut staged = Vec::new();
        let mut bytes = 0u64;
        for &id in self.pending.iter().take(max_documents) {
            if cancelled() {
                return Err("Terrain residency step cancelled".into());
            }
            let size = self.sizes[&id];
            if size > max_bytes - bytes {
                break;
            }
            let terrain = self.reader.load_verified_cancellable(id, cancelled)?;
            if cancelled() {
                return Err("Terrain residency step cancelled".into());
            }
            if terrain.entry().serialized_bytes != size {
                return Err("Terrain document size changed".into());
            }
            bytes += size;
            staged.push((id, terrain));
        }
        let loaded_documents = staged.len();
        for (id, terrain) in staged {
            self.pending.pop_front();
            self.resident.insert(id, terrain);
        }
        self.resident_bytes += bytes;
        Ok(TerrainResidencyStep {
            loaded_documents,
            loaded_bytes: bytes,
            pending_documents: self.pending.len(),
            next_required_bytes: self
                .pending
                .front()
                .map(|id| self.sizes[id])
                .filter(|size| *size > max_bytes - bytes),
        })
    }

    pub fn get(&self, id: u64) -> Option<&TerrainAsset> {
        self.resident.get(&id).map(VerifiedBundleTerrain::terrain)
    }

    /// Iterate resident documents in stable mesh-ID order.
    pub fn residents(&self) -> impl ExactSizeIterator<Item = (&u64, &TerrainAsset)> {
        self.resident
            .iter()
            .map(|(id, document)| (id, document.terrain()))
    }

    /// Reuse pending revisions already verified by another residency. Only
    /// identical mesh, fingerprint and serialized size entries are accepted.
    /// The receiving selection and its budget remain unchanged.
    pub fn reuse_from(&mut self, other: &Self) -> usize {
        let mut reused = 0;
        self.pending.retain(|id| {
            let Some(document) = other.resident.get(id) else {
                return true;
            };
            if self.entries.get(id) != Some(&document.entry()) {
                return true;
            }
            self.resident_bytes += self.sizes[id];
            self.resident.insert(*id, document.clone());
            reused += 1;
            false
        });
        reused
    }

    /// Share resident revisions with a matching scene load. A mismatched
    /// snapshot or already staged document leaves the load unchanged.
    pub fn stage_residents(&self, load: &mut BundleSceneLoad) -> Result<usize, String> {
        let documents: Vec<_> = self.resident.values().collect();
        load.stage_verified(&documents)?;
        Ok(documents.len())
    }

    /// Pending mesh IDs and serialized sizes in the requested priority order.
    pub fn pending_documents(&self) -> impl ExactSizeIterator<Item = (u64, u64)> + '_ {
        self.pending.iter().map(|id| (*id, self.sizes[id]))
    }

    pub(crate) fn pending_entries(&self) -> impl ExactSizeIterator<Item = BundleTerrainEntry> + '_ {
        self.pending.iter().map(|id| self.entries[id])
    }

    pub(crate) fn verified(&self, id: u64) -> Option<&VerifiedBundleTerrain> {
        self.resident.get(&id)
    }

    /// Install already verified pending revisions as one atomic operation.
    pub(crate) fn reuse_verified(
        &mut self,
        documents: &[&VerifiedBundleTerrain],
    ) -> Result<usize, String> {
        if documents.is_empty() {
            return Ok(0);
        }
        let pending: BTreeSet<_> = self.pending.iter().copied().collect();
        let mut seen = BTreeSet::new();
        for document in documents {
            let entry = document.entry();
            if !seen.insert(entry.mesh)
                || !pending.contains(&entry.mesh)
                || self.entries.get(&entry.mesh) != Some(&entry)
            {
                return Err("Verified terrain does not match a pending revision".into());
            }
        }
        for document in documents {
            let entry = document.entry();
            self.resident_bytes += entry.serialized_bytes;
            self.resident.insert(entry.mesh, (*document).clone());
        }
        self.pending.retain(|id| !seen.contains(id));
        Ok(seen.len())
    }

    pub fn resident_bytes(&self) -> u64 {
        self.resident_bytes
    }

    /// Estimate decoded field backing storage, excluding meshes and load buffers.
    /// This diagnostic is separate from the serialized admission budget.
    pub fn estimated_field_heap_bytes(&self) -> u64 {
        TerrainAsset::estimated_shared_field_heap_bytes(
            self.residents().map(|(_, terrain)| terrain),
        )
    }

    /// Report selected work without reading any terrain documents.
    pub fn status(&self) -> TerrainResidencyStatus {
        TerrainResidencyStatus {
            resident_documents: self.resident.len(),
            resident_bytes: self.resident_bytes,
            pending_documents: self.pending.len(),
            pending_bytes: self.pending.iter().map(|id| self.sizes[id]).sum(),
            budget_bytes: self.budget,
        }
    }

    /// Switch to a newer bundle snapshot. Unchanged selected revisions stay
    /// resident; changed revisions are queued for loading. Invalid requests
    /// leave the old snapshot untouched.
    pub fn refresh(
        &mut self,
        reader: BundleTerrainReader,
        ids: &[u64],
    ) -> Result<TerrainResidencyRefresh, String> {
        let previous: BTreeMap<_, _> = self
            .reader
            .entries()
            .map(|entry| (entry.mesh, entry))
            .collect();
        let current: BTreeMap<_, _> = reader.entries().map(|entry| (entry.mesh, entry)).collect();
        let mut next = Self::new(reader, self.budget)?;
        let excluded = next.request(ids)?;
        let old_count = self.resident.len();
        let mut reused = 0;
        for id in std::mem::take(&mut next.pending) {
            if previous.get(&id) == current.get(&id) {
                if let Some(terrain) = self.resident.remove(&id) {
                    next.resident_bytes += next.sizes[&id];
                    next.resident.insert(id, terrain);
                    reused += 1;
                    continue;
                }
            }
            next.pending.push_back(id);
        }
        *self = next;
        Ok(TerrainResidencyRefresh {
            reused_documents: reused,
            discarded_documents: old_count - reused,
            excluded,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{scene_io, HeightField, Scene};
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct BundleFixture(PathBuf);

    impl Drop for BundleFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fixture() -> (BundleFixture, BundleTerrainReader, Vec<u64>) {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "gana-terrain-residency-{}-{nonce}",
            std::process::id()
        ));
        let mut scene = Scene::default();
        let mut ids = Vec::new();
        for height in [0., 1.] {
            let field = HeightField::flat(4, 4, 1., height).unwrap();
            let mesh = field.to_mesh().unwrap().content_id();
            scene
                .add_terrain_asset("Ground".into(), TerrainAsset { mesh, field })
                .unwrap();
            ids.push(mesh);
        }
        scene_io::save_bundle(&path, &scene).unwrap();
        let directory = BundleFixture(path);
        let reader = BundleTerrainReader::open(&directory.0).unwrap();
        (directory, reader, ids)
    }

    #[test]
    fn resident_revisions_stage_without_rereading_and_reject_stale_snapshots() {
        let (directory, reader, ids) = fixture();
        let original = scene_io::load_bundle(&directory.0).unwrap();
        let verify = BundleTerrainReader::open(&directory.0).unwrap();
        let first = verify.load_verified_cancellable(ids[0], &|| false).unwrap();
        let second = verify.load_verified_cancellable(ids[1], &|| false).unwrap();
        let mut priority = BundleSceneLoad::open(&directory.0).unwrap();
        priority.prioritize(&[ids[1]]).unwrap();
        assert_eq!(priority.step(1, u64::MAX).unwrap().remaining, 1);
        assert!(priority.stage_verified(&[&second]).is_err());
        priority.stage_verified(&[&first]).unwrap();
        assert_eq!(priority.finish().unwrap(), original);
        let mut residency = BundleTerrainResidency::new(reader, u64::MAX).unwrap();
        residency.request(&ids).unwrap();
        residency.step(2, u64::MAX).unwrap();
        let mut load = BundleSceneLoad::open(&directory.0).unwrap();
        assert!(load.prioritize(&[ids[1], ids[1]]).is_err());
        load.prioritize(&[ids[1]]).unwrap();
        assert_eq!(residency.stage_residents(&mut load).unwrap(), 2);
        assert!(residency.stage_residents(&mut load).is_err());
        assert_eq!(load.step(1, u64::MAX).unwrap().documents_read, 0);
        let staged = load.finish().unwrap();
        assert_eq!(staged, original);
        assert!(staged
            .terrain(ids[0])
            .unwrap()
            .shares_storage(&residency.get(ids[0]).unwrap().field));

        let mut edited = original;
        let terrain = edited
            .terrains
            .iter_mut()
            .find(|t| t.mesh == ids[1])
            .unwrap();
        terrain.field.paint([1., 1.], 2., 1., 1).unwrap();
        let mesh = terrain.field.to_mesh().unwrap();
        terrain.mesh = mesh.content_id();
        edited
            .add_asset(gana_core::MeshAsset::new("Ground".into(), mesh).unwrap())
            .unwrap();
        scene_io::update_bundle(&directory.0, &edited).unwrap();
        let mut changed = BundleSceneLoad::open(&directory.0).unwrap();
        assert!(residency.stage_residents(&mut changed).is_err());
        let step = changed.step(2, u64::MAX).unwrap();
        assert_eq!(step.documents_read, 2);
        assert_eq!(step.remaining, 1);
        assert_eq!(changed.step(1, u64::MAX).unwrap().remaining, 0);
        assert_eq!(changed.finish().unwrap(), edited);
    }

    #[test]
    fn residency_admits_in_priority_order_and_evicts() {
        let (_directory, reader, ids) = fixture();
        let sizes: BTreeMap<_, _> = reader
            .entries()
            .map(|e| (e.mesh, e.serialized_bytes))
            .collect();
        let mut residency =
            BundleTerrainResidency::new(reader, sizes[&ids[0]].max(sizes[&ids[1]])).unwrap();
        assert_eq!(residency.request(&ids).unwrap(), vec![ids[1]]);
        let blocked = residency.step(1, sizes[&ids[0]] - 1).unwrap();
        assert_eq!(blocked.next_required_bytes, Some(sizes[&ids[0]]));
        assert!(residency.get(ids[0]).is_none());
        let loaded = residency.step(1, u64::MAX).unwrap();
        assert_eq!(loaded.loaded_documents, 1);
        assert!(residency.estimated_field_heap_bytes() >= 4 * 4 * 4);
        assert_eq!(residency.resident_bytes(), sizes[&ids[0]]);
        assert_eq!(residency.request(&[ids[1]]).unwrap(), Vec::<u64>::new());
        assert!(residency.get(ids[0]).is_none());
        assert_eq!(residency.estimated_field_heap_bytes(), 0);
        assert_eq!(residency.resident_bytes(), 0);
        residency.step(1, u64::MAX).unwrap();
        assert!(residency.get(ids[1]).is_some());
        assert!(residency.request(&[ids[1], ids[1]]).is_err());
        assert!(residency.get(ids[1]).is_some());
    }

    #[test]
    fn verified_reuse_is_atomic_and_respects_selected_documents() {
        let (_directory, reader, ids) = fixture();
        let mut source = BundleTerrainResidency::new(reader.clone(), u64::MAX).unwrap();
        source.request(&ids).unwrap();
        source.step(2, u64::MAX).unwrap();
        let first = source.verified(ids[0]).unwrap();
        let second = source.verified(ids[1]).unwrap();
        let mut target = BundleTerrainResidency::new(reader, u64::MAX).unwrap();
        target.request(&[ids[0]]).unwrap();
        assert!(target.reuse_verified(&[first, first]).is_err());
        assert!(target.reuse_verified(&[first, second]).is_err());
        assert_eq!(target.status().resident_documents, 0);
        assert_eq!(target.reuse_verified(&[first]).unwrap(), 1);
        assert!(target.reuse_verified(&[first]).is_err());
        assert!(target
            .get(ids[0])
            .unwrap()
            .field
            .shares_storage(&source.get(ids[0]).unwrap().field));
        assert_eq!(target.status().pending_documents, 0);
    }

    #[test]
    fn failed_step_does_not_install_partial_documents() {
        let (directory, reader, ids) = fixture();
        let missing = reader.entries().find(|entry| entry.mesh == ids[1]).unwrap();
        let path = directory.0.join(format!(
            "terrain-{}-{}.gana-terrain",
            missing.mesh, missing.fingerprint
        ));
        std::fs::remove_file(path).unwrap();
        let mut residency = BundleTerrainResidency::new(reader, u64::MAX).unwrap();
        residency.request(&ids).unwrap();
        assert!(residency.step(2, u64::MAX).is_err());
        assert_eq!(residency.resident_bytes(), 0);
        assert!(residency.get(ids[0]).is_none());
        assert!(residency.get(ids[1]).is_none());
    }

    #[test]
    fn cancelled_step_does_not_install_staged_documents() {
        let (_directory, reader, ids) = fixture();
        let mut residency = BundleTerrainResidency::new(reader, u64::MAX).unwrap();
        residency.request(&ids).unwrap();
        let checks = std::cell::Cell::new(0);
        let result = residency.step_cancellable(2, u64::MAX, &|| {
            checks.set(checks.get() + 1);
            checks.get() >= 6
        });
        assert!(result.is_err());
        assert_eq!(residency.residents().len(), 0);
        assert_eq!(residency.step(2, u64::MAX).unwrap().loaded_documents, 2);
        assert_eq!(residency.residents().len(), 2);
    }

    #[test]
    fn cancellation_reaches_document_reads() {
        let (_directory, reader, ids) = fixture();
        let mut residency = BundleTerrainResidency::new(reader, u64::MAX).unwrap();
        residency.request(&ids).unwrap();
        let checks = std::cell::Cell::new(0);
        let error = residency
            .step_cancellable(2, u64::MAX, &|| {
                checks.set(checks.get() + 1);
                checks.get() >= 3
            })
            .unwrap_err();
        assert_eq!(error, "Terrain document read cancelled");
        assert_eq!(residency.resident_bytes(), 0);
        assert_eq!(residency.step(2, u64::MAX).unwrap().loaded_documents, 2);
    }

    #[test]
    fn status_accounts_for_admitted_and_loaded_documents() {
        let (_directory, reader, ids) = fixture();
        let sizes: BTreeMap<_, _> = reader
            .entries()
            .map(|entry| (entry.mesh, entry.serialized_bytes))
            .collect();
        let budget = sizes[&ids[0]] + sizes[&ids[1]];
        let mut residency = BundleTerrainResidency::new(reader, budget).unwrap();
        residency.request(&ids).unwrap();
        assert_eq!(
            residency.pending_documents().collect::<Vec<_>>(),
            vec![(ids[0], sizes[&ids[0]]), (ids[1], sizes[&ids[1]])]
        );
        assert_eq!(
            residency.status(),
            TerrainResidencyStatus {
                resident_documents: 0,
                resident_bytes: 0,
                pending_documents: 2,
                pending_bytes: budget,
                budget_bytes: budget,
            }
        );
        residency.step(1, u64::MAX).unwrap();
        assert_eq!(
            residency.pending_documents().collect::<Vec<_>>(),
            vec![(ids[1], sizes[&ids[1]])]
        );
        let status = residency.status();
        assert_eq!(status.resident_documents, 1);
        assert_eq!(status.resident_bytes, sizes[&ids[0]]);
        assert_eq!(status.pending_documents, 1);
        assert_eq!(status.pending_bytes, sizes[&ids[1]]);
        residency.request(&[]).unwrap();
        let status = residency.status();
        assert_eq!(status.resident_bytes + status.pending_bytes, 0);
    }

    #[test]
    fn budget_changes_reconsider_original_priority_without_losing_state_on_error() {
        let (_directory, reader, ids) = fixture();
        let sizes: BTreeMap<_, _> = reader
            .entries()
            .map(|entry| (entry.mesh, entry.serialized_bytes))
            .collect();
        let total = sizes[&ids[0]] + sizes[&ids[1]];
        let mut residency = BundleTerrainResidency::new(reader, total).unwrap();
        residency.request(&ids).unwrap();
        residency.step(2, u64::MAX).unwrap();
        assert!(residency.set_budget(0).is_err());
        assert_eq!(residency.status().resident_documents, 2);
        assert_eq!(residency.set_budget(sizes[&ids[0]]).unwrap(), vec![ids[1]]);
        assert!(residency.get(ids[0]).is_some());
        assert!(residency.get(ids[1]).is_none());
        assert!(residency.set_budget(total).unwrap().is_empty());
        assert_eq!(residency.status().pending_documents, 1);
        residency.step(1, u64::MAX).unwrap();
        assert_eq!(residency.status().resident_bytes, total);
    }

    #[test]
    fn refresh_reuses_unchanged_revisions_and_loads_replaced_documents() {
        let (directory, reader, ids) = fixture();
        let mut residency = BundleTerrainResidency::new(reader, u64::MAX).unwrap();
        residency.request(&ids).unwrap();
        residency.step(2, u64::MAX).unwrap();
        let unchanged = residency.get(ids[0]).unwrap().field.clone();
        let old_changed = residency.get(ids[1]).unwrap().field.clone();

        let mut scene = scene_io::load_bundle(&directory.0).unwrap();
        let mesh = {
            let terrain = scene
                .terrains
                .iter_mut()
                .find(|t| t.mesh == ids[1])
                .unwrap();
            terrain.field.paint([1., 1.], 2., 1., 1).unwrap();
            let mesh = terrain.field.to_mesh().unwrap();
            terrain.mesh = mesh.content_id();
            mesh
        };
        let replacement = scene
            .add_asset(gana_core::MeshAsset::new("Ground".into(), mesh).unwrap())
            .unwrap();
        let selected = [ids[0], replacement];
        scene_io::update_bundle(&directory.0, &scene).unwrap();
        let reader = BundleTerrainReader::open(&directory.0).unwrap();
        let result = residency.refresh(reader, &selected).unwrap();
        assert_eq!(result.reused_documents, 1);
        assert_eq!(result.discarded_documents, 1);
        assert!(residency
            .get(ids[0])
            .unwrap()
            .field
            .shares_storage(&unchanged));
        assert!(residency.get(replacement).is_none());
        residency.step(1, u64::MAX).unwrap();
        assert_ne!(residency.get(replacement).unwrap().field, old_changed);

        let reader = BundleTerrainReader::open(&directory.0).unwrap();
        assert!(residency.refresh(reader, &[ids[0], ids[0]]).is_err());
        assert_eq!(residency.residents().len(), 2);
    }
}
