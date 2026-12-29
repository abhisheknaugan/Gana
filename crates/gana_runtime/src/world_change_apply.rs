use super::StreamedWorld;
use crate::{
    PreparedWorldLayers, PreparedWorldPatch, StreamAction, WorldChangeHistory, WorldChangeLayers,
    WorldChangePatch, WorldChanges, WorldLayerEdit, WorldLayerHistory,
};
use gana_core::{CellCoord, Transform};
use std::{collections::BTreeSet, sync::Arc};

impl StreamedWorld {
    /// Create a layer stack based on the currently installed overrides.
    pub fn current_world_layers(&self) -> Result<WorldChangeLayers, String> {
        WorldChangeLayers::from_validated_base(
            self.persistent_changes().cloned().unwrap_or_default(),
        )
        .revalidated_in(&self.store, &self.catalog)
    }

    /// Read and validate a layer document against this world's source cells.
    /// This leaves live residency and overrides unchanged.
    pub fn read_world_layers(&self, path: &std::path::Path) -> Result<WorldChangeLayers, String> {
        WorldChangeLayers::load_in(path, &self.store, &self.catalog)
    }

    /// Validate an embedded layer document against the source world.
    pub fn decode_world_layers(&self, text: &str) -> Result<WorldChangeLayers, String> {
        WorldChangeLayers::decode_in(text, &self.store, &self.catalog)
    }

    /// Decode streamed layer sections against this world's source cells.
    pub fn decode_world_layers_reader(
        &self,
        reader: impl std::io::BufRead,
    ) -> Result<WorldChangeLayers, String> {
        WorldChangeLayers::decode_reader_in(reader, &self.store, &self.catalog)
    }

    /// Prepare edits using the same source catalog as the live world.
    pub fn validate_world_layers(
        &self,
        layers: &WorldChangeLayers,
        edits: Vec<WorldLayerEdit>,
    ) -> Result<crate::WorldLayerValidation, String> {
        crate::WorldLayerValidation::start_in(&self.store, &self.catalog, layers, edits)
    }

    /// Check the saved character's immediate collision cells before committing
    /// a checkpoint. This does not change residency or install overrides.
    pub fn validate_checkpoint_near(
        &self,
        position: [f64; 3],
        changes: &WorldChanges,
    ) -> Result<(), String> {
        if !position.iter().all(|v| v.is_finite()) {
            return Err("Invalid checkpoint position".into());
        }
        changes.validate_catalog(&self.catalog)?;
        let cells = self.catalog.near([position[0], position[2]], 2.)?;
        if cells.len() > self.config.max_resident {
            return Err("Checkpoint collision cells exceed the residency limit".into());
        }
        let (mut serialized, mut estimated) = (0u64, 0u64);
        for cell in cells {
            let (mut scene, size) = self.store.load_with_size(cell)?;
            changes.apply_to_cell(&self.catalog, cell, &mut scene)?;
            serialized = serialized
                .checked_add(size)
                .ok_or("Checkpoint size overflow")?;
            estimated = estimated
                .checked_add(scene.estimated_heap_bytes())
                .ok_or("Checkpoint memory overflow")?;
            if self.byte_budget.is_some_and(|limit| serialized > limit)
                || self.memory_budget.is_some_and(|limit| estimated > limit)
            {
                return Err("Checkpoint collision cells exceed the world memory budget".into());
            }
        }
        Ok(())
    }

    /// The active persistent overrides, if a change set has been installed.
    pub fn persistent_changes(&self) -> Option<&WorldChanges> {
        self.changes.as_deref()
    }

    /// Save the active overrides using the world change file format.
    pub fn save_changes(&self, path: &std::path::Path) -> Result<(), String> {
        match self.persistent_changes() {
            Some(changes) => changes.save(path),
            None => WorldChanges::default().save(path),
        }
    }

    /// Load and validate a change file, clearing history only after installation succeeds.
    pub fn load_changes(
        &mut self,
        path: &std::path::Path,
        history: &mut WorldChangeHistory,
    ) -> Result<(), String> {
        let changes = WorldChanges::load(path)?;
        self.replace_changes(changes)?;
        history.clear();
        Ok(())
    }

    fn update_layer_history(
        &mut self,
        layers: &mut WorldChangeLayers,
        history: &mut WorldLayerHistory,
        transforms: &mut WorldChangeHistory,
        update: impl FnOnce(
            &mut WorldChangeLayers,
            &mut WorldLayerHistory,
            &Self,
        ) -> Result<bool, String>,
    ) -> Result<bool, String> {
        let mut next_layers = layers.clone();
        let mut next_history = history.clone();
        if !update(&mut next_layers, &mut next_history, self)? {
            return Ok(false);
        }
        self.replace_world_layers(layers, &next_layers, transforms)?;
        *layers = next_layers;
        *history = next_history;
        Ok(true)
    }

