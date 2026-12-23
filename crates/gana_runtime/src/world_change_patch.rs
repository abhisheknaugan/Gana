use super::{TransformOverride, WorldChanges, HEADER, MAX_BYTES, MAX_CHANGES};
use crate::{WorldBundle, WorldCellStore};
use gana_core::{scene_io, CellCoord, WorldCellCatalog};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::Path,
};

type Key = (CellCoord, u64);
const PATCH_HEADER: &str = "gana-world-patch 1";
const AFTER_MARKER: &str = "--- after ---";
const MAX_PATCH_BYTES: usize = 2 * MAX_BYTES + 128;

/// A reversible set of changes with expected prior values.
/// Applying a patch rejects concurrent edits to the same objects.
#[derive(Clone, Default, PartialEq)]
pub struct WorldChangePatch {
    entries: BTreeMap<Key, (Option<TransformOverride>, Option<TransformOverride>)>,
}

impl WorldChangePatch {
    pub fn between(before: &WorldChanges, after: &WorldChanges) -> Self {
        let mut entries = BTreeMap::new();
        for cell in before.differing_cells(after) {
            let old = before.transforms.get(&cell);
            let new = after.transforms.get(&cell);
            let ids: BTreeSet<_> = old
                .into_iter()
                .flat_map(|m| m.keys())
                .chain(new.into_iter().flat_map(|m| m.keys()))
                .copied()
                .collect();
            for id in ids {
                let a = old.and_then(|m| m.get(&id));
                let b = new.and_then(|m| m.get(&id));
                if a != b {
                    entries.insert((cell, id), (a.cloned(), b.cloned()));
                }
            }
        }
        Self { entries }
    }

