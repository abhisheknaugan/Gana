use crate::WorldCellStore;
use crate::{WorldBundle, WorldChangePatch, WorldChanges};
use gana_core::{scene_io, WorldCellCatalog};
use std::{
    collections::HashSet,
    io::{BufRead, Read, Write},
    path::Path,
    sync::Arc,
};

#[derive(Default)]
struct ByteCount(u64);

impl Write for ByteCount {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self
            .0
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| std::io::Error::other("World layer size overflow"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// One ordered set of world overrides. IDs remain stable when layers are reordered.
#[derive(Clone, PartialEq)]
pub struct WorldChangeLayer {
    id: u64,
    name: String,
    enabled: bool,
    patch: Arc<WorldChangePatch>,
}

impl WorldChangeLayer {
    pub fn new(id: u64, name: String, patch: WorldChangePatch) -> Result<Self, String> {
        if id == 0 || !Self::valid_name(&name) {
            return Err("Invalid world layer ID or name".into());
        }
        Ok(Self {
            id,
            name,
            enabled: true,
            patch: Arc::new(patch),
        })
    }
    fn valid_name(name: &str) -> bool {
        !name.trim().is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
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

/// One operation in an atomic layer editing batch.
#[derive(Clone)]
pub enum WorldLayerEdit {
    Insert {
        index: usize,
        layer: WorldChangeLayer,
    },
    Remove {
        id: u64,
    },
    Move {
        id: u64,
        index: usize,
    },
    SetEnabled {
        id: u64,
        enabled: bool,
    },
    Rename {
        id: u64,
        name: String,
    },
    ReplacePatch {
        id: u64,
        patch: WorldChangePatch,
    },
}

/// An ordered stack of patches over a base world change set.
/// Changes to the stack are atomic and reject invalid downstream dependencies.
#[derive(Clone, PartialEq)]
pub struct WorldChangeLayers {
    base: WorldChanges,
    layers: Vec<WorldChangeLayer>,
    resolved: WorldChanges,
}

impl WorldChangeLayers {
    pub fn new(base: WorldChanges, bundle: &WorldBundle) -> Result<Self, String> {
        base.validate_bundle(bundle)?;
        Ok(Self::from_validated_base(base))
    }

    pub(crate) fn from_validated_base(base: WorldChanges) -> Self {
        Self {
            resolved: base.clone(),
            base,
            layers: Vec::new(),
        }
    }
    pub fn layers(&self) -> &[WorldChangeLayer] {
        &self.layers
    }
    pub fn resolved(&self) -> &WorldChanges {
        &self.resolved
    }

    /// Encode the base and ordered layers in a length-prefixed document.
    pub fn encode(&self) -> Result<String, String> {
        let mut bytes = Vec::new();
        self.write_to(&mut bytes)?;
        String::from_utf8(bytes).map_err(|error| error.to_string())
    }

    /// Stream the document without retaining encoded layers or cloning patches.
    pub fn write_to(&self, output: &mut (impl Write + ?Sized)) -> Result<(), String> {
        let mut base_size = ByteCount::default();
        self.base.write_to(&mut base_size)?;
        writeln!(output, "gana-world-layers 1\nbase {}", base_size.0).map_err(|e| e.to_string())?;
        self.base.write_to(output)?;
        writeln!(output, "layers {}", self.layers.len()).map_err(|e| e.to_string())?;
        for layer in &self.layers {
            let mut patch_size = ByteCount::default();
            layer.patch.write_to(&mut patch_size)?;
            writeln!(
                output,
                "layer {} {} {} {}",
                layer.id,
                u8::from(layer.enabled),
                layer.name.len(),
                patch_size.0
            )
            .map_err(|e| e.to_string())?;
            writeln!(output, "{}", layer.name).map_err(|e| e.to_string())?;
            layer.patch.write_to(output)?;
        }
        Ok(())
    }

    pub fn decode(text: &str, bundle: &WorldBundle) -> Result<Self, String> {
        Self::decode_in(text, &bundle.store, &bundle.catalog)
    }

    /// Decode length-delimited sections from a buffered stream.
    pub fn decode_reader(reader: impl BufRead, bundle: &WorldBundle) -> Result<Self, String> {
        Self::decode_reader_in(reader, &bundle.store, &bundle.catalog)
    }

    pub(crate) fn decode_in(
        text: &str,
        store: &WorldCellStore,
        catalog: &WorldCellCatalog,
    ) -> Result<Self, String> {
        Self::decode_reader_in(text.as_bytes(), store, catalog)
    }

    pub(crate) fn decode_reader_in(
        mut reader: impl BufRead,
        store: &WorldCellStore,
        catalog: &WorldCellCatalog,
    ) -> Result<Self, String> {
        fn line(reader: &mut impl BufRead) -> Result<String, String> {
            let mut text = String::new();
            let count = (&mut *reader)
                .take(257)
                .read_line(&mut text)
                .map_err(|e| e.to_string())?;
            if count > 256 || !text.ends_with('\n') {
                return Err("Invalid world layer header".into());
            }
            text.pop();
            Ok(text)
        }
        fn section<T>(
            reader: &mut impl BufRead,
            length: usize,
            decode: impl FnOnce(
                &mut std::io::BufReader<std::io::Take<&mut dyn BufRead>>,
            ) -> Result<T, String>,
        ) -> Result<T, String> {
            let limited = (reader as &mut dyn BufRead).take(length as u64);
            let mut section = std::io::BufReader::new(limited);
            let value = decode(&mut section)?;
            if section.into_inner().limit() != 0 {
                return Err("Truncated world layer section".into());
            }
            Ok(value)
        }
        fn number(text: &str) -> Result<usize, String> {
            text.parse()
                .map_err(|_| "Invalid world layer length".into())
        }
        if line(&mut reader)? != "gana-world-layers 1" {
            return Err("Unsupported world layers".into());
        }
        let base_len = number(
            line(&mut reader)?
                .strip_prefix("base ")
                .ok_or("Invalid world layer base")?,
        )?;
        let base = section(&mut reader, base_len, |r| WorldChanges::decode_reader(r))?;
        let count = number(
            line(&mut reader)?
                .strip_prefix("layers ")
                .ok_or("Invalid world layer count")?,
        )?;
        let mut layers = Vec::new();
        let mut ids = HashSet::new();
        for _ in 0..count {
            let header = line(&mut reader)?;
            let fields: Vec<_> = header.split_whitespace().collect();
            let ["layer", id, enabled, name_len, patch_len] = fields.as_slice() else {
                return Err("Invalid world layer header".into());
            };
            let id = id.parse::<u64>().map_err(|_| "Invalid world layer ID")?;
            let enabled = match *enabled {
                "0" => false,
                "1" => true,
                _ => return Err("Invalid world layer state".into()),
            };
            let name_len = number(name_len)?;
            if name_len > 128 {
                return Err("Invalid world layer name".into());
            }
            let mut name = vec![0; name_len];
            reader.read_exact(&mut name).map_err(|e| e.to_string())?;
            let name = String::from_utf8(name).map_err(|e| e.to_string())?;
            let mut newline = [0];
            reader.read_exact(&mut newline).map_err(|e| e.to_string())?;
            if newline[0] != b'\n' {
                return Err("Invalid world layer name boundary".into());
            }
            let patch = section(&mut reader, number(patch_len)?, |r| {
                WorldChangePatch::decode_reader(r)
            })?;
            let mut layer = WorldChangeLayer::new(id, name, patch)?;
            if !ids.insert(id) {
                return Err("Duplicate world layer ID".into());
            }
            layer.enabled = enabled;
            layers.push(layer);
        }
        if !reader.fill_buf().map_err(|e| e.to_string())?.is_empty() {
            return Err("Trailing world layer data".into());
        }
        let mut result = Self::from_validated_base(WorldChanges::default());
        result.install_in(base, layers, store, catalog, |_, _| Ok(()))?;
        Ok(result)
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        scene_io::save_with(path, |file| {
            let mut writer = std::io::BufWriter::new(file);
            self.write_to(&mut writer).map_err(std::io::Error::other)?;
            writer.flush()
        })
    }

    pub fn load(path: &Path, bundle: &WorldBundle) -> Result<Self, String> {
        Self::load_in(path, &bundle.store, &bundle.catalog)
    }

    fn install(
        &mut self,
        base: WorldChanges,
        layers: Vec<WorldChangeLayer>,
        bundle: &WorldBundle,
    ) -> Result<(), String> {
        self.install_in(base, layers, &bundle.store, &bundle.catalog, |_, _| Ok(()))
    }

    pub(crate) fn load_in(
        path: &Path,
        store: &WorldCellStore,
        catalog: &WorldCellCatalog,
    ) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        Self::decode_reader_in(std::io::BufReader::new(file), store, catalog)
    }

    fn install_in(
        &mut self,
        base: WorldChanges,
        layers: Vec<WorldChangeLayer>,
        store: &WorldCellStore,
        catalog: &WorldCellCatalog,
        mut progress: impl FnMut(usize, usize) -> Result<(), String>,
    ) -> Result<(), String> {
        progress(0, layers.len())?;
        base.validate_in(store, catalog)?;
        let mut resolved = base.clone();
        for (index, layer) in layers.iter().enumerate() {
            progress(index, layers.len())?;
            if layer.enabled {
                resolved
                    .apply_patch_in(&layer.patch, store, catalog)
                    .map_err(|e| format!("Layer {} ({}): {e}", layer.id, layer.name))?;
            }
        }
        progress(layers.len(), layers.len())?;
        self.base = base;
        self.layers = layers;
        self.resolved = resolved;
        Ok(())
    }

    pub(crate) fn revalidated_in(
        &self,
        store: &WorldCellStore,
        catalog: &WorldCellCatalog,
    ) -> Result<Self, String> {
        let mut result = self.clone();
        result.install_in(
            self.base.clone(),
            self.layers.clone(),
            store,
            catalog,
            |_, _| Ok(()),
        )?;
        Ok(result)
    }

    /// Commit a background result only if this stack still matches its source.
    pub fn commit_prepared(&mut self, prepared: crate::PreparedWorldLayers) -> Result<(), String> {
        if self != &prepared.original {
            return Err("World layers changed after preparation".into());
        }
        *self = prepared.candidate;
        Ok(())
    }

    /// Stage operations in order and validate the final stack once.
    /// Intermediate stacks may have unresolved patch dependencies.
    pub fn apply_edits(
        &mut self,
        edits: &[WorldLayerEdit],
        bundle: &WorldBundle,
    ) -> Result<(), String> {
        self.apply_edits_in(edits, &bundle.store, &bundle.catalog, |_, _| Ok(()))
    }

    pub(crate) fn apply_edits_in(
        &mut self,
        edits: &[WorldLayerEdit],
        store: &WorldCellStore,
        catalog: &WorldCellCatalog,
        progress: impl FnMut(usize, usize) -> Result<(), String>,
    ) -> Result<(), String> {
        if edits.is_empty() {
            return Ok(());
        }
        let mut layers = self.layers.clone();
        for (operation, edit) in edits.iter().enumerate() {
            let locate = |id: u64| {
                layers
                    .iter()
                    .position(|layer| layer.id == id)
                    .ok_or_else(|| format!("Layer edit {operation}: unknown layer {id}"))
            };
            match edit {
                WorldLayerEdit::Insert { index, layer } => {
                    if *index > layers.len() || layers.iter().any(|l| l.id == layer.id) {
                        return Err(format!("Layer edit {operation}: invalid insertion"));
                    }
                    layers.insert(*index, layer.clone());
                }
                WorldLayerEdit::Remove { id } => {
                    let index = locate(*id)?;
                    layers.remove(index);
                }
                WorldLayerEdit::Move { id, index } => {
                    if *index >= layers.len() {
                        return Err(format!("Layer edit {operation}: invalid index"));
                    }
                    let old = locate(*id)?;
                    let layer = layers.remove(old);
                    layers.insert(*index, layer);
                }
                WorldLayerEdit::SetEnabled { id, enabled } => {
                    let index = locate(*id)?;
                    layers[index].enabled = *enabled;
                }
                WorldLayerEdit::Rename { id, name } => {
                    if !WorldChangeLayer::valid_name(name) {
                        return Err(format!("Layer edit {operation}: invalid name"));
                    }
                    let index = locate(*id)?;
                    layers[index].name = name.clone();
                }
                WorldLayerEdit::ReplacePatch { id, patch } => {
                    let index = locate(*id)?;
                    layers[index].patch = Arc::new(patch.clone());
                }
            }
        }
        self.install_in(self.base.clone(), layers, store, catalog, progress)
    }

    pub fn push(&mut self, layer: WorldChangeLayer, bundle: &WorldBundle) -> Result<(), String> {
        self.insert(self.layers.len(), layer, bundle)
    }

    /// Insert at a specific position and validate the resulting dependencies.
    pub fn insert(
        &mut self,
        index: usize,
        layer: WorldChangeLayer,
        bundle: &WorldBundle,
    ) -> Result<(), String> {
        if index > self.layers.len() {
            return Err("Invalid world layer index".into());
        }
        if self.layers.iter().any(|l| l.id == layer.id) {
            return Err("Duplicate world layer".into());
        }
        let mut layers = self.layers.clone();
        layers.insert(index, layer);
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

    /// Fold an enabled prefix into the base and remove those layers.
    /// Disabled layers must be moved or enabled explicitly before baking.
    pub fn bake_prefix(&mut self, count: usize, bundle: &WorldBundle) -> Result<(), String> {
        if count == 0 || count > self.layers.len() {
            return Err("Invalid world layer bake count".into());
        }
        if self.layers[..count].iter().any(|layer| !layer.enabled) {
            return Err("Cannot bake disabled world layers".into());
        }
        let mut base = self.base.clone();
        for layer in &self.layers[..count] {
            base.apply_patch(&layer.patch, bundle)
                .map_err(|e| format!("Layer {} ({}): {e}", layer.id, layer.name))?;
        }
        self.install(base, self.layers[count..].to_vec(), bundle)
    }

    /// Rename a layer without changing its resolved overrides.
    pub fn rename(&mut self, id: u64, name: String) -> Result<(), String> {
        if !WorldChangeLayer::valid_name(&name) {
            return Err("Invalid world layer name".into());
        }
        let layer = self
            .layers
            .iter_mut()
            .find(|l| l.id == id)
            .ok_or("Unknown world layer")?;
        layer.name = name;
        Ok(())
    }

    /// Replace a layer patch after validating all enabled downstream layers.
    pub fn replace_patch(
        &mut self,
        id: u64,
        patch: WorldChangePatch,
        bundle: &WorldBundle,
    ) -> Result<(), String> {
        let mut layers = self.layers.clone();
        let layer = layers
            .iter_mut()
            .find(|l| l.id == id)
            .ok_or("Unknown world layer")?;
        layer.patch = Arc::new(patch);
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

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::Scene;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn layers_round_trip_beyond_former_count_limit() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-layer-count-{nonce}"));
        let bundle = WorldBundle::export_new(&root, &Scene::default(), 10.).unwrap();
        let mut layers = WorldChangeLayers::new(WorldChanges::default(), &bundle).unwrap();
        layers.layers = (1..=300)
            .map(|id| {
                WorldChangeLayer::new(id, format!("Layer {id}"), WorldChangePatch::default())
                    .unwrap()
            })
            .collect();
        let encoded = layers.encode().unwrap();
        let reader = std::io::BufReader::with_capacity(7, encoded.as_bytes());
        let decoded = WorldChangeLayers::decode_reader(reader, &bundle).unwrap();
        assert_eq!(decoded.layers.len(), 300);
        assert!(decoded == layers);
        let malformed = encoded.replacen("layers 300\n", "layers 999999999\n", 1);
        assert!(WorldChangeLayers::decode(&malformed, &bundle).is_err());
        let store = crate::SaveStore::new(root.join("saves"), 1).unwrap();
        let play = "gana-origin-play 1\nexample";
        store
            .save_layered_checkpoint("layers", play, &layers)
            .unwrap();
        let raw = String::from_utf8(store.load("layers").unwrap().1).unwrap();
        assert_eq!(
            raw,
            format!(
                "gana-layered-play 1\nlayers {}\n{encoded}play {}\n{play}",
                encoded.len(),
                play.len()
            )
        );
        let (loaded, restored) = store
            .load_layered_checkpoint(
                "layers",
                crate::SaveRecovery::PrimaryOnly,
                |reader| WorldChangeLayers::decode_reader(reader, &bundle),
                |_, _| Err("unexpected migration".into()),
            )
            .unwrap();
        assert_eq!(loaded.data, play.as_bytes());
        assert!(restored.unwrap() == layers);
        store.save("plain", play.as_bytes()).unwrap();
        let (loaded, restored) = store
            .load_layered_checkpoint(
                "plain",
                crate::SaveRecovery::PrimaryOnly,
                |reader| WorldChangeLayers::decode_reader(reader, &bundle),
                |_, _| Err("unexpected migration".into()),
            )
            .unwrap();
        assert_eq!(loaded.data, play.as_bytes());
        assert!(restored.is_none());
        store
            .save("broken", b"gana-layered-play 1\nlayers 999999\nshort")
            .unwrap();
        assert!(store
            .load_layered_checkpoint(
                "broken",
                crate::SaveRecovery::PrimaryOnly,
                |reader| WorldChangeLayers::decode_reader(reader, &bundle),
                |_, _| Err("unexpected migration".into()),
            )
            .is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