    /// Apply a layer edit batch and update both histories only after live refresh succeeds.
    pub fn edit_world_layers(
        &mut self,
        layers: &mut WorldChangeLayers,
        history: &mut WorldLayerHistory,
        transforms: &mut WorldChangeHistory,
        edits: &[WorldLayerEdit],
    ) -> Result<(), String> {
        self.update_layer_history(layers, history, transforms, |layers, history, world| {
            history.apply_in(layers, edits, &world.store, &world.catalog)?;
            Ok(true)
        })?;
        Ok(())
    }

    pub fn undo_world_layers(
        &mut self,
        layers: &mut WorldChangeLayers,
        history: &mut WorldLayerHistory,
        transforms: &mut WorldChangeHistory,
    ) -> Result<bool, String> {
        self.update_layer_history(layers, history, transforms, |layers, history, world| {
            history.undo_in(layers, &world.store, &world.catalog)
        })
    }

    pub fn redo_world_layers(
        &mut self,
        layers: &mut WorldChangeLayers,
        history: &mut WorldLayerHistory,
        transforms: &mut WorldChangeHistory,
    ) -> Result<bool, String> {
        self.update_layer_history(layers, history, transforms, |layers, history, world| {
            history.redo_in(layers, &world.store, &world.catalog)
        })
    }

    /// Install a prepared stack and its live result as one transaction.
    pub fn install_prepared_layers(
        &mut self,
        layers: &mut WorldChangeLayers,
        prepared: PreparedWorldLayers,
        history: &mut WorldChangeHistory,
    ) -> Result<(), String> {
        if layers != &prepared.original {
            return Err("World layers changed after preparation".into());
        }
        let previous = prepared.original.resolved();
        let matches = self.changes.as_deref().map_or_else(
            || previous == &WorldChanges::default(),
            |current| current == previous,
        );
        if !matches {
            return Err("Live world changed after layer preparation".into());
        }
        let affected = previous.differing_cells(prepared.candidate.resolved());
        if !affected.is_empty() {
            self.replace_changes_selected(prepared.candidate.resolved().clone(), Some(affected))?;
            history.clear();
        }
        layers.commit_prepared(prepared)
    }

    /// Install a prepared edit as one undoable layer operation.
    /// History budget failures leave the live world and both histories unchanged.
    pub fn install_prepared_layers_with_history(
        &mut self,
        layers: &mut WorldChangeLayers,
        prepared: PreparedWorldLayers,
        history: &mut WorldLayerHistory,
        transforms: &mut WorldChangeHistory,
    ) -> Result<(), String> {
        if layers != &prepared.original {
            return Err("World layers changed after preparation".into());
        }
        let mut next_history = history.clone();
        next_history.record_transition(layers, prepared.layers())?;
        self.install_prepared_layers(layers, prepared, transforms)?;
        *history = next_history;
        Ok(())
    }

    /// Replace a layer stack only when its previous result matches the live world.
    /// Failed validation leaves the live world and history unchanged.
    pub fn replace_world_layers(
        &mut self,
        previous: &WorldChangeLayers,
        next: &WorldChangeLayers,
        history: &mut WorldChangeHistory,
    ) -> Result<(), String> {
        let current = self.changes.as_deref();
        let matches = current.map_or_else(
            || previous.resolved() == &WorldChanges::default(),
            |changes| changes == previous.resolved(),
        );
        if !matches {
            return Err("World changed after layer resolution".into());
        }
        let affected = previous.resolved().differing_cells(next.resolved());
        if affected.is_empty() {
            return Ok(());
        }
        self.replace_changes_selected(next.resolved().clone(), Some(affected))?;
        history.clear();
        Ok(())
    }

    /// Install a prepared patch only if the live overrides still match its snapshot.
    /// Affected files are checked again during installation.
    pub fn install_prepared_patch(
        &mut self,
        prepared: PreparedWorldPatch,
        history: &mut WorldChangeHistory,
    ) -> Result<(), String> {
        let matches = self.changes.as_deref().map_or_else(
            || prepared.base == WorldChanges::default(),
            |current| current == &prepared.base,
        );
        if !matches {
            return Err("World changed after patch preparation".into());
        }
        if prepared.cells.is_empty() {
            return Ok(());
        }
        self.replace_changes_selected(prepared.candidate, Some(prepared.cells))?;
        history.clear();
        Ok(())
    }

