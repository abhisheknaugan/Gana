use crate::{WorldBundle, WorldCellStore, WorldChangeLayers, WorldLayerEdit};
use gana_core::WorldCellCatalog;
use std::collections::VecDeque;

#[derive(Clone)]
struct Entry {
    before: WorldChangeLayers,
    after: WorldChangeLayers,
    bytes: usize,
}

/// Bounded undo and redo for layer metadata and resolved overrides.
/// The byte budget measures serialized documents, not actual heap allocation.
#[derive(Clone)]
pub struct WorldLayerHistory {
    capacity: usize,
    budget: usize,
    bytes: usize,
    undo: VecDeque<Entry>,
    redo: Vec<Entry>,
}

impl WorldLayerHistory {
    pub fn new(capacity: usize, serialized_byte_budget: usize) -> Result<Self, String> {
        if !(1..=256).contains(&capacity) || serialized_byte_budget == 0 {
            return Err("Invalid world layer history limits".into());
        }
        Ok(Self {
            capacity,
            budget: serialized_byte_budget,
            bytes: 0,
            undo: VecDeque::new(),
            redo: Vec::new(),
        })
    }

    pub fn depths(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.bytes = 0;
    }

    /// Apply a batch as one history entry. Oversized entries leave the stack unchanged.
    pub fn apply(
        &mut self,
        layers: &mut WorldChangeLayers,
        edits: &[WorldLayerEdit],
        bundle: &WorldBundle,
    ) -> Result<(), String> {
        self.apply_in(layers, edits, &bundle.store, &bundle.catalog)
    }

    pub(crate) fn apply_in(
        &mut self,
        layers: &mut WorldChangeLayers,
        edits: &[WorldLayerEdit],
        store: &WorldCellStore,
        catalog: &WorldCellCatalog,
    ) -> Result<(), String> {
        let mut next = layers.clone();
        next.apply_edits_in(edits, store, catalog, |_, _| Ok(()))?;
        self.record_transition(layers, &next)?;
        *layers = next;
        Ok(())
    }

    pub(crate) fn record_transition(
        &mut self,
        layers: &WorldChangeLayers,
        next: &WorldChangeLayers,
    ) -> Result<(), String> {
        if next == layers {
            return Ok(());
        }
        let bytes = layers
            .encode()?
            .len()
            .checked_add(next.encode()?.len())
            .ok_or("World layer history size overflow")?;
        if bytes > self.budget {
            return Err("World layer edit exceeds history budget".into());
        }
        for entry in self.redo.drain(..) {
            self.bytes -= entry.bytes;
        }
        while self.undo.len() >= self.capacity || self.bytes > self.budget - bytes {
            if let Some(entry) = self.undo.pop_front() {
                self.bytes -= entry.bytes;
            } else {
                break;
            }
        }
        self.bytes += bytes;
        self.undo.push_back(Entry {
            before: layers.clone(),
            after: next.clone(),
            bytes,
        });
        Ok(())
    }

    /// Restore a previously validated stack after checking its files again.
    pub fn undo(
        &mut self,
        layers: &mut WorldChangeLayers,
        bundle: &WorldBundle,
    ) -> Result<bool, String> {
        self.undo_in(layers, &bundle.store, &bundle.catalog)
    }

    pub(crate) fn undo_in(
        &mut self,
        layers: &mut WorldChangeLayers,
        store: &WorldCellStore,
        catalog: &WorldCellCatalog,
    ) -> Result<bool, String> {
        let Some(entry) = self.undo.back() else {
            return Ok(false);
        };
        if layers != &entry.after {
            return Err("World layer history conflicts with current edits".into());
        }
        let target = entry.before.revalidated_in(store, catalog)?;
        *layers = target;
        self.redo.push(self.undo.pop_back().unwrap());
        Ok(true)
    }

    pub fn redo(
        &mut self,
        layers: &mut WorldChangeLayers,
        bundle: &WorldBundle,
    ) -> Result<bool, String> {
        self.redo_in(layers, &bundle.store, &bundle.catalog)
    }

    pub(crate) fn redo_in(
        &mut self,
        layers: &mut WorldChangeLayers,
        store: &WorldCellStore,
        catalog: &WorldCellCatalog,
    ) -> Result<bool, String> {
        let Some(entry) = self.redo.last() else {
            return Ok(false);
        };
        if layers != &entry.before {
            return Err("World layer history conflicts with current edits".into());
        }
        let target = entry.after.revalidated_in(store, catalog)?;
        *layers = target;
        self.undo.push_back(self.redo.pop().unwrap());
        Ok(true)
    }
}
