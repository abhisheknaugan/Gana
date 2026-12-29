use super::{
    digest, load_buffers, load_buffers_owned, optional_array, read_file, read_large_file,
    read_model_document, source_document, source_name, SourceFiles, MAX_FILE,
};
use gana_core::MeshAsset;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

// Change this whenever conversion semantics or the cache envelope changes.
const VERSION: &str = "gana-gltf-conversion-11";
static TEMP_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceDependency {
    /// Source-relative URI declared by the importer.
    pub uri: String,
    pub fingerprint: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DependencyInspection {
    pub uri: String,
    /// Fingerprint of the current file when it can be read safely.
    pub fingerprint: Result<String, String>,
}

/// Inspect declared external files without converting the mesh or writing a cache entry.
pub fn inspect_gltf_dependencies(path: &Path) -> Result<Vec<DependencyInspection>, String> {
    let (doc, _) = read_model_document(path, false)?;
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    let mut uris = BTreeMap::new();
    for collection in ["buffers", "images"] {
        for entry in optional_array(&doc[collection], collection)? {
            if let Some(uri) = entry["uri"].as_str() {
                if !uri.starts_with("data:") {
                    let limit = usize::MAX;
                    uris.entry(uri.to_owned())
                        .and_modify(|n: &mut usize| *n = (*n).max(limit))
                        .or_insert(limit);
                }
            }
        }
    }
    Ok(uris
        .into_iter()
        .map(|(uri, limit)| {
            let fingerprint = super::external_buffer_limited(base, &uri, limit)
                .map(|bytes| digest::hex(&digest::fingerprint(&bytes)));
            DependencyInspection { uri, fingerprint }
        })
        .collect())
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CacheState {
    Hit,
    Built,
    /// Import succeeded, but a reusable cache product could not be stored.
    Bypassed(String),
}
#[derive(Clone, Debug)]
pub struct CachedImport {
    pub asset: MeshAsset,
    pub state: CacheState,
    pub dependencies: Vec<SourceDependency>,
}

fn snapshot(doc: &json::JsonValue, base: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut files = BTreeMap::new();
    for collection in ["buffers", "images"] {
        for entry in optional_array(&doc[collection], collection)? {
            if let Some(uri) = entry["uri"].as_str() {
                if uri.starts_with("data:") || files.contains_key(uri) {
                    continue;
                }
                let limit = usize::MAX;
                let bytes = super::external_buffer_limited(base, uri, limit)?;
                files.insert(uri.to_string(), bytes);
            }
        }
    }
    Ok(files)
}

fn key(
    bytes: &[u8],
    path: &Path,
    files: &BTreeMap<String, Vec<u8>>,
    version: &str,
) -> (String, Vec<SourceDependency>) {
    key_with_fingerprint(digest::fingerprint(bytes), path, files, version)
}

fn key_with_fingerprint(
    source_fingerprint: [u8; 16],
    path: &Path,
    files: &BTreeMap<String, Vec<u8>>,
    version: &str,
) -> (String, Vec<SourceDependency>) {
    let mut manifest = Vec::new();
    fn field(out: &mut Vec<u8>, value: &[u8]) {
        out.extend_from_slice(&(value.len() as u64).to_le_bytes());
        out.extend_from_slice(value);
    }
    field(&mut manifest, version.as_bytes());
    field(&mut manifest, source_name(path).as_bytes());
    field(
        &mut manifest,
        path.extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase()
            .as_bytes(),
    );
    field(&mut manifest, &source_fingerprint);
    let mut dependencies = Vec::with_capacity(files.len());
    for (uri, data) in files {
        let hash = digest::fingerprint(data);
        field(&mut manifest, uri.as_bytes());
        field(&mut manifest, &hash);
        dependencies.push(SourceDependency {
            uri: uri.clone(),
            fingerprint: digest::hex(&hash),
        });
    }
    (digest::hex(&digest::digest(&manifest)), dependencies)
}

fn is_large_obj(path: &Path) -> Result<bool, String> {
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("obj"))
    {
        return Ok(false);
    }
    let metadata = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !metadata.is_file() {
        return Err("Expected a regular OBJ source file".into());
    }
    Ok(metadata.len() > MAX_FILE as u64)
}

fn is_large_glb(path: &Path) -> Result<bool, String> {
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("glb"))
    {
        return Ok(false);
    }
    let metadata = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !metadata.is_file() {
        return Err("Expected a regular GLB source file".into());
    }
    Ok(metadata.len() > MAX_FILE as u64)
}