    /// Install an external patch and clear local history after a successful refresh.
    pub fn apply_world_patch(
        &mut self,
        patch: &WorldChangePatch,
        history: &mut WorldChangeHistory,
    ) -> Result<(), String> {
        if patch.is_empty() {
            return Ok(());
        }
        let mut changes = self.changes.as_deref().cloned().unwrap_or_default();
        changes.apply_patch_in(patch, &self.store, &self.catalog)?;
        let affected = match self.changes.as_deref() {
            Some(previous) => previous.differing_cells(&changes),
            None => changes.changed_cells().collect(),
        };
        self.replace_changes_selected(changes, Some(affected))?;
        history.clear();
        Ok(())
    }

    fn update_history(
        &mut self,
        history: &mut WorldChangeHistory,
        update: impl FnOnce(&mut WorldChangeHistory, &mut WorldChanges, &Self) -> Result<bool, String>,
    ) -> Result<bool, String> {
        let mut next_history = history.clone();
        let mut next_changes = self.changes.as_deref().cloned().unwrap_or_default();
        if !update(&mut next_history, &mut next_changes, self)? {
            return Ok(false);
        }
        if self.changes.as_deref().map_or_else(
            || next_changes == WorldChanges::default(),
            |current| current == &next_changes,
        ) {
            *history = next_history;
            return Ok(true);
        }
        let affected = match self.changes.as_deref() {
            Some(previous) => previous.differing_cells(&next_changes),
            None => next_changes.changed_cells().collect(),
        };
        self.replace_changes_selected(next_changes, Some(affected))?;
        *history = next_history;
        Ok(true)
    }

    /// Apply a cross-cell edit to the live world and history together.
    pub fn edit_world_transforms(
        &mut self,
        history: &mut WorldChangeHistory,
        updates: &[(CellCoord, u64, Transform)],
    ) -> Result<(), String> {
        self.update_history(history, |history, changes, world| {
            history.set_world_transforms_in(changes, &world.store, &world.catalog, updates)?;
            Ok(!updates.is_empty())
        })?;
        Ok(())
    }

    /// Restore source transforms in the live world as one history entry.
    pub fn clear_world_transforms(
        &mut self,
        history: &mut WorldChangeHistory,
        objects: &[(CellCoord, u64)],
    ) -> Result<(), String> {
        self.update_history(history, |history, changes, world| {
            history.clear_world_transforms_in(changes, &world.store, &world.catalog, objects)?;
            Ok(!objects.is_empty())
        })?;
        Ok(())
    }

    /// Undo a live edit. A failed refresh leaves the world and history unchanged.
    pub fn undo_world_edit(&mut self, history: &mut WorldChangeHistory) -> Result<bool, String> {
        self.update_history(history, |history, changes, world| {
            history.undo_in(changes, &world.store, &world.catalog)
        })
    }

    /// Redo a live edit. A failed refresh leaves the world and history unchanged.
    pub fn redo_world_edit(&mut self, history: &mut WorldChangeHistory) -> Result<bool, String> {
        self.update_history(history, |history, changes, world| {
            history.redo_in(changes, &world.store, &world.catalog)
        })
    }

    /// Replace persistent changes and refresh affected resident cells.
    /// This explicitly reads changed files on the calling thread. Pending loads
    /// are discarded so results from the previous change set cannot be installed.
    pub fn replace_changes(&mut self, changes: WorldChanges) -> Result<(), String> {
        self.replace_changes_selected(changes, None)
    }

    // Incremental history edits only need to reload cells whose overrides changed.
    fn replace_changes_selected(
        &mut self,
        changes: WorldChanges,
        selected: Option<BTreeSet<CellCoord>>,
    ) -> Result<(), String> {
        changes.validate_catalog(&self.catalog)?;
        let mut cells: BTreeSet<_> = changes.changed_cells().collect();
        if let Some(old) = &self.changes {
            cells.extend(
                old.changed_cells()
                    .filter(|cell| self.cells.contains_key(cell)),
            );
        }
        if let Some(selected) = selected {
            cells = selected;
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
        let (loader, terrain_cache_stats, mesh_cache_stats) = Self::make_loader(
            &self.store,
            &self.catalog,
            changes.clone(),
            self.config.max_in_flight,
            self.terrain_cache_budget.clone(),
            self.terrain_field_budget.clone(),
            self.mesh_cache_budget,
        )?;
        // A dropped loader cannot deliver results to the replacement channel.
        self.loader = loader;
        self.terrain_cache_stats = terrain_cache_stats;
        self.mesh_cache_stats = mesh_cache_stats;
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
        self.changes_generation = self.changes_generation.wrapping_add(1);
        Ok(())
    }
}
