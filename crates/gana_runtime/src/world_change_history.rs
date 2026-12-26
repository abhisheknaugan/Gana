use super::{TransformOverride, WorldChanges};
use crate::{WorldBundle, WorldCellStore};
use gana_core::{CellCoord, Transform, WorldCellCatalog};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const MAX_HISTORY_ITEMS: usize = 100_000;

#[derive(Clone)]
struct Item {
    cell: CellCoord,
    object: u64,
    before: Option<TransformOverride>,
    after: Option<TransformOverride>,
}

#[derive(Clone)]
struct Edit {
    items: Vec<Item>,
}

/// Bounded undo and redo for persistent world transform edits.
#[derive(Clone)]
pub struct WorldChangeHistory {
    capacity: usize,
    undo: VecDeque<Edit>,
    redo: Vec<Edit>,
}

impl WorldChangeHistory {
    pub fn new(capacity: usize) -> Result<Self, String> {
        if !(1..=4096).contains(&capacity) {
            return Err("Invalid world change history capacity".into());
        }
        Ok(Self {
            capacity,
            undo: VecDeque::new(),
            redo: Vec::new(),
        })
    }

    fn get(changes: &WorldChanges, cell: CellCoord, object: u64) -> Option<TransformOverride> {
        changes.transforms.get(&cell)?.get(&object).cloned()
    }

    fn put(
        changes: &mut WorldChanges,
        cell: CellCoord,
        object: u64,
        value: Option<TransformOverride>,
    ) {
        if let Some(value) = value {
            changes
                .transforms
                .entry(cell)
                .or_default()
                .insert(object, value);
        } else {
            changes.remove(cell, object);
        }
    }