fn streamed_source_fingerprint(path: &Path) -> Result<[u8; 16], String> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let hash = digest::digest_reader(std::io::BufReader::new(file)).map_err(|e| e.to_string())?;
    Ok(hash[..16].try_into().unwrap())
}

struct StreamedObjSnapshot {
    fingerprint: [u8; 16],
    files: BTreeMap<String, Vec<u8>>,
    key: String,
    dependencies: Vec<SourceDependency>,
}

fn streamed_obj_snapshot(path: &Path) -> Result<StreamedObjSnapshot, String> {
    let fingerprint = streamed_source_fingerprint(path)?;
    let files = super::obj::snapshot_obj_file(path)?;
    let (key, dependencies) =
        key_with_fingerprint(fingerprint, path, &files, "gana-obj-stream-conversion-1");
    Ok(StreamedObjSnapshot {
        fingerprint,
        files,
        key,
        dependencies,
    })
}

fn verify_streamed_obj(path: &Path, fingerprint: [u8; 16]) -> Result<(), String> {
    if streamed_source_fingerprint(path)? != fingerprint {
        return Err("OBJ source changed during import".into());
    }
    Ok(())
}

struct StreamedGlbSnapshot {
    fingerprint: [u8; 16],
    doc: json::JsonValue,
    files: BTreeMap<String, Vec<u8>>,
    key: String,
    dependencies: Vec<SourceDependency>,
}

fn streamed_glb_snapshot(path: &Path) -> Result<StreamedGlbSnapshot, String> {
    let fingerprint = streamed_source_fingerprint(path)?;
    let (doc, _) = read_model_document(path, false)?;
    let files = snapshot(&doc, path.parent().unwrap_or_else(|| Path::new(".")))?;
    let (key, dependencies) =
        key_with_fingerprint(fingerprint, path, &files, "gana-glb-stream-conversion-1");
    Ok(StreamedGlbSnapshot {
        fingerprint,
        doc,
        files,
        key,
        dependencies,
    })
}

fn verify_streamed_glb(path: &Path, fingerprint: [u8; 16]) -> Result<(), String> {
    if streamed_source_fingerprint(path)? != fingerprint {
        return Err("GLB source changed during import".into());
    }
    Ok(())
}

fn convert_streamed_glb(path: &Path, snapshot: &StreamedGlbSnapshot) -> Result<MeshAsset, String> {
    let (_, bin) = read_model_document(path, true)?;
    let source = SourceFiles::Snapshot(&snapshot.files);
    let buffers = load_buffers_owned(&snapshot.doc, bin, source)?;
    let asset = super::convert(&snapshot.doc, &buffers, source_name(path), source)?;
    verify_streamed_glb(path, snapshot.fingerprint)?;
    Ok(asset)
}

/// Fingerprint a model and its declared local dependencies without converting it.
/// Missing or unsafe dependencies return an error rather than a partial identity.
pub fn model_fingerprint(path: &Path) -> Result<String, String> {
    if !super::model_importer::builtin(path) {
        return super::model_importer::fingerprint(path);
    }
    if is_large_glb(path)? {
        let snapshot = streamed_glb_snapshot(path)?;
        verify_streamed_glb(path, snapshot.fingerprint)?;
        return Ok(snapshot.key);
    }
    if is_large_obj(path)? {
        let snapshot = streamed_obj_snapshot(path)?;
        verify_streamed_obj(path, snapshot.fingerprint)?;
        return Ok(snapshot.key);
    }
    let bytes = read_large_file(path)?;
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let (files, version) = if extension.eq_ignore_ascii_case("obj") {
        (
            super::obj::snapshot_obj(&bytes, base)?,
            "gana-obj-conversion-7",
        )
    } else if extension.eq_ignore_ascii_case("gltf") || extension.eq_ignore_ascii_case("glb") {
        let (doc, _) = source_document(&bytes, path)?;
        (snapshot(&doc, base)?, VERSION)
    } else {
        return Err("Supported model formats are glTF, GLB and OBJ".into());
    };
    Ok(key(&bytes, path, &files, version).0)
}

