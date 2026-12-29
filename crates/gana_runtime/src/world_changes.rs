use gana_core::{scene_io, CellCoord, Scene, Transform, WorldCellCatalog, WorldSceneCells};
use std::{
    collections::BTreeMap,
    fmt::Write as FmtWrite,
    io::{BufRead, Read, Write},
    path::Path,
};

#[path = "world_change_history.rs"]
mod history;
pub use history::WorldChangeHistory;

const HEADER: &str = "gana-world-changes 2";
const LEGACY_HEADER: &str = "gana-world-changes 1";

#[derive(Clone, PartialEq)]
struct TransformOverride {
    value: Transform,
    // Version 1 files did not record a source transform.
    source: Option<Transform>,
}

#[path = "world_change_patch.rs"]
mod patch;
pub use patch::WorldChangePatch;

/// A cell whose persistent changes could not be applied to the current world.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldChangeIssue {
    pub cell: CellCoord,
    pub error: String,
}

/// Persistent local transform overrides keyed by owning cell and object ID.
/// Overrides must remain inside the original cell coverage.
#[derive(Clone, Default, PartialEq)]
pub struct WorldChanges {
    transforms: BTreeMap<CellCoord, BTreeMap<u64, TransformOverride>>,
}

impl WorldChanges {
    pub fn set_transform(
        &mut self,
        catalog: &WorldCellCatalog,
        cell: CellCoord,
        base: &Scene,
        object: u64,
        transform: Transform,
    ) -> Result<(), String> {
        self.set_transforms(catalog, cell, base, &[(object, transform)])
    }

    /// Apply a batch of local transforms to one cell as a single validated edit.
    pub fn set_transforms(
        &mut self,
        catalog: &WorldCellCatalog,
        cell: CellCoord,
        base: &Scene,
        updates: &[(u64, Transform)],
    ) -> Result<(), String> {
        if catalog.coverage(cell).is_none() {
            return Err("Unknown world cell".into());
        }
        let objects: BTreeMap<_, _> = base.objects.iter().map(|o| (o.id, &o.transform)).collect();
        let mut seen = std::collections::BTreeSet::new();
        let previous = self.transforms.get(&cell).cloned().unwrap_or_default();
        let mut next = Self::default();
        if !previous.is_empty() {
            next.transforms.insert(cell, previous);
        }
        for (id, transform) in updates {
            Self::validate_transform(*id, transform)?;
            if !seen.insert(*id) {
                return Err("Duplicate world transform edit".into());
            }
            let source = *objects
                .get(id)
                .ok_or("World change references a missing object")?;
            if transform == source {
                next.remove(cell, *id);
            } else {
                next.transforms.entry(cell).or_default().insert(
                    *id,
                    TransformOverride {
                        value: transform.clone(),
                        source: Some(source.clone()),
                    },
                );
            }
        }
        let mut candidate = base.clone();
        next.apply_to_cell(catalog, cell, &mut candidate)?;
        if let Some(updated) = next.transforms.remove(&cell) {
            self.transforms.insert(cell, updated);
        } else {
            self.transforms.remove(&cell);
        }
        Ok(())
    }

    fn validate_transform(id: u64, transform: &Transform) -> Result<(), String> {
        if id == 0
            || !transform
                .position
                .iter()
                .chain(&transform.rotation)
                .chain(&transform.scale)
                .all(|v| v.is_finite())
            || transform.scale.iter().any(|v| v.abs() < 0.000001)
        {
            return Err("Invalid world transform override".into());
        }
        Ok(())
    }

    /// Merge independent change sets, rejecting conflicting edits before changing either set.
    pub fn merge(&mut self, incoming: &Self, bundle: &crate::WorldBundle) -> Result<(), String> {
        let mut next = self.clone();
        for (&cell, changes) in &incoming.transforms {
            let target = next.transforms.entry(cell).or_default();
            for (&id, change) in changes {
                if target.get(&id).is_some_and(|previous| previous != change) {
                    return Err(format!("Conflicting world changes for object {id}"));
                }
                target.insert(id, change.clone());
            }
        }
        next.write_to(&mut std::io::sink())?;
        next.validate_bundle(bundle)?;
        *self = next;
        Ok(())
    }

