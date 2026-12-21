//! A read-only index of source models in a selected project folder.
use std::path::{Path, PathBuf};

const MAX_ENTRIES: usize = 50_000;
const MAX_MODELS: usize = 20_000;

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
    let root = root
        .canonicalize()
        .map_err(|e| format!("{}: {e}", root.display()))?;
    if !root.is_dir() {
        return Err("Asset folder is not a directory".into());
    }
    let mut pending = vec![root.clone()];
    let mut assets = Vec::new();
    let mut entries = 0usize;
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let entry = entry.map_err(|e| e.to_string())?;
            entries += 1;
            if entries > MAX_ENTRIES {
                return Err("Asset folder exceeds 50000 entries".into());
            }
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                pending.push(path);
                continue;
            }
            if !kind.is_file()
                || !path.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("gltf")
                        || ext.eq_ignore_ascii_case("glb")
                        || ext.eq_ignore_ascii_case("obj")
                })
            {
                continue;
            }
            if assets.len() >= MAX_MODELS {
                return Err("Asset folder exceeds 20000 models".into());
            }
            let bytes = entry.metadata().map_err(|e| e.to_string())?.len();
            let relative_path = path
                .strip_prefix(&root)
                .map_err(|_| "Asset outside project folder")?
                .to_owned();
            assets.push(ProjectAsset {
                relative_path,
                bytes,
            });
        }
    }
    assets.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    Ok(ProjectCatalog { root, assets })
}

#[cfg(test)]
mod tests {
    use super::*;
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
