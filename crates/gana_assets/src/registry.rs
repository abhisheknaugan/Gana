//! Persistent source identities and dependency relationships for project content.
//! Paths are portable project-relative names. Filesystem resolution is the caller's responsibility.
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{BufRead, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;

#[path = "registry_disk.rs"]
mod disk;
pub use disk::DiskDependencyIndex;
#[path = "registry_shared.rs"]
mod shared;
pub use shared::SharedMap;

const HEADER: &str = "gana-asset-registry 1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AssetId(u64);

impl AssetId {
    pub fn from_value(value: u64) -> Result<Self, String> {
        if value == 0 {
            return Err("Asset ID cannot be zero".into());
        }
        Ok(Self(value))
    }

    pub fn value(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryAsset {
    source: String,
    dependencies: Arc<BTreeSet<AssetId>>,
}

fn shared_dependencies(dependencies: BTreeSet<AssetId>) -> Arc<BTreeSet<AssetId>> {
    static EMPTY: std::sync::OnceLock<Arc<BTreeSet<AssetId>>> = std::sync::OnceLock::new();
    if dependencies.is_empty() {
        Arc::clone(EMPTY.get_or_init(|| Arc::new(BTreeSet::new())))
    } else {
        Arc::new(dependencies)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryInspection {
    pub source: AssetId,
    /// Declared dependencies that could not be read. Their IDs remain tracked.
    pub unavailable: Vec<(String, String)>,
}

impl RegistryAsset {
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn dependencies(&self) -> &BTreeSet<AssetId> {
        &self.dependencies
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetRegistry {
    assets: SharedMap<AssetId, RegistryAsset>,
    paths: SharedMap<String, AssetId>,
    // Derived from dependencies and rebuilt on decode. Keep queries proportional
    // to the affected subgraph instead of scanning every project edge.
    dependents: SharedMap<AssetId, Arc<BTreeSet<AssetId>>>,
    last_id: u64,
}

fn path_key(path: &str) -> Result<String, String> {
    if path.is_empty()
        || path.len() > 1024
        || path
            .chars()
            .any(|c| c.is_control() || c == '\\' || c == ':')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err("Expected a portable project-relative asset path".into());
    }
    Ok(path.to_ascii_lowercase())
}

impl AssetRegistry {
    /// Export a read-only, independently queryable dependency snapshot.
    pub fn save_dependency_index(&self, path: &Path) -> Result<(), String> {
        disk::save(self, path)
    }

    pub fn assets(&self) -> &SharedMap<AssetId, RegistryAsset> {
        &self.assets
    }

    pub fn find(&self, path: &str) -> Result<Option<AssetId>, String> {
        Ok(self.paths.get(&path_key(path)?).copied())
    }

    /// Index a glTF source and its declared local files as one transaction.
    /// Existing identities are retained. Missing files remain visible in the graph.
    pub fn index_gltf(&mut self, root: &Path, source: &str) -> Result<RegistryInspection, String> {
        self.index_with(root, source, super::inspect_gltf_dependencies, true)
    }

    /// Index a supported model and its external files as one transaction.
    pub fn index_model(&mut self, root: &Path, source: &str) -> Result<RegistryInspection, String> {
        let obj = Path::new(source)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("obj"));
        self.index_with(root, source, super::inspect_model_dependencies, !obj)
    }

    /// Index a model and report whether registry contents changed.
    /// Only the previous source dependencies are copied.
    pub fn index_model_with_change(
        &mut self,
        root: &Path,
        source: &str,
    ) -> Result<(RegistryInspection, bool), String> {
        let previous_id = self.find(source)?;
        let previous_dependencies = previous_id.map(|id| self.assets[&id].dependencies.clone());
        let previous_last_id = self.last_id;
        let inspection = self.index_model(root, source)?;
        let changed = self.last_id != previous_last_id
            || previous_id != Some(inspection.source)
            || previous_dependencies.as_ref()
                != Some(&self.assets[&inspection.source].dependencies);
        Ok((inspection, changed))
    }

    /// Hash the saved file without loading its registry into memory.
    pub fn file_fingerprint(path: &Path) -> Result<[u8; 32], String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        super::digest::digest_reader(std::io::BufReader::new(file)).map_err(|e| e.to_string())
    }

    fn index_with(
        &mut self,
        root: &Path,
        source: &str,
        inspect: fn(&Path) -> Result<Vec<super::DependencyInspection>, String>,
        decode_uri: bool,
    ) -> Result<RegistryInspection, String> {
        path_key(source)?;
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        let path = root.join(source);
        let resolved = path.canonicalize().map_err(|e| e.to_string())?;
        let parent_path = path.parent().ok_or("Asset has no parent")?;
        let resolved_parent = parent_path.canonicalize().map_err(|e| e.to_string())?;
        if !resolved.starts_with(&root) || !resolved_parent.starts_with(&root) {
            return Err("Asset source leaves the project folder".into());
        }
        let inspected = inspect(&path)?;
        let parent = source.rsplit_once('/').map_or("", |(parent, _)| parent);
        // Registration only appends IDs. Dependency replacement validates before mutation.
        // Roll back appended records on failure without copying the entire project index.
        let previous_id = self.last_id;
        let result = (|| {
            let id = self.register(source)?;
            let mut deps = Vec::new();
            let mut unavailable = Vec::new();
            for entry in inspected {
                let uri = if decode_uri {
                    super::percent_decode(&entry.uri)?
                } else {
                    entry.uri
                };
                if uri.contains(':') || uri.contains('\\') || Path::new(&uri).is_absolute() {
                    return Err("Invalid model dependency path".into());
                }
                let parts: Vec<_> = uri.split('/').filter(|part| *part != ".").collect();
                let relative = parts.join("/");
                path_key(&relative)?;
                let dependency = if parent.is_empty() {
                    relative
                } else {
                    format!("{parent}/{relative}")
                };
                let dependency_id = self.register(&dependency)?;
                deps.push(dependency_id);
                if let Err(error) = entry.fingerprint {
                    unavailable.push((dependency, error));
                }
            }
            self.set_dependencies(id, &deps)?;
            Ok(RegistryInspection {
                source: id,
                unavailable,
            })
        })();
        if result.is_err() {
            if self.last_id > previous_id {
                for value in previous_id + 1..=self.last_id {
                    let asset = self.assets.remove(&AssetId(value)).unwrap();
                    self.paths.remove(&path_key(&asset.source).unwrap());
                }
            }
            self.last_id = previous_id;
        }
        result
    }

    /// Register a source once. Case-only collisions are rejected for portable projects.
    pub fn register(&mut self, path: &str) -> Result<AssetId, String> {
        let key = path_key(path)?;
        if let Some(id) = self.paths.get(&key) {
            return if self.assets[id].source == path {
                Ok(*id)
            } else {
                Err("Asset path differs only by case".into())
            };
        }
        let next = self
            .last_id
            .checked_add(1)
            .ok_or("Asset ID space exhausted")?;
        let id = AssetId(next);
        self.assets.insert(
            id,
            RegistryAsset {
                source: path.to_owned(),
                dependencies: shared_dependencies(BTreeSet::new()),
            },
        );
        self.paths.insert(key, id);
        self.last_id = next;
        Ok(id)
    }

    /// Update the source name without changing references to its ID.
    pub fn move_source(&mut self, id: AssetId, path: &str) -> Result<(), String> {
        let key = path_key(path)?;
        let asset = self.assets.get(&id).ok_or("Unknown asset ID")?;
        let old_key = path_key(&asset.source)?;
        if asset.source == path {
            return Ok(());
        }
        if self.paths.get(&key).is_some_and(|other| *other != id) {
            return Err("Asset path already registered".into());
        }
        self.paths.remove(&old_key);
        self.paths.insert(key, id);
        self.assets.get_mut(&id).unwrap().source = path.to_owned();
        Ok(())
    }

    /// Replace dependencies atomically, rejecting missing IDs and cycles.
    pub fn set_dependencies(&mut self, id: AssetId, deps: &[AssetId]) -> Result<(), String> {
        self.assets.get(&id).ok_or("Unknown asset ID")?;
        let unique: BTreeSet<_> = deps.iter().copied().collect();
        if *self.assets[&id].dependencies == unique {
            return Ok(());
        }
        let mut seen = BTreeSet::new();
        let mut pending: Vec<_> = unique.iter().copied().collect();
        while let Some(dep) = pending.pop() {
            if dep == id {
                return Err("Asset dependency cycle".into());
            }
            if seen.insert(dep) {
                let asset = self.assets.get(&dep).ok_or("Unknown dependency ID")?;
                pending.extend(asset.dependencies.iter().copied());
            }
        }
        let previous = &self.assets[&id].dependencies;
        for dep in previous.difference(&unique) {
            if let Some(dependents) = self.dependents.get_mut(dep) {
                Arc::make_mut(dependents).remove(&id);
                if dependents.is_empty() {
                    self.dependents.remove(dep);
                }
            }
        }
        for dep in unique.difference(previous) {
            if self.dependents.get(dep).is_none() {
                self.dependents.insert(*dep, Arc::new(BTreeSet::new()));
            }
            Arc::make_mut(self.dependents.get_mut(dep).unwrap()).insert(id);
        }
        self.assets.get_mut(&id).unwrap().dependencies = shared_dependencies(unique);
        Ok(())
    }

    /// Return the changed asset and every transitive dependent in stable ID order.
    pub fn affected_by(&self, changed: AssetId) -> Result<BTreeSet<AssetId>, String> {
        self.affected_by_many([changed])
    }

    /// Compute the union of affected assets with one reverse-graph traversal.
    pub fn affected_by_many(
        &self,
        changed: impl IntoIterator<Item = AssetId>,
    ) -> Result<BTreeSet<AssetId>, String> {
        let mut pending: Vec<_> = changed.into_iter().collect();
        if pending.iter().any(|id| !self.assets.contains_key(id)) {
            return Err("Unknown asset ID".into());
        }
        let mut found = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if found.insert(id) {
                if let Some(dependents) = self.dependents.get(&id) {
                    pending.extend(dependents.iter());
                }
            }
        }
        Ok(found)
    }

    /// Serialize in ID order. Paths are UTF-8 hex to keep each record on one line.
    pub fn encode(&self) -> Result<String, String> {
        let mut out = Vec::new();
        self.write_to(&mut out)?;
        String::from_utf8(out).map_err(|e| e.to_string())
    }

    fn write_to(&self, out: &mut impl Write) -> Result<(), String> {
        writeln!(out, "{HEADER}").map_err(|e| e.to_string())?;
        for (id, asset) in &self.assets {
            write!(
                out,
                "{}\t{}\t",
                id.0,
                super::digest::hex(asset.source.as_bytes())
            )
            .map_err(|e| e.to_string())?;
            for (index, dep) in asset.dependencies.iter().enumerate() {
                if index != 0 {
                    write!(out, ",").map_err(|e| e.to_string())?;
                }
                write!(out, "{}", dep.0).map_err(|e| e.to_string())?;
            }
            writeln!(out).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        Self::read_from(std::io::Cursor::new(text.as_bytes()))
    }

    fn read_from(mut reader: impl BufRead) -> Result<Self, String> {
        fn record(reader: &mut impl BufRead) -> Result<Option<String>, String> {
            let mut bytes = Vec::new();
            loop {
                let available = reader.fill_buf().map_err(|e| e.to_string())?;
                if available.is_empty() {
                    break;
                }
                let newline = available.iter().position(|&byte| byte == b'\n');
                let count = newline.map_or(available.len(), |index| index + 1);
                bytes
                    .try_reserve(count)
                    .map_err(|_| "Insufficient memory for registry record")?;
                bytes.extend_from_slice(&available[..count]);
                reader.consume(count);
                if newline.is_some() {
                    break;
                }
            }
            if bytes.is_empty() {
                return Ok(None);
            }
            if bytes.last() == Some(&b'\n') {
                bytes.pop();
            }
            if bytes.last() == Some(&b'\r') {
                bytes.pop();
            }
            String::from_utf8(bytes)
                .map(Some)
                .map_err(|_| "Invalid registry UTF-8".into())
        }
        if record(&mut reader)?.as_deref() != Some(HEADER) {
            return Err("Unsupported asset registry version".into());
        }
        let mut registry = Self::default();
        while let Some(line) = record(&mut reader)? {
            let fields: Vec<_> = line.split('\t').collect();
            if fields.len() != 3 {
                return Err("Invalid asset registry record".into());
            }
            let id = AssetId(fields[0].parse::<u64>().map_err(|_| "Invalid asset ID")?);
            if id.0 == 0 || registry.assets.contains_key(&id) {
                return Err("Duplicate or zero asset ID".into());
            }
            let encoded = fields[1].as_bytes();
            if encoded.len() > 2048 || encoded.len() % 2 != 0 {
                return Err("Invalid encoded asset path".into());
            }
            let bytes = encoded
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    let pair = std::str::from_utf8(pair).map_err(|_| "Invalid path encoding")?;
                    u8::from_str_radix(pair, 16).map_err(|_| "Invalid path encoding")
                })
                .collect::<Result<Vec<_>, _>>()?;
            let source = String::from_utf8(bytes).map_err(|_| "Invalid UTF-8 asset path")?;
            let key = path_key(&source)?;
            if registry.paths.insert(key, id).is_some() {
                return Err("Duplicate asset path".into());
            }
            let mut dependencies = BTreeSet::new();
            if !fields[2].is_empty() {
                for dep in fields[2].split(',') {
                    let dep = AssetId(dep.parse::<u64>().map_err(|_| "Invalid dependency ID")?);
                    if dep.0 == 0 || !dependencies.insert(dep) {
                        return Err("Invalid or duplicate dependency".into());
                    }
                }
            }
            registry.last_id = registry.last_id.max(id.0);
            registry.assets.insert(
                id,
                RegistryAsset {
                    source,
                    dependencies: shared_dependencies(dependencies),
                },
            );
        }
        // Validate the whole graph in linear time, including forward references.
        let mut remaining = BTreeMap::new();
        let mut ready = VecDeque::new();
        for (&id, asset) in &registry.assets {
            remaining.insert(id, asset.dependencies.len());
            if asset.dependencies.is_empty() {
                ready.push_back(id);
            }
            for &dep in asset.dependencies.iter() {
                if !registry.assets.contains_key(&dep) {
                    return Err("Unknown dependency ID".into());
                }
                if registry.dependents.get(&dep).is_none() {
                    registry.dependents.insert(dep, Arc::new(BTreeSet::new()));
                }
                Arc::make_mut(registry.dependents.get_mut(&dep).unwrap()).insert(id);
            }
        }
        let mut visited = 0;
        while let Some(id) = ready.pop_front() {
            visited += 1;
            if let Some(dependents) = registry.dependents.get(&id) {
                for dependent in dependents.iter() {
                    let count = remaining.get_mut(dependent).unwrap();
                    *count -= 1;
                    if *count == 0 {
                        ready.push_back(*dependent);
                    }
                }
            }
        }
        if visited != registry.assets.len() {
            return Err("Asset dependency cycle".into());
        }
        Ok(registry)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        self.save_internal(path, false).map(|_| ())
    }

    /// Publish a registry and return the fingerprint of the bytes actually written.
    pub fn save_with_fingerprint(&self, path: &Path) -> Result<[u8; 32], String> {
        self.save_internal(path, true)?
            .ok_or("Missing registry fingerprint".into())
    }

    fn save_internal(&self, path: &Path, fingerprint: bool) -> Result<Option<[u8; 32]>, String> {
        let name = path.file_name().ok_or("Registry path has no file name")?;
        for attempt in 0..100 {
            let mut temp_name = name.to_os_string();
            temp_name.push(format!(".{}.{}.tmp", std::process::id(), attempt));
            let temp = path.with_file_name(temp_name);
            let file = match std::fs::OpenOptions::new()
                .read(fingerprint)
                .write(true)
                .create_new(true)
                .open(&temp)
            {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            };
            let result = (|| {
                let mut writer = std::io::BufWriter::new(file);
                self.write_to(&mut writer)?;
                writer.flush().map_err(|e| e.to_string())?;
                writer.get_ref().sync_all().map_err(|e| e.to_string())?;
                let digest = if fingerprint {
                    writer
                        .get_mut()
                        .seek(SeekFrom::Start(0))
                        .map_err(|e| e.to_string())?;
                    Some(
                        super::digest::digest_reader(std::io::BufReader::new(writer.get_mut()))
                            .map_err(|e| e.to_string())?,
                    )
                } else {
                    None
                };
                drop(writer);
                std::fs::rename(&temp, path).map_err(|e| e.to_string())?;
                Ok(digest)
            })();
            if result.is_err() {
                let _ = std::fs::remove_file(&temp);
            }
            return result;
        }
        Err("Could not create a temporary registry file".into())
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        Self::read_from(std::io::BufReader::new(file))
    }

    /// Load and fingerprint the same open file, checking for changes during parsing.
    pub fn load_with_fingerprint(path: &Path) -> Result<(Self, [u8; 32]), String> {
        let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let fingerprint = super::digest::digest_reader(std::io::BufReader::new(&mut file))
            .map_err(|e| e.to_string())?;
        file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let registry = Self::read_from(std::io::BufReader::new(&mut file))?;
        file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let after = super::digest::digest_reader(std::io::BufReader::new(file))
            .map_err(|e| e.to_string())?;
        if after != fingerprint {
            return Err("Registry changed while loading. Retry.".into());
        }
        Ok((registry, fingerprint))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_snapshots_isolate_paths_edges_and_serialization() {
        let mut registry = AssetRegistry::default();
        let texture = registry.register("texture.png").unwrap();
        let model = registry.register("model.gltf").unwrap();
        registry.set_dependencies(model, &[texture]).unwrap();
        let snapshot = registry.clone();
        let original = snapshot.encode().unwrap();
        registry.move_source(texture, "renamed.png").unwrap();
        registry.set_dependencies(model, &[]).unwrap();
        registry.register("extra.bin").unwrap();
        assert_eq!(snapshot.find("texture.png").unwrap(), Some(texture));
        assert_eq!(snapshot.find("renamed.png").unwrap(), None);
        assert_eq!(
            snapshot.affected_by(texture).unwrap(),
            BTreeSet::from([texture, model])
        );
        assert_eq!(
            registry.affected_by(texture).unwrap(),
            BTreeSet::from([texture])
        );
        assert_eq!(snapshot.encode().unwrap(), original);
        assert_eq!(AssetRegistry::decode(&original).unwrap(), snapshot);
    }

    #[test]
    #[ignore = "Synthetic registry ownership benchmark, run in release mode"]
    fn registry_snapshot_ownership_benchmark() {
        let path =
            std::env::temp_dir().join(format!("gana-registry-ownership-{}", std::process::id()));
        let mut registry = AssetRegistry::default();
        let ids: Vec<_> = (0..50_000)
            .map(|i| registry.register(&format!("assets/{i}.dat")).unwrap())
            .collect();
        for i in 1..ids.len() {
            registry.set_dependencies(ids[i], &[ids[0]]).unwrap();
        }
        let start = std::time::Instant::now();
        let mut copy = registry.clone();
        let snapshot = start.elapsed();
        let start = std::time::Instant::now();
        copy.set_dependencies(*ids.last().unwrap(), &[]).unwrap();
        let update = start.elapsed();
        let registry = std::sync::Arc::new(registry);
        let start = std::time::Instant::now();
        let shared = std::sync::Arc::clone(&registry);
        let shared_copy = start.elapsed();
        assert_eq!(shared.affected_by(ids[0]).unwrap().len(), 50_000);
        assert_eq!(copy.affected_by(ids[0]).unwrap().len(), 49_999);
        drop(copy);
        let start = std::time::Instant::now();
        let fingerprint = registry.save_with_fingerprint(&path).unwrap();
        let save = start.elapsed();
        let start = std::time::Instant::now();
        assert_eq!(AssetRegistry::file_fingerprint(&path).unwrap(), fingerprint);
        let hash = start.elapsed();
        eprintln!("50,000 assets, 49,999 edges: sharded snapshot {snapshot:?}, high fanout update {update:?}, shared handle {shared_copy:?}, save and hash {save:?}, file hash {hash:?}");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn model_change_tracking_and_file_fingerprints_match_registry_contents() {
        let root =
            std::env::temp_dir().join(format!("gana-registry-fingerprint-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let model = root.join("model.gltf");
        std::fs::write(
            &model,
            r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"data.bin","byteLength":4}]}"#,
        )
        .unwrap();
        std::fs::write(root.join("data.bin"), b"data").unwrap();
        let mut registry = AssetRegistry::default();
        assert!(
            registry
                .index_model_with_change(&root, "model.gltf")
                .unwrap()
                .1
        );
        assert!(
            !registry
                .index_model_with_change(&root, "model.gltf")
                .unwrap()
                .1
        );
        std::fs::write(&model, r#"{"asset":{"version":"2.0"}}"#).unwrap();
        assert!(
            registry
                .index_model_with_change(&root, "model.gltf")
                .unwrap()
                .1
        );
        let path = root.join("registry");
        let fingerprint = registry.save_with_fingerprint(&path).unwrap();
        assert_eq!(AssetRegistry::file_fingerprint(&path).unwrap(), fingerprint);
        let (loaded, loaded_fingerprint) = AssetRegistry::load_with_fingerprint(&path).unwrap();
        assert_eq!(loaded, registry);
        assert_eq!(loaded_fingerprint, fingerprint);
        std::fs::write(&path, b"changed").unwrap();
        assert_ne!(AssetRegistry::file_fingerprint(&path).unwrap(), fingerprint);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn indexes_declared_files_and_preserves_missing_dependencies() {
        let root = std::env::temp_dir().join(format!("gana-registry-index-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(root.join("models")).unwrap();
        std::fs::write(root.join("models/rock.gltf"),
            r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"rock.bin","byteLength":4}],"images":[{"uri":"missing.png"}]}"#).unwrap();
        std::fs::write(root.join("models/rock.bin"), b"data").unwrap();
        let mut registry = AssetRegistry::default();
        let inspection = registry.index_gltf(&root, "models/rock.gltf").unwrap();
        assert_eq!(inspection.unavailable.len(), 1);
        assert_eq!(inspection.unavailable[0].0, "models/missing.png");
        let missing = registry.find("models/missing.png").unwrap().unwrap();
        assert!(registry
            .affected_by(missing)
            .unwrap()
            .contains(&inspection.source));
        std::fs::write(root.join("models/missing.png"), b"image").unwrap();
        let refreshed = registry.index_gltf(&root, "models/rock.gltf").unwrap();
        assert_eq!(refreshed.source, inspection.source);
        assert!(refreshed.unavailable.is_empty());
        assert_eq!(registry.find("models/missing.png").unwrap(), Some(missing));
        let before = registry.clone();
        std::fs::write(
            root.join("models/invalid.gltf"),
            r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"../escape.bin","byteLength":4}]}"#,
        )
        .unwrap();
        assert!(registry.index_gltf(&root, "models/invalid.gltf").is_err());
        assert_eq!(registry, before);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn moves_keep_ids_and_transitive_references() {
        let mut registry = AssetRegistry::default();
        let texture = registry.register("textures/rock.png").unwrap();
        let material = registry.register("materials/rock").unwrap();
        let mesh = registry.register("models/rock.glb").unwrap();
        registry.set_dependencies(material, &[texture]).unwrap();
        registry.set_dependencies(mesh, &[material]).unwrap();
        registry.move_source(texture, "textures/stone.png").unwrap();
        assert_eq!(registry.find("textures/rock.png").unwrap(), None);
        assert_eq!(registry.find("textures/stone.png").unwrap(), Some(texture));
        assert_eq!(
            registry.affected_by(texture).unwrap(),
            BTreeSet::from([texture, material, mesh])
        );
        assert_eq!(
            registry.affected_by_many([texture, material]).unwrap(),
            BTreeSet::from([texture, material, mesh])
        );
        assert!(registry.affected_by_many([texture, AssetId(999)]).is_err());
        let encoded = registry.encode().unwrap();
        assert_eq!(AssetRegistry::decode(&encoded).unwrap(), registry);
    }

    #[test]
    fn failed_index_rolls_back_new_records_and_id_allocation() {
        let root =
            std::env::temp_dir().join(format!("gana-registry-rollback-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(
            root.join("model.gltf"),
            r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"a.bin"},{"uri":"z/../escape.bin"}]}"#,
        )
        .unwrap();
        std::fs::write(root.join("a.bin"), b"data").unwrap();
        let mut registry = AssetRegistry::default();
        registry.register("existing").unwrap();
        let before = registry.clone();
        assert!(registry.index_gltf(&root, "model.gltf").is_err());
        assert_eq!(registry, before);
        assert_eq!(registry.register("next").unwrap().value(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_edits_leave_registry_unchanged() {
        let mut registry = AssetRegistry::default();
        let a = registry.register("a").unwrap();
        let b = registry.register("b").unwrap();
        registry.set_dependencies(a, &[b]).unwrap();
        let before = registry.clone();
        assert!(registry.set_dependencies(b, &[a]).is_err());
        assert!(registry.set_dependencies(a, &[AssetId(999)]).is_err());
        assert!(registry.move_source(a, "b").is_err());
        assert!(registry.register("../escape").is_err());
        assert!(registry.register("A").is_err());
        assert_eq!(registry, before);
    }

    #[test]
    fn reverse_index_tracks_replacement_and_round_trip() {
        let mut registry = AssetRegistry::default();
        let a = registry.register("a").unwrap();
        let b = registry.register("b").unwrap();
        let material = registry.register("material").unwrap();
        let mesh = registry.register("mesh").unwrap();
        registry.set_dependencies(material, &[a, a]).unwrap();
        registry.set_dependencies(mesh, &[material]).unwrap();
        registry.set_dependencies(material, &[b]).unwrap();
        assert_eq!(registry.affected_by(a).unwrap(), BTreeSet::from([a]));
        assert_eq!(
            registry.affected_by(b).unwrap(),
            BTreeSet::from([b, material, mesh])
        );
        let before = registry.clone();
        assert!(registry.set_dependencies(b, &[mesh]).is_err());
        assert_eq!(registry, before);
        let mut loaded = AssetRegistry::decode(&registry.encode().unwrap()).unwrap();
        assert_eq!(loaded, registry);
        loaded.set_dependencies(material, &[]).unwrap();
        assert_eq!(loaded.affected_by(b).unwrap(), BTreeSet::from([b]));
        assert_eq!(
            loaded.affected_by(material).unwrap(),
            BTreeSet::from([material, mesh])
        );
    }

    #[test]
    #[ignore = "Synthetic catalog dependency query benchmark"]
    fn reverse_index_query_benchmark() {
        use std::time::Instant;
        let mut registry = AssetRegistry::default();
        let mut roots = Vec::new();
        for group in 0..1000 {
            let root = registry.register(&format!("group/{group}/root")).unwrap();
            roots.push(root);
            for item in 0..19 {
                let id = registry.register(&format!("group/{group}/{item}")).unwrap();
                registry.set_dependencies(id, &[root]).unwrap();
            }
        }
        let start = Instant::now();
        let indexed: Vec<_> = roots
            .iter()
            .take(100)
            .map(|&id| registry.affected_by(id).unwrap())
            .collect();
        let indexed_time = start.elapsed();
        let start = Instant::now();
        for (&root, expected) in roots.iter().zip(&indexed) {
            let mut reverse: BTreeMap<AssetId, Vec<AssetId>> = BTreeMap::new();
            for (&id, asset) in &registry.assets {
                for &dep in asset.dependencies.iter() {
                    reverse.entry(dep).or_default().push(id);
                }
            }
            let mut found = BTreeSet::new();
            let mut pending = vec![root];
            while let Some(id) = pending.pop() {
                if found.insert(id) {
                    if let Some(dependents) = reverse.get(&id) {
                        pending.extend(dependents);
                    }
                }
            }
            assert_eq!(&found, expected);
        }
        eprintln!(
            "20,000 assets, 100 queries: indexed {indexed_time:?}, rebuild {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn rejects_malformed_and_cyclic_registry_files() {
        for text in [
            "gana-asset-registry 2\n",
            "gana-asset-registry 1\n1\t61\t2\n",
            "gana-asset-registry 1\n1\t61\t2\n2\t62\t1\n",
            "gana-asset-registry 1\n1\t61\t\n2\t41\t\n",
            "gana-asset-registry 1\n1\t2e2e\t\n",
            "gana-asset-registry 1\n1\tzz\t\n",
        ] {
            assert!(AssetRegistry::decode(text).is_err(), "{text}");
        }
    }

    #[test]
    fn streaming_reader_accepts_legacy_lines_and_rejects_malformed_records() {
        let text = "gana-asset-registry 1\r\n1\t61\t\r\n2\t62\t1";
        let registry = AssetRegistry::decode(text).unwrap();
        assert_eq!(registry.affected_by(AssetId(1)).unwrap().len(), 2);
        let oversized = format!("{HEADER}\n{}\n", "x".repeat(100_000));
        assert!(AssetRegistry::decode(&oversized).is_err());
        let invalid = b"gana-asset-registry 1\n1\t\xff\t\n";
        assert!(AssetRegistry::read_from(std::io::Cursor::new(invalid)).is_err());
    }

    #[test]
    fn large_dependency_fanout_round_trips() {
        let mut registry = AssetRegistry::default();
        let root = registry.register("scene/root").unwrap();
        let deps: Vec<_> = (0..5000)
            .map(|i| registry.register(&format!("assets/{i}")).unwrap())
            .collect();
        registry.set_dependencies(root, &deps).unwrap();
        let restored = AssetRegistry::decode(&registry.encode().unwrap()).unwrap();
        assert_eq!(restored, registry);
        assert_eq!(restored.affected_by(deps[4999]).unwrap().len(), 2);
        let path = std::env::temp_dir().join(format!("gana-fanout-{}.idx", std::process::id()));
        registry.save_dependency_index(&path).unwrap();
        let mut index = DiskDependencyIndex::open(&path).unwrap();
        assert_eq!(index.dependencies(root).unwrap().len(), 5000);
        drop(index);
        std::fs::remove_file(path).unwrap();
        assert!(registry.set_dependencies(deps[0], &[root]).is_err());
    }

    #[test]
    #[ignore = "Builds a large registry beyond the former aggregate limits"]
    fn streaming_registry_exceeds_previous_limits() {
        use std::time::{Instant, SystemTime, UNIX_EPOCH};
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("gana-large-registry-{nonce}.txt"));
        let mut registry = AssetRegistry::default();
        let roots: Vec<_> = (0..6)
            .map(|i| registry.register(&format!("root/{i}")).unwrap())
            .collect();
        let prefix = "a".repeat(180);
        for i in 0..50_001 {
            let id = registry.register(&format!("{prefix}/{i}")).unwrap();
            registry.set_dependencies(id, &roots).unwrap();
        }
        let start = Instant::now();
        registry.save(&path).unwrap();
        let bytes = std::fs::metadata(&path).unwrap().len();
        assert!(bytes > 16 * 1024 * 1024);
        let loaded = AssetRegistry::load(&path).unwrap();
        assert_eq!(loaded, registry);
        assert_eq!(loaded.affected_by(roots[0]).unwrap().len(), 50_002);
        eprintln!(
            "50,007 assets, 300,006 edges, {bytes} bytes, save and load {:?}",
            start.elapsed()
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn registry_file_round_trip_and_unicode_paths() {
        let path =
            std::env::temp_dir().join(format!("gana-registry-test-{}.txt", std::process::id()));
        let mut registry = AssetRegistry::default();
        registry.register("世界/岩.glb").unwrap();
        registry.save(&path).unwrap();
        assert_eq!(AssetRegistry::load(&path).unwrap(), registry);
        std::fs::remove_file(path).unwrap();
    }
}
