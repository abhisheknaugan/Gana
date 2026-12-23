use crate::{WorldBundle, WorldChangePatch, WorldChanges};
use std::sync::Arc;

const MAX_LAYERS: usize = 256;

/// One ordered set of world overrides. IDs remain stable when layers are reordered.
#[derive(Clone)]
pub struct WorldChangeLayer {
    id: u64,
    name: String,
    enabled: bool,
    patch: Arc<WorldChangePatch>,
}

impl WorldChangeLayer {
    pub fn new(id: u64, name: String, patch: WorldChangePatch) -> Result<Self, String> {
        if id == 0
            || name.trim().is_empty()
            || name.len() > 128
            || name.chars().any(char::is_control)
        {
            return Err("Invalid world layer ID or name".into());
        }
        Ok(Self {
            id,
            name,
            enabled: true,
            patch: Arc::new(patch),
        })
    }
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn patch(&self) -> &WorldChangePatch {
        &self.patch
    }
}

/// An ordered stack of patches over a base world change set.
/// Changes to the stack are atomic and reject invalid downstream dependencies.
pub struct WorldChangeLayers {
    base: WorldChanges,
    layers: Vec<WorldChangeLayer>,
    resolved: WorldChanges,
}

impl WorldChangeLayers {
    pub fn new(base: WorldChanges, bundle: &WorldBundle) -> Result<Self, String> {
        base.validate_bundle(bundle)?;
        Ok(Self {
            resolved: base.clone(),
            base,
            layers: Vec::new(),
        })
    }
    pub fn layers(&self) -> &[WorldChangeLayer] {
        &self.layers
    }
    pub fn resolved(&self) -> &WorldChanges {
        &self.resolved
    }

    fn install(
        &mut self,
        base: WorldChanges,
        layers: Vec<WorldChangeLayer>,
        bundle: &WorldBundle,
    ) -> Result<(), String> {
        base.validate_bundle(bundle)?;
        let mut resolved = base.clone();
        for layer in &layers {
            if layer.enabled {
                resolved
                    .apply_patch(&layer.patch, bundle)
                    .map_err(|e| format!("Layer {} ({}): {e}", layer.id, layer.name))?;
            }
        }
        self.base = base;
        self.layers = layers;
        self.resolved = resolved;
        Ok(())
    }

    pub fn push(&mut self, layer: WorldChangeLayer, bundle: &WorldBundle) -> Result<(), String> {
        if self.layers.len() >= MAX_LAYERS || self.layers.iter().any(|l| l.id == layer.id) {
            return Err("Duplicate or excessive world layers".into());
        }
        let mut layers = self.layers.clone();
        layers.push(layer);
        self.install(self.base.clone(), layers, bundle)
    }

    pub fn set_enabled(
        &mut self,
        id: u64,
        enabled: bool,
        bundle: &WorldBundle,
    ) -> Result<(), String> {
        let mut layers = self.layers.clone();
        let layer = layers
            .iter_mut()
            .find(|l| l.id == id)
            .ok_or("Unknown world layer")?;
        layer.enabled = enabled;
        self.install(self.base.clone(), layers, bundle)
    }

    pub fn remove(&mut self, id: u64, bundle: &WorldBundle) -> Result<(), String> {
        let mut layers = self.layers.clone();
        let index = layers
            .iter()
            .position(|l| l.id == id)
            .ok_or("Unknown world layer")?;
        layers.remove(index);
        self.install(self.base.clone(), layers, bundle)
    }

    /// Move a layer to a zero-based index in the resulting stack.
    pub fn move_to(&mut self, id: u64, index: usize, bundle: &WorldBundle) -> Result<(), String> {
        if index >= self.layers.len() {
            return Err("Invalid world layer index".into());
        }
        let mut layers = self.layers.clone();
        let old = layers
            .iter()
            .position(|l| l.id == id)
            .ok_or("Unknown world layer")?;
        let layer = layers.remove(old);
        layers.insert(index, layer);
        self.install(self.base.clone(), layers, bundle)
    }

    pub fn replace_base(&mut self, base: WorldChanges, bundle: &WorldBundle) -> Result<(), String> {
        self.install(base, self.layers.clone(), bundle)
    }
}