    /// Number of undoable and redoable groups.
    pub fn depths(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    pub fn set_transform(
        &mut self,
        changes: &mut WorldChanges,
        bundle: &WorldBundle,
        cell: CellCoord,
        object: u64,
        transform: Transform,
    ) -> Result<(), String> {
        self.set_transforms(changes, bundle, cell, &[(object, transform)])
    }

    /// Record a group of transforms as one undoable edit.
    pub fn set_transforms(
        &mut self,
        changes: &mut WorldChanges,
        bundle: &WorldBundle,
        cell: CellCoord,
        updates: &[(u64, Transform)],
    ) -> Result<(), String> {
        if updates.len() > MAX_HISTORY_ITEMS {
            return Err("World edit exceeds the history item limit".into());
        }
        let base = bundle.store.load(cell)?;
        let before: Vec<_> = updates
            .iter()
            .map(|(id, _)| (*id, Self::get(changes, cell, *id)))
            .collect();
        changes.set_transforms(&bundle.catalog, cell, &base, updates)?;
        let items: Vec<_> = before
            .into_iter()
            .filter_map(|(object, before)| {
                let after = Self::get(changes, cell, object);
                (before != after).then_some(Item {
                    cell,
                    object,
                    before,
                    after,
                })
            })
            .collect();
        self.record(items);
        Ok(())
    }

    /// Restore source transforms across cells as one undoable edit.
    pub fn clear_world_transforms(
        &mut self,
        changes: &mut WorldChanges,
        bundle: &WorldBundle,
        objects: &[(CellCoord, u64)],
    ) -> Result<(), String> {
        self.clear_world_transforms_in(changes, &bundle.store, &bundle.catalog, objects)
    }

    pub(crate) fn clear_world_transforms_in(
        &mut self,
        changes: &mut WorldChanges,
        store: &WorldCellStore,
        catalog: &WorldCellCatalog,
        objects: &[(CellCoord, u64)],
    ) -> Result<(), String> {
        if objects.len() > MAX_HISTORY_ITEMS {
            return Err("World edit exceeds the history item limit".into());
        }
        let mut seen = BTreeSet::new();
        let mut bases = BTreeMap::new();
        let mut updates = Vec::with_capacity(objects.len());
        for &(cell, object) in objects {
            if !seen.insert((cell, object)) {
                return Err("Duplicate world transform edit".into());
            }
            if let std::collections::btree_map::Entry::Vacant(entry) = bases.entry(cell) {
                entry.insert(store.load(cell)?);
            }
            let source = bases[&cell]
                .objects
                .iter()
                .find(|o| o.id == object)
                .ok_or("World change references a missing object")?;
            updates.push((cell, object, source.transform.clone()));
        }
        self.set_world_transforms_in(changes, store, catalog, &updates)
    }

    /// Apply transforms across cells as one atomic, undoable operation.
    pub fn set_world_transforms(
        &mut self,
        changes: &mut WorldChanges,
        bundle: &WorldBundle,
        updates: &[(CellCoord, u64, Transform)],
    ) -> Result<(), String> {
        self.set_world_transforms_in(changes, &bundle.store, &bundle.catalog, updates)
    }

    pub(crate) fn set_world_transforms_in(
        &mut self,
        changes: &mut WorldChanges,
        store: &WorldCellStore,
        catalog: &WorldCellCatalog,
        updates: &[(CellCoord, u64, Transform)],
    ) -> Result<(), String> {
        if updates.len() > MAX_HISTORY_ITEMS {
            return Err("World edit exceeds the history item limit".into());
        }
        let mut groups: BTreeMap<CellCoord, Vec<(u64, Transform)>> = BTreeMap::new();
        for (cell, object, transform) in updates {
            groups
                .entry(*cell)
                .or_default()
                .push((*object, transform.clone()));
        }
        let mut staged = changes.clone();
        let mut items = Vec::new();
        for (cell, group) in groups {
            let base = store.load(cell)?;
            staged.set_transforms(catalog, cell, &base, &group)?;
            for (object, _) in group {
                let before = Self::get(changes, cell, object);
                let after = Self::get(&staged, cell, object);
                if before != after {
                    items.push(Item {
                        cell,
                        object,
                        before,
                        after,
                    });
                }
            }
        }
        *changes = staged;
        self.record(items);
        Ok(())
    }

    fn record(&mut self, items: Vec<Item>) {
        if items.is_empty() {
            return;
        }
        self.redo.clear();
        let mut item_count: usize = self.undo.iter().map(|edit| edit.items.len()).sum();
        while self.undo.len() >= self.capacity || item_count + items.len() > MAX_HISTORY_ITEMS {
            if let Some(oldest) = self.undo.pop_front() {
                item_count -= oldest.items.len();
            } else {
                break;
            }
        }
        self.undo.push_back(Edit { items });
    }

    fn apply(
        changes: &mut WorldChanges,
        store: &WorldCellStore,
        catalog: &WorldCellCatalog,
        edit: &Edit,
        reverse: bool,
    ) -> Result<(), String> {
        let mut cells = BTreeSet::new();
        for item in &edit.items {
            let expected = if reverse { &item.after } else { &item.before };
            if Self::get(changes, item.cell, item.object) != *expected {
                return Err("World change history conflicts with current edits".into());
            }
            cells.insert(item.cell);
        }
        for item in &edit.items {
            let replacement = if reverse { &item.before } else { &item.after };
            Self::put(changes, item.cell, item.object, replacement.clone());
        }
        for cell in cells {
            let validation = store
                .load(cell)
                .and_then(|mut base| changes.apply_to_cell(catalog, cell, &mut base));
            if let Err(error) = validation {
                for item in &edit.items {
                    let original = if reverse { &item.after } else { &item.before };
                    Self::put(changes, item.cell, item.object, original.clone());
                }
                return Err(error);
            }
        }
        Ok(())
    }

    pub(crate) fn undo_in(
        &mut self,
        changes: &mut WorldChanges,
        store: &WorldCellStore,
        catalog: &WorldCellCatalog,
    ) -> Result<bool, String> {
        let Some(edit) = self.undo.back() else {
            return Ok(false);
        };
        Self::apply(changes, store, catalog, edit, true)?;
        self.redo.push(self.undo.pop_back().unwrap());
        Ok(true)
    }

    pub(crate) fn redo_in(
        &mut self,
        changes: &mut WorldChanges,
        store: &WorldCellStore,
        catalog: &WorldCellCatalog,
    ) -> Result<bool, String> {
        let Some(edit) = self.redo.last() else {
            return Ok(false);
        };
        Self::apply(changes, store, catalog, edit, false)?;
        self.undo.push_back(self.redo.pop().unwrap());
        Ok(true)
    }

    pub fn undo(
        &mut self,
        changes: &mut WorldChanges,
        bundle: &WorldBundle,
    ) -> Result<bool, String> {
        self.undo_in(changes, &bundle.store, &bundle.catalog)
    }

    pub fn redo(
        &mut self,
        changes: &mut WorldChanges,
        bundle: &WorldBundle,
    ) -> Result<bool, String> {
        self.redo_in(changes, &bundle.store, &bundle.catalog)
    }
}
