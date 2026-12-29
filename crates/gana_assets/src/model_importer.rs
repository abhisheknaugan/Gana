//! Registered static model importers. Importers own format-specific validation.
use crate::{DependencyInspection, ImportNotice, SourceDependency};
use gana_core::MeshAsset;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, OnceLock, RwLock};

/// A static model format. Dependencies use portable source-relative URIs.
/// Change `version` when conversion semantics change.
pub trait ModelImporter: Send + Sync {
    fn id(&self) -> &'static str;
    fn version(&self) -> &'static str;
    fn extensions(&self) -> &'static [&'static str];
    fn import(&self, path: &Path) -> Result<MeshAsset, String>;
    fn dependencies(&self, path: &Path) -> Result<Vec<DependencyInspection>, String>;
    fn compatibility(&self, path: &Path) -> Result<Vec<ImportNotice>, String>;

    /// Override for formats that can exceed a single mesh's capacity.
    fn sections(&self, path: &Path) -> Result<Vec<MeshAsset>, String> {
        self.import(path).map(|asset| vec![asset])
    }
}

struct Builtin(bool);

impl ModelImporter for Builtin {
    fn id(&self) -> &'static str {
        if self.0 {
            "gana.gltf"
        } else {
            "gana.obj"
        }
    }
    fn version(&self) -> &'static str {
        if self.0 {
            "11"
        } else {
            "7"
        }
    }
    fn extensions(&self) -> &'static [&'static str] {
        if self.0 {
            &["gltf", "glb"]
        } else {
            &["obj"]
        }
    }
    fn import(&self, path: &Path) -> Result<MeshAsset, String> {
        if self.0 {
            crate::import_gltf(path)
        } else {
            crate::import_obj(path)
        }
    }
    fn dependencies(&self, path: &Path) -> Result<Vec<DependencyInspection>, String> {
        if self.0 {
            crate::inspect_gltf_dependencies(path)
        } else {
            crate::inspect_obj_dependencies(path)
        }
    }
    fn compatibility(&self, path: &Path) -> Result<Vec<ImportNotice>, String> {
        if self.0 {
            crate::inspect_gltf_compatibility(path)
        } else {
            crate::inspect_obj_compatibility(path)
        }
    }
    fn sections(&self, path: &Path) -> Result<Vec<MeshAsset>, String> {
        if self.0 {
            crate::import_gltf_sections(path)
        } else {
            crate::import_obj_sections(path)
        }
    }
}

/// An explicit registry can also be used independently of the editor registry.
#[derive(Default)]
pub struct ModelImporterRegistry {
    formats: BTreeMap<String, Arc<dyn ModelImporter>>,
}

impl ModelImporterRegistry {
    pub fn with_builtins() -> Self {
        let mut registry = Self::default();
        registry.register(Arc::new(Builtin(true))).unwrap();
        registry.register(Arc::new(Builtin(false))).unwrap();
        registry
    }

    /// Registration is atomic and never replaces an existing format or ID.
    pub fn register(&mut self, importer: Arc<dyn ModelImporter>) -> Result<(), String> {
        let id = importer.id();
        if id.is_empty()
            || importer.version().is_empty()
            || importer.extensions().is_empty()
            || self.formats.values().any(|other| other.id() == id)
        {
            return Err("Invalid or duplicate model importer ID".into());
        }
        let mut extensions = std::collections::BTreeSet::new();
        for &extension in importer.extensions() {
            if extension.is_empty()
                || !extension
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                || ["png", "jpg", "jpeg", "tga", "bmp", "wav", "ogg", "oga"].contains(&extension)
                || self.formats.contains_key(extension)
                || !extensions.insert(extension)
            {
                return Err(format!("Invalid or duplicate model extension {extension}"));
            }
        }
        for extension in extensions {
            self.formats.insert(extension.into(), Arc::clone(&importer));
        }
        Ok(())
    }

    pub fn importer(&self, path: &Path) -> Option<Arc<dyn ModelImporter>> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        self.formats.get(&extension).cloned()
    }

    pub fn formats(&self) -> impl Iterator<Item = &str> {
        self.formats.keys().map(String::as_str)
    }
}

fn registry() -> &'static RwLock<ModelImporterRegistry> {
    static REGISTRY: OnceLock<RwLock<ModelImporterRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(ModelImporterRegistry::with_builtins()))
}

/// Register a format for model discovery and import in this process.
pub fn register_model_importer(importer: Arc<dyn ModelImporter>) -> Result<(), String> {
    registry()
        .write()
        .map_err(|_| "Model importer registry is unavailable")?
        .register(importer)
}

/// Registered extensions for file pickers and format discovery.
pub fn registered_model_extensions() -> Result<Vec<String>, String> {
    Ok(registry()
        .read()
        .map_err(|_| "Model importer registry is unavailable")?
        .formats()
        .map(str::to_owned)
        .collect())
}

pub(crate) fn find(path: &Path) -> Result<Arc<dyn ModelImporter>, String> {
    registry()
        .read()
        .map_err(|_| "Model importer registry is unavailable")?
        .importer(path)
        .ok_or_else(|| format!("No model importer registered for {}", path.display()))
}

pub(crate) fn supports(path: &Path) -> bool {
    registry()
        .read()
        .ok()
        .and_then(|r| r.importer(path))
        .is_some()
}

pub(crate) fn builtin(path: &Path) -> bool {
    path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
        ["gltf", "glb", "obj"]
            .iter()
            .any(|ext| s.eq_ignore_ascii_case(ext))
    })
}

