use super::{TransformOverride, WorldChanges};
use crate::WorldBundle;
use gana_core::{CellCoord, Transform};
use std::collections::VecDeque;

const MAX_HISTORY_ITEMS: usize = 100_000;

#[derive(Clone)]
struct Item {
    object: u64,
    before: Option<TransformOverride>,
    after: Option<TransformOverride>,
}

#[derive(Clone)]
struct Edit {
    cell: CellCoord,
    items: Vec<Item>,
}

/// Bounded undo and redo for persistent world transform edits.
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
                    object,
                    before,
                    after,
                })
            })
            .collect();
        if items.is_empty() {
            return Ok(());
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
        self.undo.push_back(Edit { cell, items });
        Ok(())
    }

    fn apply(
        changes: &mut WorldChanges,
        bundle: &WorldBundle,
        edit: &Edit,
        reverse: bool,
    ) -> Result<(), String> {
        for item in &edit.items {
            let expected = if reverse { &item.after } else { &item.before };
            if Self::get(changes, edit.cell, item.object) != *expected {
                return Err("World change history conflicts with current edits".into());
            }
        }
        let mut base = bundle.store.load(edit.cell)?;
        for item in &edit.items {
            let replacement = if reverse { &item.before } else { &item.after };
            Self::put(changes, edit.cell, item.object, replacement.clone());
        }
        if let Err(error) = changes.apply_to_cell(&bundle.catalog, edit.cell, &mut base) {
            for item in &edit.items {
                let original = if reverse { &item.after } else { &item.before };
                Self::put(changes, edit.cell, item.object, original.clone());
            }
            return Err(error);
        }
        Ok(())
    }

    pub fn undo(
        &mut self,
        changes: &mut WorldChanges,
        bundle: &WorldBundle,
    ) -> Result<bool, String> {
        let Some(edit) = self.undo.back() else {
            return Ok(false);
        };
        Self::apply(changes, bundle, edit, true)?;
        self.redo.push(self.undo.pop_back().unwrap());
        Ok(true)
    }

    pub fn redo(
        &mut self,
        changes: &mut WorldChanges,
        bundle: &WorldBundle,
    ) -> Result<bool, String> {
        let Some(edit) = self.redo.last() else {
            return Ok(false);
        };
        Self::apply(changes, bundle, edit, false)?;
        self.undo.push_back(self.redo.pop().unwrap());
        Ok(true)
    }
}