fn read_product(path: &Path, key: &str) -> Option<MeshAsset> {
    let bytes = read_file(path, super::cache_product::MAX_PRODUCT).ok()?;
    super::cache_product::decode(&bytes, key)
}

fn write_product(path: &Path, key: &str, asset: &MeshAsset) -> Result<(), String> {
    let data = super::cache_product::encode(asset, key)?;
    let parent = path.parent().ok_or("Invalid cache directory")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let temp = parent.join(format!(
        ".{}.{}.tmp",
        std::process::id(),
        TEMP_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|e| e.to_string())?;
    let result = (|| {
        file.write_all(&data)
            .and_then(|()| file.sync_all())
            .map_err(|e| e.to_string())?;
        drop(file);
        fs::rename(&temp, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Convert from a snapshot of the source and its declared local dependencies.
/// Convert a source and its dependency snapshot without writing cache files.
/// Large OBJ sources are streamed and checked for changes before returning.
pub fn import_model_snapshot(path: &Path) -> Result<(MeshAsset, String), String> {
    if !super::model_importer::builtin(path) {
        let fingerprint = model_fingerprint(path)?;
        let asset = super::import_model(path)?;
        if model_fingerprint(path)? != fingerprint {
            return Err("Model or dependency changed during import; retry".into());
        }
        return Ok((asset, fingerprint));
    }
    if is_large_glb(path)? {
        let snapshot = streamed_glb_snapshot(path)?;
        let asset = convert_streamed_glb(path, &snapshot)?;
        return Ok((asset, snapshot.key));
    }
    if is_large_obj(path)? {
        let snapshot = streamed_obj_snapshot(path)?;
        let asset = super::obj::convert_obj_file_snapshot(path, &snapshot.files)?;
        verify_streamed_obj(path, snapshot.fingerprint)?;
        return Ok((asset, snapshot.key));
    }
    let bytes = read_large_file(path)?;
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if extension.eq_ignore_ascii_case("obj") {
        let files = super::obj::snapshot_obj(&bytes, base)?;
        let fingerprint = key(&bytes, path, &files, "gana-obj-conversion-7").0;
        let asset = super::obj::convert_obj_snapshot(path, &bytes, &files)?;
        Ok((asset, fingerprint))
    } else if extension.eq_ignore_ascii_case("gltf") || extension.eq_ignore_ascii_case("glb") {
        let (doc, bin) = source_document(&bytes, path)?;
        let files = snapshot(&doc, base)?;
        let fingerprint = key(&bytes, path, &files, VERSION).0;
        let source = SourceFiles::Snapshot(&files);
        let buffers = load_buffers(&doc, bin, source)?;
        let asset = super::convert(&doc, &buffers, source_name(path), source)?;
        Ok((asset, fingerprint))
    } else {
        Err("Supported model formats are glTF, GLB and OBJ".into())
    }
}

/// Import any registered model using the persistent product cache.
/// Built-in formats retain their streaming and snapshot implementations.
pub fn import_model_cached(path: &Path, cache_dir: &Path) -> Result<CachedImport, String> {
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if extension.eq_ignore_ascii_case("obj") {
        return import_obj_cached(path, cache_dir);
    }
    if extension.eq_ignore_ascii_case("gltf") || extension.eq_ignore_ascii_case("glb") {
        return import_gltf_cached(path, cache_dir);
    }
    let (key, dependencies) = super::model_importer::fingerprint_with_dependencies(path)?;
    let product = cache_dir.join(&key[..2]).join(format!("{key}.gana-import"));
    let (asset, hit) = match read_product(&product, &key) {
        Some(asset) => (asset, true),
        None => (super::import_model(path)?, false),
    };
    if super::model_importer::fingerprint(path)? != key {
        return Err("Model or dependency changed during import; retry".into());
    }
    let state = if hit {
        CacheState::Hit
    } else {
        match write_product(&product, &key, &asset) {
            Ok(()) => CacheState::Built,
            Err(error) => CacheState::Bypassed(error),
        }
    };
    Ok(CachedImport {
        asset,
        state,
        dependencies,
    })
}

/// Cache errors never prevent an otherwise valid import.
pub fn import_gltf_cached(path: &Path, cache_dir: &Path) -> Result<CachedImport, String> {
    if is_large_glb(path)? {
        let snapshot = streamed_glb_snapshot(path)?;
        let product = cache_dir
            .join(&snapshot.key[..2])
            .join(format!("{}.gana-import", snapshot.key));
        if let Some(asset) = read_product(&product, &snapshot.key) {
            verify_streamed_glb(path, snapshot.fingerprint)?;
            return Ok(CachedImport {
                asset,
                state: CacheState::Hit,
                dependencies: snapshot.dependencies,
            });
        }
        let asset = convert_streamed_glb(path, &snapshot)?;
        let state = match write_product(&product, &snapshot.key, &asset) {
            Ok(()) => CacheState::Built,
            Err(error) => CacheState::Bypassed(error),
        };
        return Ok(CachedImport {
            asset,
            state,
            dependencies: snapshot.dependencies,
        });
    }
    let bytes = read_large_file(path)?;
    let (doc, bin) = source_document(&bytes, path)?;
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    let files = match snapshot(&doc, base) {
        Ok(files) => files,
        Err(reason) => {
            // An unused image can be absent. The normal importer only reads images it uses.
            let asset = super::import_gltf(path)?;
            return Ok(CachedImport {
                asset,
                state: CacheState::Bypassed(reason),
                dependencies: Vec::new(),
            });
        }
    };
    let (key, dependencies) = key(&bytes, path, &files, VERSION);
    let product = cache_dir.join(&key[..2]).join(format!("{key}.gana-import"));
    let name = source_name(path);
    if let Some(asset) = read_product(&product, &key) {
        return Ok(CachedImport {
            asset,
            state: CacheState::Hit,
            dependencies,
        });
    }
    let source = SourceFiles::Snapshot(&files);
    let buffers = load_buffers(&doc, bin, source)?;
    let asset = super::convert(&doc, &buffers, name, source)?;
    let state = match write_product(&product, &key, &asset) {
        Ok(()) => CacheState::Built,
        Err(error) => CacheState::Bypassed(error),
    };
    Ok(CachedImport {
        asset,
        state,
        dependencies,
    })
}

/// Convert OBJ from a bounded snapshot of its material libraries and textures.
pub fn import_obj_cached(path: &Path, cache_dir: &Path) -> Result<CachedImport, String> {
    if is_large_obj(path)? {
        let StreamedObjSnapshot {
            fingerprint,
            files,
            key,
            dependencies,
        } = streamed_obj_snapshot(path)?;
        let product = cache_dir.join(&key[..2]).join(format!("{key}.gana-import"));
        if let Some(asset) = read_product(&product, &key) {
            verify_streamed_obj(path, fingerprint)?;
            return Ok(CachedImport {
                asset,
                state: CacheState::Hit,
                dependencies,
            });
        }
        let asset = super::obj::convert_obj_file_snapshot(path, &files)?;
        verify_streamed_obj(path, fingerprint)?;
        let state = match write_product(&product, &key, &asset) {
            Ok(()) => CacheState::Built,
            Err(error) => CacheState::Bypassed(error),
        };
        return Ok(CachedImport {
            asset,
            state,
            dependencies,
        });
    }
    let bytes = read_large_file(path)?;
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    let files = super::obj::snapshot_obj(&bytes, base)?;
    let (key, dependencies) = key(&bytes, path, &files, "gana-obj-conversion-7");
    let product = cache_dir.join(&key[..2]).join(format!("{key}.gana-import"));
    if let Some(asset) = read_product(&product, &key) {
        return Ok(CachedImport {
            asset,
            state: CacheState::Hit,
            dependencies,
        });
    }
    let asset = super::obj::convert_obj_snapshot(path, &bytes, &files)?;
    let state = match write_product(&product, &key, &asset) {
        Ok(()) => CacheState::Built,
        Err(error) => CacheState::Bypassed(error),
    };
    Ok(CachedImport {
        asset,
        state,
        dependencies,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    struct TestDir(PathBuf);
    impl TestDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "gana-cache-test-{}-{}",
                std::process::id(),
                TEMP_ID.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn streamed_source_verification_rejects_changes() {
        let dir = TestDir::new();
        let path = dir.0.join("model.obj");
        fs::write(&path, "v 0 0 0\n").unwrap();
        let fingerprint = streamed_source_fingerprint(&path).unwrap();
        assert!(verify_streamed_obj(&path, fingerprint).is_ok());
        fs::write(&path, "v 1 0 0\n").unwrap();
        assert!(verify_streamed_obj(&path, fingerprint)
            .unwrap_err()
            .contains("changed"));
    }
    fn external_fixture(dir: &Path) -> PathBuf {
        let example = include_str!("../../../examples/assets/normal-quad.gltf");
        let mut doc = json::parse(example).unwrap();
        let uri = doc["buffers"][0]["uri"].as_str().unwrap();
        let buffer = super::super::base64(uri.split_once(',').unwrap().1).unwrap();
        fs::write(dir.join("mesh.bin"), buffer).unwrap();
        doc["buffers"][0]["uri"] = "mesh.bin".into();
        for i in 0..2 {
            let uri = doc["images"][i]["uri"].as_str().unwrap();
            let bytes = super::super::base64(uri.split_once(',').unwrap().1).unwrap();
            let name = format!("image-{i}.png");
            fs::write(dir.join(&name), bytes).unwrap();
            doc["images"][i]["uri"] = name.into();
        }
        let path = dir.join("model.gltf");
        fs::write(&path, doc.dump()).unwrap();
        path
    }
    #[test]
    fn inspection_reports_missing_and_unsafe_dependencies() {
        let dir = TestDir::new();
        let source = external_fixture(&dir.0);
        let initial = inspect_gltf_dependencies(&source).unwrap();
        assert_eq!(initial.len(), 3);
        assert!(initial.iter().all(|d| d.fingerprint.is_ok()));
        let mut doc = json::parse(&fs::read_to_string(&source).unwrap()).unwrap();
        doc["images"][0]["uri"] = "missing.png".into();
        doc["images"][1]["uri"] = "../outside.png".into();
        fs::write(&source, doc.dump()).unwrap();
        let inspected = inspect_gltf_dependencies(&source).unwrap();
        assert_eq!(
            inspected.iter().filter(|d| d.fingerprint.is_err()).count(),
            2
        );
        assert!(inspected
            .iter()
            .any(|d| d.uri == "mesh.bin" && d.fingerprint.is_ok()));
    }
    #[test]
    fn model_fingerprints_include_sources_and_external_dependencies() {
        let dir = TestDir::new();
        let source = external_fixture(&dir.0);
        let first = model_fingerprint(&source).unwrap();
        let (snapshot, fingerprint) = import_model_snapshot(&source).unwrap();
        assert_eq!(fingerprint, first);
        assert_eq!(snapshot, super::super::import_model(&source).unwrap());
        let original = fs::read(&source).unwrap();
        let mut edited = original.clone();
        edited.push(b' ');
        fs::write(&source, edited).unwrap();
        assert_ne!(model_fingerprint(&source).unwrap(), first);
        fs::write(&source, original).unwrap();
        assert_eq!(model_fingerprint(&source).unwrap(), first);
        fs::write(dir.0.join("mesh.bin"), b"changed").unwrap();
        assert_ne!(model_fingerprint(&source).unwrap(), first);
        fs::remove_file(dir.0.join("mesh.bin")).unwrap();
        assert!(model_fingerprint(&source).is_err());
    }
    #[test]
    fn obj_fingerprints_include_material_libraries() {
        let dir = TestDir::new();
        let source = dir.0.join("model.obj");
        fs::write(
            &source,
            "mtllib model.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
        )
        .unwrap();
        let material = dir.0.join("model.mtl");
        fs::write(&material, "newmtl paint\nKd 1 0 0\n").unwrap();
        let initial = model_fingerprint(&source).unwrap();
        let (snapshot, fingerprint) = import_model_snapshot(&source).unwrap();
        assert_eq!(fingerprint, initial);
        assert_eq!(snapshot, super::super::import_model(&source).unwrap());
        fs::write(&material, "newmtl paint\nKd 0 1 0\n").unwrap();
        assert_ne!(model_fingerprint(&source).unwrap(), initial);
        fs::remove_file(material).unwrap();
        assert!(model_fingerprint(&source).is_err());
    }
    #[test]
    fn cache_tracks_external_dependencies_and_rebuilds_after_changes() {
        let dir = TestDir::new();
        let source = external_fixture(&dir.0);
        let cache = dir.0.join("cache");
        let first = import_gltf_cached(&source, &cache).unwrap();
        assert_eq!(first.state, CacheState::Built);
        assert_eq!(first.dependencies.len(), 3);
        let second = import_gltf_cached(&source, &cache).unwrap();
        assert_eq!(second.state, CacheState::Hit);
        assert_eq!(first.asset, second.asset);
        let image = fs::read(dir.0.join("image-1.png")).unwrap();
        fs::write(dir.0.join("image-0.png"), image).unwrap();
        let changed = import_gltf_cached(&source, &cache).unwrap();
        assert_eq!(changed.state, CacheState::Built);
        assert_ne!(changed.dependencies, first.dependencies);
        assert_ne!(changed.asset.id, first.asset.id);
        assert_eq!(
            import_gltf_cached(&source, &cache).unwrap().state,
            CacheState::Hit
        );
    }
    #[test]
    fn jpeg_gltf_dependencies_are_cached_and_invalidated() {
        let dir = TestDir::new();
        let source = external_fixture(&dir.0);
        let mut doc = json::parse(&fs::read_to_string(&source).unwrap()).unwrap();
        doc["images"][0]["uri"] = "image-0.jpg".into();
        fs::write(&source, doc.dump()).unwrap();
        let jpeg = include_bytes!("../../../examples/assets/texture-test.jpg");
        fs::write(dir.0.join("image-0.jpg"), jpeg).unwrap();
        let cache = dir.0.join("cache");
        let first = import_gltf_cached(&source, &cache).unwrap();
        assert_eq!(first.state, CacheState::Built);
        assert_eq!(
            import_gltf_cached(&source, &cache).unwrap().state,
            CacheState::Hit
        );
        let mut changed = jpeg.to_vec();
        changed.push(0);
        fs::write(dir.0.join("image-0.jpg"), changed).unwrap();
        let rebuilt = import_gltf_cached(&source, &cache).unwrap();
        assert_eq!(rebuilt.state, CacheState::Built);
        assert_ne!(first.dependencies, rebuilt.dependencies);
    }
    #[test]
    fn corrupt_cache_is_rebuilt_and_unavailable_cache_does_not_block_import() {
        let dir = TestDir::new();
        let source = external_fixture(&dir.0);
        let cache = dir.0.join("cache");
        let first = import_gltf_cached(&source, &cache).unwrap();
        let subdir = fs::read_dir(&cache)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let product = fs::read_dir(subdir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::write(product, b"corrupt").unwrap();
        let rebuilt = import_gltf_cached(&source, &cache).unwrap();
        assert_eq!(rebuilt.state, CacheState::Built);
        assert_eq!(rebuilt.asset, first.asset);
        let blocked = dir.0.join("not-a-directory");
        fs::write(&blocked, b"x").unwrap();
        let result = import_gltf_cached(&source, &blocked).unwrap();
        assert!(matches!(result.state, CacheState::Bypassed(_)));
        assert_eq!(result.asset, first.asset);
    }
    #[test]
    fn missing_or_unsafe_dependencies_never_reuse_a_cached_product() {
        let dir = TestDir::new();
        let source = external_fixture(&dir.0);
        let cache = dir.0.join("cache");
        import_gltf_cached(&source, &cache).unwrap();
        fs::remove_file(dir.0.join("mesh.bin")).unwrap();
        assert!(import_gltf_cached(&source, &cache).is_err());
        let text = fs::read_to_string(&source)
            .unwrap()
            .replace("mesh.bin", "../mesh.bin");
        fs::write(&source, text).unwrap();
        assert!(import_gltf_cached(&source, &cache).is_err());
    }
    #[test]
    fn source_edits_invalidate_and_embedded_files_are_supported() {
        let dir = TestDir::new();
        let path = dir.0.join("pyramid.gltf");
        let text = include_str!("../../../examples/assets/pyramid.gltf");
        fs::write(&path, text).unwrap();
        let cache = dir.0.join("cache");
        let first = import_gltf_cached(&path, &cache).unwrap();
        assert!(first.dependencies.is_empty());
        assert_eq!(
            import_gltf_cached(&path, &cache).unwrap().state,
            CacheState::Hit
        );
        fs::write(&path, text.replace("0.72", "0.62")).unwrap();
        let changed = import_gltf_cached(&path, &cache).unwrap();
        assert_eq!(changed.state, CacheState::Built);
        assert_ne!(changed.asset.id, first.asset.id);
    }
}