/// Fingerprint source contents, importer version and declared dependencies.
pub(crate) fn fingerprint(path: &Path) -> Result<String, String> {
    fingerprint_with_dependencies(path).map(|(key, _)| key)
}

pub(crate) fn fingerprint_with_dependencies(
    path: &Path,
) -> Result<(String, Vec<SourceDependency>), String> {
    let importer = find(path)?;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Expected a regular model source".into());
    }
    let source =
        crate::digest::digest_reader(std::io::BufReader::new(file)).map_err(|e| e.to_string())?;
    let mut dependencies = importer.dependencies(path)?;
    dependencies.sort_by(|a, b| a.uri.cmp(&b.uri));
    let mut manifest = Vec::new();
    let mut field = |bytes: &[u8]| {
        manifest.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        manifest.extend_from_slice(bytes);
    };
    field(importer.id().as_bytes());
    field(importer.version().as_bytes());
    field(crate::source_name(path).as_bytes());
    field(
        path.extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase()
            .as_bytes(),
    );
    field(&source);
    let mut previous = None;
    let mut records = Vec::with_capacity(dependencies.len());
    for dependency in dependencies {
        if previous.as_ref() == Some(&dependency.uri) {
            return Err("Duplicate model dependency".into());
        }
        let hash = dependency.fingerprint?;
        field(dependency.uri.as_bytes());
        field(hash.as_bytes());
        previous = Some(dependency.uri.clone());
        records.push(SourceDependency {
            uri: dependency.uri,
            fingerprint: hash,
        });
    }
    Ok((
        crate::digest::hex(&crate::digest::digest(&manifest)),
        records,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FixtureImporter;
    impl ModelImporter for FixtureImporter {
        fn id(&self) -> &'static str {
            "test.fixture"
        }
        fn version(&self) -> &'static str {
            "1"
        }
        fn extensions(&self) -> &'static [&'static str] {
            &["ganatestmodel"]
        }
        fn import(&self, path: &Path) -> Result<MeshAsset, String> {
            let contents = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
            if contents == "change" {
                std::fs::write(path, "changed").map_err(|e| e.to_string())?;
            }
            let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples/assets/textured-quad.gltf");
            crate::import_gltf(&fixture)
        }
        fn dependencies(&self, path: &Path) -> Result<Vec<DependencyInspection>, String> {
            Ok(vec![crate::inspect_model_file_dependency(
                path,
                "dependency.bin",
            )])
        }
        fn compatibility(&self, _: &Path) -> Result<Vec<ImportNotice>, String> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn registered_importer_participates_in_discovery_and_snapshots() {
        let mut local = ModelImporterRegistry::with_builtins();
        local.register(Arc::new(FixtureImporter)).unwrap();
        assert!(local.register(Arc::new(FixtureImporter)).is_err());
        assert!(local.importer(Path::new("MODEL.GANATESTMODEL")).is_some());
        register_model_importer(Arc::new(FixtureImporter)).unwrap();
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-importer-{nonce}"));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("model.ganatestmodel");
        std::fs::write(&path, "model").unwrap();
        std::fs::write(root.join("dependency.bin"), "first").unwrap();
        assert_eq!(
            crate::ContentKind::from_path(&path),
            Some(crate::ContentKind::Model)
        );
        let mut assets = crate::AssetRegistry::default();
        let indexed = assets.index_model(&root, "model.ganatestmodel").unwrap();
        assert!(indexed.unavailable.is_empty());
        assert_eq!(
            assets
                .assets()
                .get(&indexed.source)
                .unwrap()
                .dependencies()
                .len(),
            1
        );
        assert!(crate::validate_content(&root, Path::new("model.ganatestmodel")).is_ok());
        let (asset, first) = crate::import_model_snapshot(&path).unwrap();
        assert!(!asset.mesh.vertices().is_empty());
        assert_eq!(
            crate::import_model_sections_snapshot(&path).unwrap().1,
            first
        );
        let cache = root.join("cache");
        let built = crate::import_model_cached(&path, &cache).unwrap();
        assert_eq!(built.state, crate::CacheState::Built);
        assert_eq!(built.dependencies.len(), 1);
        let hit = crate::import_model_cached(&path, &cache).unwrap();
        assert_eq!(hit.state, crate::CacheState::Hit);
        assert_eq!(hit.asset, built.asset);
        std::fs::write(root.join("dependency.bin"), "second").unwrap();
        assert_ne!(crate::model_fingerprint(&path).unwrap(), first);
        let rebuilt = crate::import_model_cached(&path, &cache).unwrap();
        assert_eq!(rebuilt.state, crate::CacheState::Built);
        assert_ne!(rebuilt.dependencies, built.dependencies);
        let blocked = root.join("blocked");
        std::fs::write(&blocked, "file").unwrap();
        assert!(matches!(
            crate::import_model_cached(&path, &blocked).unwrap().state,
            crate::CacheState::Bypassed(_)
        ));
        std::fs::write(&path, "change").unwrap();
        assert!(crate::import_model_snapshot(&path)
            .unwrap_err()
            .contains("changed"));
        std::fs::write(&path, "change").unwrap();
        assert!(crate::import_model_cached(&path, &cache)
            .unwrap_err()
            .contains("changed"));
        std::fs::remove_file(root.join("dependency.bin")).unwrap();
        assert!(crate::import_model_cached(&path, &cache).is_err());
        assert!(crate::inspect_model_file_dependency(&path, "../outside")
            .fingerprint
            .is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
