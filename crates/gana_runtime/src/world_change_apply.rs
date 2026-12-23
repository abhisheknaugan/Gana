use super::StreamedWorld;
use crate::{StreamAction, WorldChanges};
use std::{collections::BTreeSet, sync::Arc};

impl StreamedWorld {
    /// Replace persistent changes and refresh affected resident cells.
    /// This explicitly reads changed files on the calling thread. Pending loads
    /// are discarded so results from the previous change set cannot be installed.
    pub fn replace_changes(&mut self, changes: WorldChanges) -> Result<(), String> {
        changes.validate_catalog(&self.catalog)?;
        let mut cells: BTreeSet<_> = changes.changed_cells().collect();
        if let Some(old) = &self.changes {
            cells.extend(
                old.changed_cells()
                    .filter(|cell| self.cells.contains_key(cell)),
            );
        }
        let mut replacements = Vec::new();
        let mut memory = self.resident_estimated_bytes();
        for cell in cells {
            let (base, size) = self.store.load_with_size(cell)?;
            if let Some(current) = self.cells.get(&cell) {
                let mut expected = base.clone();
                if let Some(old) = &self.changes {
                    old.apply_to_cell(&self.catalog, cell, &mut expected)?;
                }
                if &expected != current || self.resident_sizes.get(&cell) != Some(&size) {
                    return Err(format!(
                        "World cell {cell:?} changed on disk during the session"
                    ));
                }
            }
            let mut next = base;
            changes.apply_to_cell(&self.catalog, cell, &mut next)?;
            if self.cells.contains_key(&cell) {
                memory = memory
                    .saturating_sub(self.resident_memory.get(&cell).copied().unwrap_or(0))
                    .checked_add(next.estimated_heap_bytes())
                    .ok_or("World memory estimate overflow")?;
                replacements.push((cell, next));
            }
        }
        if self.memory_budget.is_some_and(|limit| memory > limit) {
            return Err("World changes exceed the memory budget".into());
        }
        let changes = Some(Arc::new(changes));
        let loader = Self::make_loader(
            &self.store,
            &self.catalog,
            changes.clone(),
            self.config.max_in_flight,
        )?;
        // A dropped loader cannot deliver results to the replacement channel.
        self.loader = loader;
        let cancelled = self
            .streamer
            .cancel_pending()
            .into_iter()
            .filter(|r| r.action == StreamAction::Load)
            .count();
        self.metrics.record_cancelled(cancelled);
        self.submitted.clear();
        for (cell, scene) in replacements {
            let size = scene.estimated_heap_bytes();
            self.memory_sizes.insert(cell, size);
            self.resident_memory.insert(cell, size);
            self.cells.insert(cell, scene);
        }
        self.failed.clear();
        self.changes = changes;
        Ok(())
    }
}
