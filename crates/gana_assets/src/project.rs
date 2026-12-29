//! Read-only indexes of source content in a selected project folder.
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ContentKind {
    Model,
    Texture,
    Audio,
}

impl ContentKind {
    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        if crate::model_importer::supports(path) {
            return Some(Self::Model);
        }
        match extension.as_str() {
            "png" | "jpg" | "jpeg" | "tga" | "bmp" => Some(Self::Texture),
            "wav" | "ogg" | "oga" => Some(Self::Audio),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentAsset {
    pub relative_path: PathBuf,
    pub bytes: u64,
    pub kind: ContentKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentCatalog {
    pub root: PathBuf,
    pub assets: Vec<ContentAsset>,
}

impl ContentCatalog {
    /// Separate model entries for the project browser without duplicating paths.
    /// Both resulting catalogs preserve the input order.
    pub fn split_models(self) -> (ProjectCatalog, Self) {
        let model_count = self
            .assets
            .iter()
            .filter(|a| a.kind == ContentKind::Model)
            .count();
        let mut models = Vec::with_capacity(model_count);
        let mut media = Vec::with_capacity(self.assets.len() - model_count);
        for asset in self.assets {
            if asset.kind == ContentKind::Model {
                models.push(ProjectAsset {
                    relative_path: asset.relative_path,
                    bytes: asset.bytes,
                });
            } else {
                media.push(asset);
            }
        }
        (
            ProjectCatalog {
                root: self.root.clone(),
                assets: models,
            },
            Self {
                root: self.root,
                assets: media,
            },
        )
    }

    /// Search source paths without decoding assets. Results follow the catalog's stable order.
    pub fn matching(&self, query: &str, kind: Option<ContentKind>) -> Vec<&ContentAsset> {
        let query = query.to_lowercase();
        self.assets
            .iter()
            .filter(|asset| {
                kind.is_none_or(|kind| asset.kind == kind)
                    && asset
                        .relative_path
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&query)
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectAsset {
    /// Path relative to the selected folder.
    pub relative_path: PathBuf,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectCatalog {
    pub root: PathBuf,
    pub assets: Vec<ProjectAsset>,
}

impl ProjectCatalog {
    pub fn matching(&self, query: &str) -> Vec<&ProjectAsset> {
        let query = query.to_lowercase();
        self.assets
            .iter()
            .filter(|asset| {
                asset
                    .relative_path
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&query)
            })
            .collect()
    }
    pub fn source_path(&self, asset: &ProjectAsset) -> PathBuf {
        self.root.join(&asset.relative_path)
    }
}

/// Scan without importing models. Symlinks and inaccessible entries are handled explicitly.
pub fn scan_asset_folder(root: &Path) -> Result<ProjectCatalog, String> {
    Ok(scan_content_folder(root)?.split_models().0)
}

/// Incremental directory traversal. Each batch bounds filesystem operations,
/// including opening and closing directories. Symlinks are never followed.
pub struct ContentFolderScan {
    root: PathBuf,
    pending: Vec<PathBuf>,
    current: Option<std::fs::ReadDir>,
    entries: usize,
}

impl ContentFolderScan {
    pub fn new(root: &Path) -> Result<Self, String> {
        let root = root
            .canonicalize()
            .map_err(|e| format!("{}: {e}", root.display()))?;
        if !root.is_dir() {
            return Err("Asset folder is not a directory".into());
        }
        Ok(Self {
            pending: vec![root.clone()],
            root,
            current: None,
            entries: 0,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn entries_scanned(&self) -> usize {
        self.entries
    }

    /// Returns None when traversal is complete. Batch order follows the filesystem.
    pub fn next_batch(&mut self, operations: usize) -> Result<Option<Vec<ContentAsset>>, String> {
        if operations == 0 {
            return Err("Scan batch size must be positive".into());
        }
        let mut assets = Vec::new();
        for _ in 0..operations {
            let Some(current) = self.current.as_mut() else {
                let Some(dir) = self.pending.pop() else {
                    return Ok(if assets.is_empty() {
                        None
                    } else {
                        Some(assets)
                    });
                };
                self.current =
                    Some(std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?);
                continue;
            };
            let Some(entry) = current.next() else {
                self.current = None;
                continue;
            };
            let entry = entry.map_err(|e| e.to_string())?;
            self.entries = self.entries.saturating_add(1);
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                self.pending.push(path);
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let Some(content_kind) = ContentKind::from_path(&path) else {
                continue;
            };
            let bytes = entry.metadata().map_err(|e| e.to_string())?.len();
            let relative_path = path
                .strip_prefix(&self.root)
                .map_err(|_| "Asset outside project folder")?
                .to_owned();
            assets.push(ContentAsset {
                relative_path,
                bytes,
                kind: content_kind,
            });
        }
        Ok(Some(assets))
    }
}

/// Index supported models, textures and audio without decoding their contents.
pub fn scan_content_folder(root: &Path) -> Result<ContentCatalog, String> {
    let mut scan = ContentFolderScan::new(root)?;
    let mut assets = Vec::new();
    while let Some(batch) = scan.next_batch(1024)? {
        assets.extend(batch);
    }
    assets.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    Ok(ContentCatalog {
        root: scan.root,
        assets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitting_models_moves_paths_and_preserves_order() {
        let assets = [
            ("a.obj", ContentKind::Model),
            ("b.png", ContentKind::Texture),
            ("c.glb", ContentKind::Model),
            ("d.ogg", ContentKind::Audio),
        ]
        .into_iter()
        .map(|(path, kind)| ContentAsset {
            relative_path: path.into(),
            bytes: 7,
            kind,
        })
        .collect::<Vec<_>>();
        let model_path = assets[0]
            .relative_path
            .as_os_str()
            .as_encoded_bytes()
            .as_ptr();
        let (models, media) = ContentCatalog {
            root: "content".into(),
            assets,
        }
        .split_models();
        assert_eq!(
            models
                .assets
                .iter()
                .map(|a| a.relative_path.as_path())
                .collect::<Vec<_>>(),
            [Path::new("a.obj"), Path::new("c.glb")]
        );
        assert_eq!(
            media
                .assets
                .iter()
                .map(|a| a.relative_path.as_path())
                .collect::<Vec<_>>(),
            [Path::new("b.png"), Path::new("d.ogg")]
        );
        assert_eq!(
            model_path,
            models.assets[0]
                .relative_path
                .as_os_str()
                .as_encoded_bytes()
                .as_ptr()
        );
        assert_eq!(models.root, media.root);
    }

    #[test]
    #[ignore = "Creates a large temporary source catalog"]
    fn scans_beyond_previous_catalog_limits() {
        use std::time::{Instant, SystemTime, UNIX_EPOCH};
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-large-catalog-{nonce}"));
        std::fs::create_dir(&root).unwrap();
        for index in 0..50_001 {
            std::fs::File::create(root.join(format!("model-{index:05}.obj"))).unwrap();
        }
        let start = Instant::now();
        let catalog = scan_asset_folder(&root).unwrap();
        eprintln!("50,001 source models scanned in {:?}", start.elapsed());
        assert_eq!(catalog.assets.len(), 50_001);
        drop(catalog);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn content_catalog_classifies_and_filters_supported_files() {
        let root =
            std::env::temp_dir().join(format!("gana-content-catalog-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Textures")).unwrap();
        for path in [
            "rock.obj",
            "Textures/rock.JPEG",
            "Textures/mud.tga",
            "wind.WAV",
            "music.OGG",
            "ignored.txt",
        ] {
            std::fs::write(root.join(path), b"test").unwrap();
        }
        let catalog = scan_content_folder(&root).unwrap();
        let mut scan = ContentFolderScan::new(&root).unwrap();
        assert!(scan.next_batch(0).is_err());
        let mut incremental = Vec::new();
        while let Some(batch) = scan.next_batch(1).unwrap() {
            incremental.extend(batch);
        }
        incremental.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
        assert_eq!(incremental, catalog.assets);
        assert_eq!(scan.entries_scanned(), 7);
        assert!(scan.next_batch(1).unwrap().is_none());
        assert_eq!(catalog.assets.len(), 5);
        assert_eq!(catalog.matching("ROCK", None).len(), 2);
        assert_eq!(catalog.matching("", Some(ContentKind::Texture)).len(), 2);
        assert_eq!(catalog.matching("", Some(ContentKind::Audio)).len(), 2);
        assert_eq!(scan_asset_folder(&root).unwrap().assets.len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn scans_nested_models_and_filters_without_importing() {
        let root =
            std::env::temp_dir().join(format!("gana-project-catalog-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(root.join("models")).unwrap();
        std::fs::write(root.join("models/Tree.GLB"), b"abc").unwrap();
        std::fs::write(root.join("Rock.gltf"), b"1234").unwrap();
        std::fs::write(root.join("models/House.OBJ"), b"obj").unwrap();
        std::fs::write(root.join("ignore.png"), b"x").unwrap();
        let catalog = scan_asset_folder(&root).unwrap();
        assert_eq!(catalog.assets.len(), 3);
        let trees = catalog.matching("tree");
        assert_eq!(trees.len(), 1);
        assert_eq!(trees[0].bytes, 3);
        assert!(catalog.source_path(trees[0]).is_file());
        std::fs::remove_dir_all(root).unwrap();
    }
}