    pub fn changed_cells(&self) -> impl Iterator<Item = CellCoord> + '_ {
        self.transforms.keys().copied()
    }

    /// Cells whose overrides or recorded source transforms differ.
    pub fn differing_cells(&self, other: &Self) -> std::collections::BTreeSet<CellCoord> {
        self.changed_cells()
            .chain(other.changed_cells())
            .filter(|cell| self.transforms.get(cell) != other.transforms.get(cell))
            .collect()
    }

    pub fn transform(&self, cell: CellCoord, object: u64) -> Option<&Transform> {
        self.transforms
            .get(&cell)?
            .get(&object)
            .map(|change| &change.value)
    }

    /// Explicitly accept a new base for one cell, validating all overrides together.
    pub fn rebase_cell(
        &mut self,
        catalog: &WorldCellCatalog,
        cell: CellCoord,
        base: &Scene,
    ) -> Result<(), String> {
        let mut next = self.clone();
        if let Some(changes) = next.transforms.get_mut(&cell) {
            let objects: BTreeMap<_, _> =
                base.objects.iter().map(|o| (o.id, &o.transform)).collect();
            for (&id, change) in changes {
                let source = objects
                    .get(&id)
                    .ok_or("World change references a missing object")?;
                Self::validate_transform(id, source)?;
                change.source = Some((*source).clone());
            }
        }
        let mut candidate = base.clone();
        next.apply_to_cell(catalog, cell, &mut candidate)?;
        *self = next;
        Ok(())
    }

    pub fn remove(&mut self, cell: CellCoord, object: u64) -> bool {
        let Some(changes) = self.transforms.get_mut(&cell) else {
            return false;
        };
        let removed = changes.remove(&object).is_some();
        if changes.is_empty() {
            self.transforms.remove(&cell);
        }
        removed
    }

    pub fn validate_catalog(&self, catalog: &WorldCellCatalog) -> Result<(), String> {
        if self
            .transforms
            .keys()
            .any(|&cell| catalog.coverage(cell).is_none())
        {
            return Err("World changes reference an unknown cell".into());
        }
        Ok(())
    }

    /// Apply atomically. Moving ownership or extending catalog bounds requires rebuilding the world.
    pub fn apply_to_cell(
        &self,
        catalog: &WorldCellCatalog,
        cell: CellCoord,
        scene: &mut Scene,
    ) -> Result<(), String> {
        let Some(changes) = self.transforms.get(&cell) else {
            return Ok(());
        };
        let coverage = catalog.coverage(cell).ok_or("Unknown world cell")?;
        let indices: BTreeMap<_, _> = scene
            .objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o.id, i))
            .collect();
        let mut updates = Vec::with_capacity(changes.len());
        for (&id, change) in changes {
            Self::validate_transform(id, &change.value)?;
            let index = *indices
                .get(&id)
                .ok_or("World change references a missing object")?;
            let original = &scene.objects[index].transform;
            if change
                .source
                .as_ref()
                .is_some_and(|source| source != original)
            {
                return Err(format!(
                    "World object {id} changed since the override was recorded"
                ));
            }
            updates.push((index, original.clone(), change.value.clone()));
        }
        for (index, _, value) in &updates {
            scene.objects[*index].transform = value.clone();
        }
        let result = (|| -> Result<(), String> {
            let bounds = WorldSceneCells::coverage_in_cell(scene, catalog.cell_size(), cell)?
                .ok_or("World change references an empty cell")?;
            if (0..2).any(|i| bounds.min[i] < coverage.min[i] || bounds.max[i] > coverage.max[i]) {
                return Err("World change exceeds original cell coverage".into());
            }
            Ok(())
        })();
        if result.is_err() {
            for (index, original, _) in updates {
                scene.objects[index].transform = original;
            }
        }
        result
    }

    pub fn encode(&self) -> Result<String, String> {
        let mut bytes = Vec::new();
        self.write_to(&mut bytes)?;
        String::from_utf8(bytes).map_err(|error| error.to_string())
    }

    /// Write records incrementally in the same format as `encode`.
    pub fn write_to(&self, output: &mut (impl Write + ?Sized)) -> Result<(), String> {
        writeln!(output, "{HEADER}").map_err(|error| error.to_string())?;
        let mut text = String::new();
        for (&cell, changes) in &self.transforms {
            for (&id, change) in changes {
                Self::format_record(&mut text, cell, id, change)?;
                output
                    .write_all(text.as_bytes())
                    .map_err(|error| error.to_string())?;
                text.clear();
            }
        }
        Ok(())
    }

    fn format_record(
        text: &mut String,
        cell: CellCoord,
        id: u64,
        change: &TransformOverride,
    ) -> Result<(), String> {
        fn write_transform(text: &mut String, t: &Transform) -> Result<(), String> {
            for v in t.position.iter().chain(&t.rotation).chain(&t.scale) {
                write!(text, " {v}").map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        text.clear();
        Self::validate_transform(id, &change.value)?;
        write!(text, "transform {} {} {id}", cell.x, cell.z).map_err(|e| e.to_string())?;
        write_transform(text, &change.value)?;
        if let Some(source) = &change.source {
            Self::validate_transform(id, source)?;
            text.push_str(" from");
            write_transform(text, source)?;
        }
        text.push('\n');
        Ok(())
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        Self::decode_reader(text.as_bytes())
    }

    /// Decode one record at a time. Individual records have a bounded length
    /// to reject malformed input without allocating an unbounded line.
    pub fn decode_reader(mut reader: impl BufRead) -> Result<Self, String> {
        Self::decode_reader_until(&mut reader, None).map(|(changes, _)| changes)
    }

    fn decode_reader_until(
        reader: &mut impl BufRead,
        stop: Option<&str>,
    ) -> Result<(Self, bool), String> {
        fn line(reader: &mut impl BufRead, text: &mut String) -> Result<bool, String> {
            text.clear();
            let count = reader
                .take(4097)
                .read_line(text)
                .map_err(|error| error.to_string())?;
            if count > 4096 {
                return Err("World change record is too long".into());
            }
            if text.ends_with('\n') {
                text.pop();
                if text.ends_with('\r') {
                    text.pop();
                }
            }
            Ok(count != 0)
        }
        let mut text = String::new();
        if !line(reader, &mut text)? {
            return Err("Missing world changes header".into());
        }
        let header = text.clone();
        if header != HEADER && header != LEGACY_HEADER {
            return Err("Unsupported world changes".into());
        }
        fn transform(fields: &[&str]) -> Result<Transform, String> {
            if fields.len() != 9 {
                return Err("Invalid transform length".into());
            }
            let n = |i: usize| fields[i].parse::<f32>().map_err(|_| "Invalid transform");
            Ok(Transform {
                position: [n(0)?, n(1)?, n(2)?],
                rotation: [n(3)?, n(4)?, n(5)?],
                scale: [n(6)?, n(7)?, n(8)?],
            })
        }
        let mut result = Self::default();
        while line(reader, &mut text)? {
            if stop == Some(text.as_str()) {
                return Ok((result, true));
            }
            let fields: Vec<_> = text.split_whitespace().collect();
            if fields.len() < 13 || fields[0] != "transform" {
                return Err("Invalid world change".into());
            }
            let cell = CellCoord {
                x: fields[1].parse().map_err(|_| "Invalid cell")?,
                z: fields[2].parse().map_err(|_| "Invalid cell")?,
            };
            let id = fields[3].parse().map_err(|_| "Invalid object ID")?;
            let value = transform(&fields[4..13])?;
            let source = match &fields[13..] {
                [] => None,
                [marker, rest @ ..] if header == HEADER && *marker == "from" => {
                    Some(transform(rest)?)
                }
                _ => return Err("Invalid world change source".into()),
            };
            Self::validate_transform(id, &value)?;
            if let Some(source) = &source {
                Self::validate_transform(id, source)?;
            }
            if result
                .transforms
                .entry(cell)
                .or_default()
                .insert(id, TransformOverride { value, source })
                .is_some()
            {
                return Err("Duplicate world change".into());
            }
        }
        Ok((result, false))
    }

    pub(crate) fn audit_cell(
        &self,
        store: &crate::WorldCellStore,
        catalog: &WorldCellCatalog,
        cell: CellCoord,
    ) -> Result<(), String> {
        if catalog.coverage(cell).is_none() {
            return Err("World changes reference an unknown cell".into());
        }
        let mut scene = store.load(cell)?;
        self.apply_to_cell(catalog, cell, &mut scene)
    }

    /// Inspect every changed cell and collect errors without modifying world files.
    pub fn audit_bundle(&self, bundle: &crate::WorldBundle) -> Vec<WorldChangeIssue> {
        let mut issues = Vec::new();
        for &cell in self.transforms.keys() {
            let result = self.audit_cell(&bundle.store, &bundle.catalog, cell);
            if let Err(error) = result {
                issues.push(WorldChangeIssue { cell, error });
            }
        }
        issues
    }

    /// Check every modified cell against the current world files before starting a session.
    pub fn validate_bundle(&self, bundle: &crate::WorldBundle) -> Result<(), String> {
        self.validate_in(&bundle.store, &bundle.catalog)
    }

    pub(crate) fn validate_in(
        &self,
        store: &crate::WorldCellStore,
        catalog: &WorldCellCatalog,
    ) -> Result<(), String> {
        self.validate_catalog(catalog)?;
        for &cell in self.transforms.keys() {
            self.audit_cell(store, catalog, cell)?;
        }
        Ok(())
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        scene_io::save_with(path, |file| {
            let mut writer = std::io::BufWriter::new(file);
            self.write_to(&mut writer).map_err(std::io::Error::other)?;
            writer.flush()
        })
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        Self::decode_reader(std::io::BufReader::new(file))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{StreamConfig, StreamedWorld, WorldBundle};
    use gana_core::SceneObject;
    use std::time::{Duration, Instant, SystemTime};

    #[test]
    fn streamed_world_changes_exceed_former_aggregate_limits() {
        let value = Transform {
            position: [0.12345679; 3],
            rotation: [0.12345679; 3],
            scale: [0.12345679; 3],
        };
        let mut changes = WorldChanges::default();
        let cell = changes
            .transforms
            .entry(CellCoord { x: 0, z: 0 })
            .or_default();
        for id in 1..=100_001 {
            cell.insert(
                id,
                TransformOverride {
                    value: value.clone(),
                    source: Some(value.clone()),
                },
            );
        }
        let mut bytes = Vec::new();
        changes.write_to(&mut bytes).unwrap();
        assert!(bytes.len() > 16 * 1024 * 1024);
        let decoded = WorldChanges::decode_reader(std::io::Cursor::new(bytes)).unwrap();
        assert!(decoded == changes);
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Origin".into(),
                transform: Transform::default(),
            }],
            ..Default::default()
        };
        let catalog = WorldSceneCells::split(&scene, 10.)
            .unwrap()
            .catalog()
            .unwrap();
        let payload = crate::save_game::GamePayload::new(42, &changes, &catalog, None).unwrap();
        let mut encoded = Vec::new();
        payload.write_to(&mut encoded).unwrap();
        assert_eq!(payload.len(), encoded.len() as u64);
        let mut reader = std::io::BufReader::with_capacity(31, encoded.as_slice());
        let (restored, behavior) =
            crate::save_game::read_game_payload(&mut reader, 42, &catalog).unwrap();
        assert!(restored == changes);
        assert!(behavior.is_none());
        assert!(
            crate::save_game::read_game_payload(&mut encoded.as_slice(), 43, &catalog).is_err()
        );
        assert!(crate::save_game::read_game_payload(
            &mut &encoded[..encoded.len() - 1],
            42,
            &catalog
        )
        .is_err());
        let malformed = format!("{HEADER}\n{}\n", "x".repeat(4097));
        assert!(WorldChanges::decode(&malformed).is_err());
    }

    #[test]
    #[ignore = "synthetic serialization benchmark, run in release mode"]
    fn world_patch_streaming_benchmark() {
        use std::{hint::black_box, time::Instant};
        let mut changes = WorldChanges::default();
        let cell = changes
            .transforms
            .entry(CellCoord { x: 0, z: 0 })
            .or_default();
        for id in 1..=100_000 {
            cell.insert(
                id,
                TransformOverride {
                    value: Transform::default(),
                    source: None,
                },
            );
        }
        let patch = WorldChangePatch::between(&WorldChanges::default(), &changes);
        let start = Instant::now();
        let text = black_box(&patch).encode().unwrap();
        let materialized = start.elapsed();
        let start = Instant::now();
        black_box(&patch).write_to(&mut std::io::sink()).unwrap();
        println!(
            "100,000 patch records, {} bytes: encode {:?}, stream to sink {:?}",
            text.len(),
            materialized,
            start.elapsed()
        );
    }

    #[test]
    #[ignore = "synthetic checkpoint IO benchmark, run in release mode"]
    fn game_payload_streaming_read_benchmark() {
        use std::{hint::black_box, io::Write as _, time::Instant};
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Origin".into(),
                transform: Transform::default(),
            }],
            ..Default::default()
        };
        let catalog = WorldSceneCells::split(&scene, 10.)
            .unwrap()
            .catalog()
            .unwrap();
        let mut changes = WorldChanges::default();
        let cell = changes
            .transforms
            .entry(CellCoord { x: 0, z: 0 })
            .or_default();
        for id in 1..=100_000 {
            cell.insert(
                id,
                TransformOverride {
                    value: Transform::default(),
                    source: Some(Transform::default()),
                },
            );
        }
        let path =
            std::env::temp_dir().join(format!("gana-game-read-bench-{}.tmp", std::process::id()));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let mut writer = std::io::BufWriter::new(&mut file);
        crate::save_game::GamePayload::new(42, &changes, &catalog, None)
            .unwrap()
            .write_to(&mut writer)
            .unwrap();
        writer.flush().unwrap();
        drop(writer);
        drop(file);
        for streamed in [false, true] {
            let start = Instant::now();
            let decoded = if streamed {
                let mut reader = std::io::BufReader::new(std::fs::File::open(&path).unwrap());
                crate::save_game::read_game_payload(&mut reader, 42, &catalog)
                    .unwrap()
                    .0
            } else {
                let text = std::fs::read_to_string(&path).unwrap();
                crate::save_game::read_game_payload(&mut text.as_bytes(), 42, &catalog)
                    .unwrap()
                    .0
            };
            assert!(black_box(&decoded) == &changes);
            println!(
                "streamed={streamed}: 100,000 records in {:?}",
                start.elapsed()
            );
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn cross_cell_history_is_atomic_and_detects_conflicts() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-cross-cell-{nonce}"));
        let scene = Scene {
            objects: [[1., 0., 1.], [21., 0., 1.]]
                .into_iter()
                .enumerate()
                .map(|(i, position)| SceneObject {
                    id: i as u64 + 1,
                    parent: None,
                    mesh: None,
                    material: None,
                    name: format!("Object {i}"),
                    transform: Transform {
                        position,
                        ..Default::default()
                    },
                })
                .collect(),
            ..Default::default()
        };
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let first = CellCoord { x: 0, z: 0 };
        let second = CellCoord { x: 2, z: 0 };
        let moved = Transform {
            position: [1., 3., 1.],
            ..Default::default()
        };
        let second_moved = Transform {
            position: [21., 3., 1.],
            ..Default::default()
        };
        let mut changes = WorldChanges::default();
        let mut history = WorldChangeHistory::new(4).unwrap();
        let empty = changes.encode().unwrap();
        assert!(history
            .set_world_transforms(
                &mut changes,
                &bundle,
                &[(first, 1, moved.clone()), (second, 999, moved.clone())]
            )
            .is_err());
        assert_eq!(changes.encode().unwrap(), empty);
        assert_eq!(history.depths(), (0, 0));
        history
            .set_world_transforms(
                &mut changes,
                &bundle,
                &[(first, 1, moved.clone()), (second, 2, second_moved.clone())],
            )
            .unwrap();
        assert_eq!(history.depths(), (1, 0));
        {
            let mut clear_changes = changes.clone();
            let mut clear_history = history.clone();
            let before_clear = clear_changes.encode().unwrap();
            assert!(clear_history
                .clear_world_transforms(&mut clear_changes, &bundle, &[(first, 1), (second, 999)])
                .is_err());
            assert_eq!(clear_changes.encode().unwrap(), before_clear);
            assert!(clear_history
                .clear_world_transforms(&mut clear_changes, &bundle, &[(first, 1), (first, 1)])
                .is_err());
            clear_history
                .clear_world_transforms(&mut clear_changes, &bundle, &[(first, 1), (second, 2)])
                .unwrap();
            assert!(
                clear_changes.transform(first, 1).is_none()
                    && clear_changes.transform(second, 2).is_none()
            );
            assert!(clear_history.undo(&mut clear_changes, &bundle).unwrap());
            assert_eq!(clear_changes.encode().unwrap(), before_clear);
            assert!(clear_history.redo(&mut clear_changes, &bundle).unwrap());
            assert!(clear_changes.transform(first, 1).is_none());
            assert!(clear_history.undo(&mut clear_changes, &bundle).unwrap());
        }
        let edited = changes.encode().unwrap();
        let patch = WorldChangePatch::between(&WorldChanges::default(), &changes);
        assert_eq!(patch.len(), 2);
        let patch_file = root.join("exchange.patch");
        patch.save(&patch_file).unwrap();
        let patch = WorldChangePatch::load(&patch_file).unwrap();
        let mut replica = WorldChanges::default();
        let mut validation = crate::WorldPatchValidation::start(&bundle, &replica, &patch).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let prepared = loop {
            if let Some(result) = validation.poll() {
                break result.unwrap();
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        };
        assert_eq!(validation.progress(), (2, 2));
        assert_eq!(prepared.changes().encode().unwrap(), edited);
        let mut layers = crate::WorldChangeLayers::new(WorldChanges::default(), &bundle).unwrap();
        layers
            .push(
                crate::WorldChangeLayer::new(1, "Placement".into(), patch.clone()).unwrap(),
                &bundle,
            )
            .unwrap();
        let mut upper = changes.clone();
        let first_base = bundle.store.load(first).unwrap();
        upper
            .set_transform(
                &bundle.catalog,
                first,
                &first_base,
                1,
                Transform {
                    position: [1., 6., 1.],
                    ..Default::default()
                },
            )
            .unwrap();
        let upper_patch = WorldChangePatch::between(&changes, &upper);
        let adjustment = crate::WorldChangeLayer::new(2, "Adjustment".into(), upper_patch).unwrap();
        assert!(layers.insert(0, adjustment.clone(), &bundle).is_err());
        assert!(layers.insert(2, adjustment.clone(), &bundle).is_err());
        layers.insert(1, adjustment, &bundle).unwrap();
        let resolved = layers.resolved().encode().unwrap();
        layers.rename(1, "Placement revised".into()).unwrap();
        assert!(layers.rename(1, "\n".into()).is_err());
        assert!(layers.replace_patch(1, patch.inverse(), &bundle).is_err());
        assert_eq!(layers.layers()[0].name(), "Placement revised");
        let mut batch = layers.clone();
        batch
            .apply_edits(
                &[
                    crate::WorldLayerEdit::SetEnabled {
                        id: 1,
                        enabled: false,
                    },
                    crate::WorldLayerEdit::SetEnabled {
                        id: 2,
                        enabled: false,
                    },
                ],
                &bundle,
            )
            .unwrap();
        assert_eq!(batch.resolved().encode().unwrap(), empty);
        batch
            .apply_edits(
                &[
                    crate::WorldLayerEdit::SetEnabled {
                        id: 2,
                        enabled: true,
                    },
                    crate::WorldLayerEdit::SetEnabled {
                        id: 1,
                        enabled: true,
                    },
                ],
                &bundle,
            )
            .unwrap();
        assert_eq!(batch.resolved().encode().unwrap(), resolved);
        assert!(batch
            .apply_edits(
                &[
                    crate::WorldLayerEdit::Rename {
                        id: 1,
                        name: "Discarded".into()
                    },
                    crate::WorldLayerEdit::Remove { id: 1 },
                ],
                &bundle
            )
            .is_err());
        assert_eq!(batch.layers()[0].name(), "Placement revised");
        let mut job = crate::WorldLayerValidation::start(
            &bundle,
            &layers,
            vec![
                crate::WorldLayerEdit::SetEnabled {
                    id: 1,
                    enabled: false,
                },
                crate::WorldLayerEdit::SetEnabled {
                    id: 2,
                    enabled: false,
                },
            ],
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let prepared = loop {
            if let Some(result) = job.poll() {
                break result.unwrap();
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        };
        assert_eq!(job.progress(), (2, 2));
        assert_eq!(prepared.layers().resolved().encode().unwrap(), empty);
        let mut stale = layers.clone();
        stale.rename(1, "Changed".into()).unwrap();
        let mut stale_job = crate::WorldLayerValidation::start(
            &bundle,
            &layers,
            vec![crate::WorldLayerEdit::SetEnabled {
                id: 2,
                enabled: false,
            }],
        )
        .unwrap();
        let stale_result = loop {
            if let Some(result) = stale_job.poll() {
                break result.unwrap();
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        };
        assert!(stale.commit_prepared(stale_result).is_err());
        let mut committed = layers.clone();
        committed.commit_prepared(prepared).unwrap();
        assert_eq!(committed.resolved().encode().unwrap(), empty);
        job.join().unwrap();
        stale_job.join().unwrap();
        let mut history_layers = layers.clone();
        let mut layer_history = crate::WorldLayerHistory::new(2, 1024 * 1024).unwrap();
        let edits = [
            crate::WorldLayerEdit::SetEnabled {
                id: 1,
                enabled: false,
            },
            crate::WorldLayerEdit::SetEnabled {
                id: 2,
                enabled: false,
            },
        ];
        layer_history
            .apply(&mut history_layers, &edits, &bundle)
            .unwrap();
        assert_eq!(layer_history.depths(), (1, 0));
        assert!(layer_history.undo(&mut history_layers, &bundle).unwrap());
        assert_eq!(history_layers.resolved().encode().unwrap(), resolved);
        assert!(layer_history.redo(&mut history_layers, &bundle).unwrap());
        history_layers.rename(1, "External".into()).unwrap();
        assert!(layer_history.undo(&mut history_layers, &bundle).is_err());
        assert_eq!(layer_history.depths(), (1, 0));
        let mut tiny_history = crate::WorldLayerHistory::new(1, 1).unwrap();
        let mut untouched = layers.clone();
        assert!(tiny_history.apply(&mut untouched, &edits, &bundle).is_err());
        assert_eq!(untouched.resolved().encode().unwrap(), resolved);
        assert!(layers.set_enabled(1, false, &bundle).is_err());
        assert!(layers.move_to(2, 0, &bundle).is_err());
        assert!(layers.remove(1, &bundle).is_err());
        assert_eq!(layers.resolved().encode().unwrap(), resolved);
        layers.set_enabled(2, false, &bundle).unwrap();
        layers.set_enabled(1, false, &bundle).unwrap();
        assert_eq!(layers.resolved().encode().unwrap(), empty);
        layers.set_enabled(1, true, &bundle).unwrap();
        let layers_path = root.join("world.layers");
        layers.save(&layers_path).unwrap();
        let restored = crate::WorldChangeLayers::load(&layers_path, &bundle).unwrap();
        let mut baked = restored.clone();
        assert!(baked.bake_prefix(2, &bundle).is_err());
        baked.bake_prefix(1, &bundle).unwrap();
        assert_eq!(baked.layers().len(), 1);
        assert_eq!(
            baked.resolved().encode().unwrap(),
            restored.resolved().encode().unwrap()
        );
        assert!(!baked.layers()[0].enabled());
        assert_eq!(restored.layers().len(), 2);
        assert!(!restored.layers()[1].enabled());
        assert_eq!(
            restored.resolved().encode().unwrap(),
            changes.encode().unwrap()
        );
        let document = layers.encode().unwrap();
        assert!(
            crate::WorldChangeLayers::decode(&document[..document.len() - 1], &bundle).is_err()
        );
        assert!(crate::WorldChangeLayers::decode(&(document + "extra"), &bundle).is_err());
        layers.remove(2, &bundle).unwrap();
        validation.join().unwrap();
        replica.apply_patch(&patch, &bundle).unwrap();
        let mut conflict = crate::WorldPatchValidation::start(&bundle, &replica, &patch).unwrap();
        loop {
            if let Some(result) = conflict.poll() {
                assert!(result.is_err());
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        conflict.join().unwrap();
        assert_eq!(replica.encode().unwrap(), edited);
        assert!(replica.apply_patch(&patch, &bundle).is_err());
        assert_eq!(replica.encode().unwrap(), edited);
        replica.apply_patch(&patch.inverse(), &bundle).unwrap();
        assert!(WorldChangePatch::between(&replica, &WorldChanges::default()).is_empty());
        assert!(history.undo(&mut changes, &bundle).unwrap());
        assert_eq!(changes.encode().unwrap(), empty);
        assert!(history.redo(&mut changes, &bundle).unwrap());
        assert_eq!(changes.encode().unwrap(), edited);
        let base = bundle.store.load(second).unwrap();
        changes
            .set_transform(
                &bundle.catalog,
                second,
                &base,
                2,
                Transform {
                    position: [21., 4., 1.],
                    ..Default::default()
                },
            )
            .unwrap();
        let conflicting = changes.encode().unwrap();
        assert!(history.undo(&mut changes, &bundle).is_err());
        assert_eq!(changes.encode().unwrap(), conflicting);
        assert_eq!(history.depths(), (1, 0));
        let mut live = StreamedWorld::new(
            WorldBundle::open(&root).unwrap(),
            StreamConfig {
                load_distance: 0.,
                unload_distance: 0.,
                max_resident: 1,
                max_in_flight: 1,
            },
        )
        .unwrap();
        let mut live_history = WorldChangeHistory::new(4).unwrap();
        let empty_layers = crate::WorldChangeLayers::new(WorldChanges::default(), &bundle).unwrap();
        live.replace_world_layers(&empty_layers, &layers, &mut live_history)
            .unwrap();
        assert_eq!(
            live.persistent_changes().unwrap().encode().unwrap(),
            layers.resolved().encode().unwrap()
        );
        assert!(live
            .replace_world_layers(&empty_layers, &layers, &mut live_history)
            .is_err());
        live.replace_world_layers(&layers, &empty_layers, &mut live_history)
            .unwrap();
        let mut live_layers = empty_layers.clone();
        let mut layer_job = crate::WorldLayerValidation::start(
            &bundle,
            &live_layers,
            vec![crate::WorldLayerEdit::Insert {
                index: 0,
                layer: layers.layers()[0].clone(),
            }],
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let prepared_layers = loop {
            if let Some(result) = layer_job.poll() {
                break result.unwrap();
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        };
        live.install_prepared_layers(&mut live_layers, prepared_layers, &mut live_history)
            .unwrap();
        assert_eq!(
            live_layers.resolved().encode().unwrap(),
            layers.resolved().encode().unwrap()
        );
        assert_eq!(
            live.persistent_changes().unwrap().encode().unwrap(),
            layers.resolved().encode().unwrap()
        );
        layer_job.join().unwrap();
        let mut live_layer_history = crate::WorldLayerHistory::new(4, 1024 * 1024).unwrap();
        live.edit_world_layers(
            &mut live_layers,
            &mut live_layer_history,
            &mut live_history,
            &[crate::WorldLayerEdit::SetEnabled {
                id: 1,
                enabled: false,
            }],
        )
        .unwrap();
        assert!(live
            .undo_world_layers(&mut live_layers, &mut live_layer_history, &mut live_history)
            .unwrap());
        assert!(live
            .redo_world_layers(&mut live_layers, &mut live_layer_history, &mut live_history)
            .unwrap());
        assert!(live
            .undo_world_layers(&mut live_layers, &mut live_layer_history, &mut live_history)
            .unwrap());

        live.replace_world_layers(&live_layers, &empty_layers, &mut live_history)
            .unwrap();
        live.edit_world_transforms(&mut live_history, &[(first, 1, moved.clone())])
            .unwrap();
        live.update([1., 1.]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !live.cells().contains_key(&first) {
            assert!(live.update([1., 1.]).unwrap().failed.is_empty());
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(
            live.cells()[&first]
                .objects
                .iter()
                .find(|o| o.id == 1)
                .unwrap()
                .transform,
            moved
        );
        assert!(live.undo_world_edit(&mut live_history).unwrap());
        assert_eq!(live_history.depths(), (0, 1));
        assert!(live.redo_world_edit(&mut live_history).unwrap());
        assert_eq!(live_history.depths(), (1, 0));
        assert_eq!(
            live.cells()[&first]
                .objects
                .iter()
                .find(|o| o.id == 1)
                .unwrap()
                .transform,
            moved
        );
        let original_base = bundle.store.load(first).unwrap();
        let mut changed_base = original_base.clone();
        changed_base
            .objects
            .iter_mut()
            .find(|o| o.id == 1)
            .unwrap()
            .transform
            .position[1] = 8.;
        bundle.store.save(first, &changed_base).unwrap();
        assert!(live.undo_world_edit(&mut live_history).is_err());
        assert_eq!(live_history.depths(), (1, 0));
        assert_eq!(
            live.cells()[&first]
                .objects
                .iter()
                .find(|o| o.id == 1)
                .unwrap()
                .transform,
            moved
        );
        bundle.store.save(first, &original_base).unwrap();
        assert!(live
            .edit_world_transforms(&mut live_history, &[(second, 999, moved)])
            .is_err());
        assert_eq!(live_history.depths(), (1, 0));
        live.edit_world_transforms(&mut live_history, &[(second, 2, second_moved)])
            .unwrap();
        let second_base = bundle.store.load(second).unwrap();
        let mut damaged_second = second_base.clone();
        damaged_second
            .objects
            .iter_mut()
            .find(|o| o.id == 2)
            .unwrap()
            .transform
            .position[1] = 9.;
        bundle.store.save(second, &damaged_second).unwrap();
        // An unrelated cell does not need to be read for a live edit.
        let first_again = Transform {
            position: [1., 5., 1.],
            ..Default::default()
        };
        live.edit_world_transforms(&mut live_history, &[(first, 1, first_again)])
            .unwrap();
        assert!(live.undo_world_edit(&mut live_history).unwrap());
        assert!(live.undo_world_edit(&mut live_history).unwrap());
        assert!(live.redo_world_edit(&mut live_history).is_err());
        bundle.store.save(second, &second_base).unwrap();
        assert!(live.redo_world_edit(&mut live_history).unwrap());
        let saved = root.join("session.changes");
        let invalid = root.join("invalid.changes");
        live.save_changes(&saved).unwrap();
        let saved_bytes = live.persistent_changes().unwrap().encode().unwrap();
        std::fs::write(&invalid, "invalid").unwrap();
        let depths = live_history.depths();
        assert!(live.load_changes(&invalid, &mut live_history).is_err());
        assert_eq!(live_history.depths(), depths);
        live.edit_world_transforms(
            &mut live_history,
            &[(
                first,
                1,
                Transform {
                    position: [1., 6., 1.],
                    ..Default::default()
                },
            )],
        )
        .unwrap();
        live.load_changes(&saved, &mut live_history).unwrap();
        assert_eq!(live_history.depths(), (0, 0));
        assert_eq!(
            live.persistent_changes().unwrap().encode().unwrap(),
            saved_bytes
        );
        assert!(!live.undo_world_edit(&mut live_history).unwrap());
        live.clear_world_transforms(&mut live_history, &[(first, 1)])
            .unwrap();
        assert!(live
            .persistent_changes()
            .is_none_or(|changes| changes.transform(first, 1).is_none()));
        assert!(live.undo_world_edit(&mut live_history).unwrap());
        assert_eq!(
            live.persistent_changes().unwrap().encode().unwrap(),
            saved_bytes
        );
        let prior = live.persistent_changes().unwrap().clone();
        let mut remote = prior.clone();
        let first_base = bundle.store.load(first).unwrap();
        remote
            .set_transform(
                &bundle.catalog,
                first,
                &first_base,
                1,
                Transform {
                    position: [1., 7., 1.],
                    ..Default::default()
                },
            )
            .unwrap();
        let incoming = WorldChangePatch::between(&prior, &remote);
        let prepare = || {
            let mut job = crate::WorldPatchValidation::start(&bundle, &prior, &incoming).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            let result = loop {
                if let Some(result) = job.poll() {
                    break result.unwrap();
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            };
            job.join().unwrap();
            result
        };
        let stale = prepare();
        live.edit_world_transforms(
            &mut live_history,
            &[(
                first,
                1,
                Transform {
                    position: [1., 8., 1.],
                    ..Default::default()
                },
            )],
        )
        .unwrap();
        assert!(live
            .apply_world_patch(&incoming, &mut live_history)
            .is_err());
        assert_eq!(live_history.depths(), (1, 0));
        assert!(live
            .install_prepared_patch(stale, &mut live_history)
            .is_err());
        assert_eq!(live_history.depths(), (1, 0));
        assert!(live.undo_world_edit(&mut live_history).unwrap());
        live.install_prepared_patch(prepare(), &mut live_history)
            .unwrap();
        assert_eq!(live_history.depths(), (0, 0));
        assert_eq!(
            live.persistent_changes().unwrap().encode().unwrap(),
            remote.encode().unwrap()
        );
        live.apply_world_patch(&incoming.inverse(), &mut live_history)
            .unwrap();
        assert_eq!(
            live.persistent_changes().unwrap().encode().unwrap(),
            prior.encode().unwrap()
        );
        live.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn persistent_transforms_survive_streaming_and_reject_unsafe_moves() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-world-changes-{nonce}"));
        let scene = Scene {
            objects: [[1., 0., 1.], [8., 0., 8.], [21., 0., 1.]]
                .into_iter()
                .enumerate()
                .map(|(i, position)| SceneObject {
                    id: i as u64 + 1,
                    parent: None,
                    mesh: None,
                    material: None,
                    name: format!("Object {i}"),
                    transform: Transform {
                        position,
                        ..Default::default()
                    },
                })
                .collect(),
            ..Default::default()
        };
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let first = CellCoord { x: 0, z: 0 };
        let base = bundle.store.load(first).unwrap();
        let mut changes = WorldChanges::default();
        let moved = Transform {
            position: [2., 3., 2.],
            ..Default::default()
        };
        changes
            .set_transform(&bundle.catalog, first, &base, 1, moved.clone())
            .unwrap();
        let before = changes.encode().unwrap();
        let invalid = Transform {
            position: [12., 0., 1.],
            ..Default::default()
        };
        assert!(changes
            .set_transform(&bundle.catalog, first, &base, 1, invalid)
            .is_err());
        assert_eq!(changes.encode().unwrap(), before);
        let outside =
            WorldChanges::decode("gana-world-changes 2\ntransform 0 0 1 50 0 1 0 0 0 1 1 1\n")
                .unwrap();
        let mut rolled_back = base.clone();
        assert!(outside
            .apply_to_cell(&bundle.catalog, first, &mut rolled_back)
            .is_err());
        assert_eq!(rolled_back, base);
        let mut changed_source = base.clone();
        changed_source
            .objects
            .iter_mut()
            .find(|o| o.id == 1)
            .unwrap()
            .transform
            .position[1] = 1.;
        let original_source = changed_source.clone();
        assert!(changes
            .apply_to_cell(&bundle.catalog, first, &mut changed_source)
            .is_err());
        assert_eq!(changed_source, original_source);
        let mut rebased = changes.clone();
        rebased
            .rebase_cell(&bundle.catalog, first, &changed_source)
            .unwrap();
        rebased
            .apply_to_cell(&bundle.catalog, first, &mut changed_source)
            .unwrap();
        assert_eq!(
            changed_source
                .objects
                .iter()
                .find(|o| o.id == 1)
                .unwrap()
                .transform,
            moved
        );
        assert_eq!(rebased.changed_cells().collect::<Vec<_>>(), [first]);
        assert_eq!(rebased.transform(first, 1), Some(&moved));
        changes.validate_bundle(&bundle).unwrap();
        let invalid_cells = WorldChanges::decode("gana-world-changes 2\ntransform 99 0 8 1 0 1 0 0 0 1 1 1\ntransform 98 0 9 1 0 1 0 0 0 1 1 1\n").unwrap();
        let issues = invalid_cells.audit_bundle(&bundle);
        let mut audit = crate::WorldChangeAudit::start(&bundle, &invalid_cells).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let background_issues = loop {
            if let Some(result) = audit.poll() {
                break result.unwrap();
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        };
        assert_eq!(background_issues, issues);
        assert_eq!(audit.progress(), (2, 2));
        assert!(audit.poll().is_none());
        audit.join().unwrap();
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].cell.x, 98);
        assert_eq!(issues[1].cell.x, 99);
        let mut grouped = WorldChanges::default();
        let mut group_history = WorldChangeHistory::new(2).unwrap();
        let second_move = Transform {
            position: [8., 2., 8.],
            ..Default::default()
        };
        group_history
            .set_transforms(
                &mut grouped,
                &bundle,
                first,
                &[(1, moved.clone()), (2, second_move.clone())],
            )
            .unwrap();
        assert_eq!(group_history.depths(), (1, 0));
        assert!(group_history.undo(&mut grouped, &bundle).unwrap());
        assert_eq!(group_history.depths(), (0, 1));
        assert!(grouped.transform(first, 1).is_none() && grouped.transform(first, 2).is_none());
        assert!(group_history.redo(&mut grouped, &bundle).unwrap());
        assert_eq!(group_history.depths(), (1, 0));
        assert_eq!(grouped.transform(first, 2), Some(&second_move));
        let grouped_before = grouped.encode().unwrap();
        assert!(group_history
            .set_transforms(
                &mut grouped,
                &bundle,
                first,
                &[(1, moved.clone()), (1, second_move)]
            )
            .is_err());
        assert_eq!(grouped.encode().unwrap(), grouped_before);
        let mut history = WorldChangeHistory::new(2).unwrap();
        let mut historical = WorldChanges::default();
        history
            .set_transform(&mut historical, &bundle, first, 1, moved.clone())
            .unwrap();
        assert!(history.undo(&mut historical, &bundle).unwrap());
        assert!(historical.transform(first, 1).is_none());
        assert!(history.redo(&mut historical, &bundle).unwrap());
        assert_eq!(historical.transform(first, 1), Some(&moved));
        historical
            .set_transform(
                &bundle.catalog,
                first,
                &base,
                1,
                Transform {
                    position: [2., 4., 2.],
                    ..Default::default()
                },
            )
            .unwrap();
        let before_undo = historical.encode().unwrap();
        assert!(history.undo(&mut historical, &bundle).is_err());
        assert_eq!(historical.encode().unwrap(), before_undo);
        let mut independent = WorldChanges::default();
        let second = Transform {
            position: [8., 2., 8.],
            ..Default::default()
        };
        independent
            .set_transform(&bundle.catalog, first, &base, 2, second.clone())
            .unwrap();
        let mut combined = changes.clone();
        combined.merge(&independent, &bundle).unwrap();
        assert_eq!(combined.transform(first, 2), Some(&second));
        let mut conflicting_base = base.clone();
        conflicting_base
            .objects
            .iter_mut()
            .find(|o| o.id == 2)
            .unwrap()
            .transform
            .position[1] = 7.;
        let unchanged = conflicting_base.clone();
        assert!(combined
            .apply_to_cell(&bundle.catalog, first, &mut conflicting_base)
            .is_err());
        assert_eq!(conflicting_base, unchanged);
        let mut conflicting = WorldChanges::default();
        conflicting
            .set_transform(
                &bundle.catalog,
                first,
                &base,
                1,
                Transform {
                    position: [1., 9., 1.],
                    ..Default::default()
                },
            )
            .unwrap();
        let combined_before = combined.encode().unwrap();
        assert!(combined.merge(&conflicting, &bundle).is_err());
        assert_eq!(combined.encode().unwrap(), combined_before);
        let legacy =
            WorldChanges::decode("gana-world-changes 1\ntransform 0 0 1 2 3 2 0 0 0 1 1 1\n")
                .unwrap();
        let mut legacy_base = base.clone();
        legacy
            .apply_to_cell(&bundle.catalog, first, &mut legacy_base)
            .unwrap();
        assert!(WorldChanges::decode(
            "gana-world-changes 1\ntransform 0 0 1 NaN 0 0 0 0 0 1 1 1\n"
        )
        .is_err());
        let path = root.join("changes.gana-world-changes");
        changes.save(&path).unwrap();
        let loaded = WorldChanges::load(&path).unwrap();
        assert_eq!(loaded.encode().unwrap(), before);
        let mut world = StreamedWorld::with_changes_and_budgets(
            bundle,
            StreamConfig {
                load_distance: 0.,
                unload_distance: 0.,
                max_resident: 1,
                max_in_flight: 1,
            },
            loaded,
            Some(1024 * 1024),
            Some(1024 * 1024),
        )
        .unwrap();
        for (observer, expected) in [
            ([1., 1.], first),
            ([21., 1.], CellCoord { x: 2, z: 0 }),
            ([1., 1.], first),
        ] {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !world.cells().contains_key(&expected) {
                let update = world.update(observer).unwrap();
                assert!(update.failed.is_empty(), "{:?}", update.failed);
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            if expected == first {
                assert_eq!(
                    world.cells()[&first]
                        .objects
                        .iter()
                        .find(|o| o.id == 1)
                        .unwrap()
                        .transform,
                    moved
                );
            }
        }
        world.replace_changes(WorldChanges::default()).unwrap();
        assert_eq!(
            world.cells()[&first]
                .objects
                .iter()
                .find(|o| o.id == 1)
                .unwrap()
                .transform,
            base.objects.iter().find(|o| o.id == 1).unwrap().transform
        );
        world.replace_changes(changes.clone()).unwrap();
        assert_eq!(
            world.cells()[&first]
                .objects
                .iter()
                .find(|o| o.id == 1)
                .unwrap()
                .transform,
            moved
        );
        assert!(world.replace_changes(invalid_cells).is_err());
        assert_eq!(
            world.cells()[&first]
                .objects
                .iter()
                .find(|o| o.id == 1)
                .unwrap()
                .transform,
            moved
        );
        let disk = WorldBundle::open(&root).unwrap();
        let mut edited = disk.store.load(first).unwrap();
        edited
            .objects
            .iter_mut()
            .find(|o| o.id == 1)
            .unwrap()
            .transform
            .position[1] = 9.;
        disk.store.save(first, &edited).unwrap();
        assert!(world.replace_changes(WorldChanges::default()).is_err());
        assert_eq!(
            world.cells()[&first]
                .objects
                .iter()
                .find(|o| o.id == 1)
                .unwrap()
                .transform,
            moved
        );
        disk.store.save(first, &base).unwrap();
        world.shutdown().unwrap();

        let bundle = WorldBundle::open(&root).unwrap();
        let config = StreamConfig {
            load_distance: 0.,
            unload_distance: 0.,
            max_resident: 1,
            max_in_flight: 1,
        };
        let mut pending = StreamedWorld::with_changes(bundle, config, changes).unwrap();
        pending.update([1., 1.]).unwrap();
        pending.replace_changes(WorldChanges::default()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !pending.cells().contains_key(&first) {
            assert!(pending.update([1., 1.]).unwrap().failed.is_empty());
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(
            pending.cells()[&first]
                .objects
                .iter()
                .find(|o| o.id == 1)
                .unwrap()
                .transform,
            base.objects.iter().find(|o| o.id == 1).unwrap().transform
        );
        assert!(pending.stream_metrics().cancelled >= 1);
        pending.shutdown().unwrap();
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
