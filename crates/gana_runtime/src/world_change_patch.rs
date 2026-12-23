use super::{TransformOverride, WorldChanges, MAX_CHANGES};
use crate::{WorldBundle, WorldCellStore};
use gana_core::{CellCoord, WorldCellCatalog};
use std::collections::{BTreeMap, BTreeSet};

type Key = (CellCoord, u64);

/// A reversible set of changes with expected prior values.
/// Applying a patch rejects concurrent edits to the same objects.
#[derive(Clone, Default)]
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

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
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
        let mut next = self.clone();
        let mut cells = BTreeSet::new();
        for (&(cell, id), (before, after)) in &patch.entries {
            let current = self.transforms.get(&cell).and_then(|m| m.get(&id));
            if current != before.as_ref() {
                return Err(format!("Conflicting world patch for object {id}"));
            }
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
            cells.insert(cell);
        }
        if next.transforms.values().map(BTreeMap::len).sum::<usize>() > MAX_CHANGES {
            return Err("World change limit reached".into());
        }
        next.encode()?;
        for cell in cells {
            let mut base = store.load(cell)?;
            next.apply_to_cell(catalog, cell, &mut base)?;
        }
        *self = next;
        Ok(())
    }
}
