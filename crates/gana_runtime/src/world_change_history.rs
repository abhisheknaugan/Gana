use super::{TransformOverride, WorldChanges};
use crate::WorldBundle;
use gana_core::{CellCoord, Transform};
use std::collections::VecDeque;

#[derive(Clone)]
struct Edit {
    cell: CellCoord,
    object: u64,
    before: Option<TransformOverride>,
    after: Option<TransformOverride>,
}

/// Bounded undo and redo for individual persistent world transform edits.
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

    /// Record an edit against the current source cell.
    pub fn set_transform(
        &mut self,
        changes: &mut WorldChanges,
        bundle: &WorldBundle,
        cell: CellCoord,
        object: u64,
        transform: Transform,
    ) -> Result<(), String> {
        let base = bundle.store.load(cell)?;
        let before = Self::get(changes, cell, object);
        changes.set_transform(&bundle.catalog, cell, &base, object, transform)?;
        let after = Self::get(changes, cell, object);
        if before == after {
            return Ok(());
        }
        if self.undo.len() == self.capacity {
            self.undo.pop_front();
        }
        self.undo.push_back(Edit {
            cell,
            object,
            before,
            after,
        });
        self.redo.clear();
        Ok(())
    }

    fn apply(
        changes: &mut WorldChanges,
        bundle: &WorldBundle,
        edit: &Edit,
        reverse: bool,
    ) -> Result<(), String> {
        let (expected, replacement) = if reverse {
            (&edit.after, &edit.before)
        } else {
            (&edit.before, &edit.after)
        };
        if Self::get(changes, edit.cell, edit.object) != *expected {
            return Err("World change history conflicts with current edits".into());
        }
        let base = bundle.store.load(edit.cell)?;
        Self::put(changes, edit.cell, edit.object, replacement.clone());
        let mut candidate = base;
        if let Err(error) = changes.apply_to_cell(&bundle.catalog, edit.cell, &mut candidate) {
            Self::put(changes, edit.cell, edit.object, expected.clone());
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