    /// Encode expected and replacement overrides as two bounded change documents.
    pub fn encode(&self) -> Result<String, String> {
        let mut before = WorldChanges::default();
        let mut after = WorldChanges::default();
        for (&(cell, id), (old, new)) in &self.entries {
            if let Some(value) = old {
                before
                    .transforms
                    .entry(cell)
                    .or_default()
                    .insert(id, value.clone());
            }
            if let Some(value) = new {
                after
                    .transforms
                    .entry(cell)
                    .or_default()
                    .insert(id, value.clone());
            }
        }
        if before.transforms.values().map(BTreeMap::len).sum::<usize>() > MAX_CHANGES
            || after.transforms.values().map(BTreeMap::len).sum::<usize>() > MAX_CHANGES
        {
            return Err("World patch exceeds the change limit".into());
        }
        let text = format!(
            "{PATCH_HEADER}\n{}{AFTER_MARKER}\n{}",
            before.encode()?,
            after.encode()?
        );
        if text.len() > MAX_PATCH_BYTES {
            return Err("World patch is too large".into());
        }
        Ok(text)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_PATCH_BYTES {
            return Err("World patch is too large".into());
        }
        let normalized = text.replace("\r\n", "\n");
        let body = normalized
            .strip_prefix(&format!("{PATCH_HEADER}\n"))
            .ok_or("Unsupported world patch")?;
        let (before, after) = body
            .split_once(&format!("{AFTER_MARKER}\n"))
            .ok_or("Missing world patch replacement section")?;
        let header = format!("{HEADER}\n");
        if !before.starts_with(&header) || !after.starts_with(&header) {
            return Err("Unsupported world patch change document".into());
        }
        let before = WorldChanges::decode(before)?;
        let after = WorldChanges::decode(after)?;
        let patch = Self::between(&before, &after);
        let expected_count: usize = before.transforms.values().map(BTreeMap::len).sum::<usize>()
            + after.transforms.values().map(BTreeMap::len).sum::<usize>();
        let represented_count: usize = patch
            .entries
            .values()
            .map(|(a, b)| usize::from(a.is_some()) + usize::from(b.is_some()))
            .sum();
        if expected_count != represented_count {
            return Err("World patch contains unchanged entries".into());
        }
        Ok(patch)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        scene_io::save_text(path, &self.encode()?)
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut text = String::new();
        file.take(MAX_PATCH_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        Self::decode(&text)
    }

    /// List objects whose current override differs from this patch's expected value.
    pub fn conflicts_with(&self, changes: &WorldChanges) -> Vec<(CellCoord, u64)> {
        self.entries
            .iter()
            .filter_map(|(&(cell, id), (expected, _))| {
                let current = changes.transforms.get(&cell).and_then(|m| m.get(&id));
                (current != expected.as_ref()).then_some((cell, id))
            })
            .collect()
    }

    /// Cells touched by this patch, in deterministic order.
    pub fn affected_cells(&self) -> BTreeSet<CellCoord> {
        self.entries.keys().map(|(cell, _)| *cell).collect()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Compose two sequential patches, rejecting incompatible intermediate values.
    pub fn then(&self, next: &Self) -> Result<Self, String> {
        let mut result = self.clone();
        for (&key, (before, after)) in &next.entries {
            if let Some((_, intermediate)) = result.entries.get(&key) {
                if intermediate != before {
                    return Err(format!("Incompatible world patches for object {}", key.1));
                }
            }
            let original = result
                .entries
                .get(&key)
                .map_or_else(|| before.clone(), |(original, _)| original.clone());
            if &original == after {
                result.entries.remove(&key);
            } else {
                result.entries.insert(key, (original, after.clone()));
            }
        }
        result.encode()?;
        Ok(result)
    }

    pub fn inverse(&self) -> Self {
        Self {
            entries: self
                .entries
                .iter()
                .map(|(&key, (before, after))| (key, (after.clone(), before.clone())))
                .collect(),
        }
    }
}

impl WorldChanges {
    /// Apply a patch atomically after checking its expected values and affected cells.
    pub fn apply_patch(
        &mut self,
        patch: &WorldChangePatch,
        bundle: &WorldBundle,
    ) -> Result<(), String> {
        self.apply_patch_in(patch, &bundle.store, &bundle.catalog)
    }

    pub(crate) fn apply_patch_in(
        &mut self,
        patch: &WorldChangePatch,
        store: &WorldCellStore,
        catalog: &WorldCellCatalog,
    ) -> Result<(), String> {
        let next = self.stage_patch(patch)?;
        let cells = patch.affected_cells();
        for cell in cells {
            let mut base = store.load(cell)?;
            next.apply_to_cell(catalog, cell, &mut base)?;
        }
        *self = next;
        Ok(())
    }
    pub(crate) fn stage_patch(&self, patch: &WorldChangePatch) -> Result<Self, String> {
        if let Some((_, id)) = patch.conflicts_with(self).first() {
            return Err(format!("Conflicting world patch for object {id}"));
        }
        let mut next = self.clone();
        for (&(cell, id), (_, after)) in &patch.entries {
            match after {
                Some(value) => {
                    next.transforms
                        .entry(cell)
                        .or_default()
                        .insert(id, value.clone());
                }
                None => {
                    next.remove(cell, id);
                }
            }
        }
        if next.transforms.values().map(BTreeMap::len).sum::<usize>() > MAX_CHANGES {
            return Err("World change limit reached".into());
        }
        next.encode()?;
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequential_patches_compose_and_cancel() {
        let a = WorldChanges::default();
        let b = WorldChanges::decode("gana-world-changes 2\ntransform 0 0 1 1 2 1 0 0 0 1 1 1\n")
            .unwrap();
        let c = WorldChanges::decode("gana-world-changes 2\ntransform 0 0 1 1 3 1 0 0 0 1 1 1\ntransform 1 0 2 11 2 1 0 0 0 1 1 1\n").unwrap();
        let ab = WorldChangePatch::between(&a, &b);
        let bc = WorldChangePatch::between(&b, &c);
        let ac = WorldChangePatch::between(&a, &c);
        assert_eq!(
            ab.then(&bc).unwrap().encode().unwrap(),
            ac.encode().unwrap()
        );
        assert!(ab.then(&ab.inverse()).unwrap().is_empty());
        assert!(ab.then(&ac).is_err());
        let independent = WorldChangePatch::between(
            &a,
            &WorldChanges::decode("gana-world-changes 2\ntransform 1 0 2 11 2 1 0 0 0 1 1 1\n")
                .unwrap(),
        );
        assert_eq!(ab.then(&independent).unwrap().len(), 2);
        assert!(ab.conflicts_with(&a).is_empty());
        assert_eq!(ab.conflicts_with(&b), [(CellCoord { x: 0, z: 0 }, 1)]);
        assert_eq!(ac.affected_cells().len(), 2);
    }

    #[test]
    fn patch_documents_round_trip_and_reject_ambiguous_input() {
        let before =
            WorldChanges::decode("gana-world-changes 2\ntransform 0 0 1 1 2 1 0 0 0 1 1 1\n")
                .unwrap();
        let after =
            WorldChanges::decode("gana-world-changes 2\ntransform 0 0 2 2 3 2 0 0 0 1 1 1\n")
                .unwrap();
        let patch = WorldChangePatch::between(&before, &after);
        let encoded = patch.encode().unwrap();
        let decoded = WorldChangePatch::decode(&encoded.replace('\n', "\r\n")).unwrap();
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded.encode().unwrap(), encoded);
        assert_eq!(decoded.inverse().inverse().encode().unwrap(), encoded);
        assert!(WorldChangePatch::decode("gana-world-patch 2\n").is_err());
        assert!(WorldChangePatch::decode(&encoded.replace(AFTER_MARKER, "missing")).is_err());
        let unchanged = format!(
            "{PATCH_HEADER}\n{}{AFTER_MARKER}\n{}",
            before.encode().unwrap(),
            before.encode().unwrap()
        );
        assert!(WorldChangePatch::decode(&unchanged).is_err());
        let duplicate = encoded.replace(
            "transform 0 0 1",
            "transform 0 0 1 1 2 1 0 0 0 1 1 1\ntransform 0 0 1",
        );
        assert!(WorldChangePatch::decode(&duplicate).is_err());
        assert!(WorldChangePatch::decode(&"x".repeat(MAX_PATCH_BYTES + 1)).is_err());
    }
}
