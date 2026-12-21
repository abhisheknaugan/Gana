//! Explicit editor operations for the project asset registry.
use gana_assets::{AssetRegistry, ProjectCatalog, RegistryInspection};
use std::path::{Component, Path, PathBuf};

#[derive(Default)]
pub struct ProjectRegistry {
    registry: AssetRegistry,
    file: Option<PathBuf>,
    saved: Option<AssetRegistry>,
    focused: Option<String>,
    dirty: bool,
}

impl ProjectRegistry {
    pub fn dirty(&self) -> bool {
        self.dirty
    }

    pub fn focused(&self) -> Option<&str> {
        self.focused.as_deref()
    }

    pub fn focus(&mut self, catalog: &ProjectCatalog, index: usize) -> Result<(), String> {
        let asset = catalog.assets.get(index).ok_or("Unknown project model")?;
        let mut parts = Vec::new();
        for part in asset.relative_path.components() {
            let Component::Normal(part) = part else {
                return Err("Invalid project model path".into());
            };
            parts.push(part.to_str().ok_or("Model path must be valid Unicode")?);
        }
        let path = parts.join("/");
        self.registry.find(&path)?;
        self.focused = Some(path);
        Ok(())
    }

    pub fn index(&mut self, root: &Path) -> Result<RegistryInspection, String> {
        let source = self
            .focused
            .as_deref()
            .ok_or("Click a project model first")?;
        let before = self.registry.clone();
        let result = self.registry.index_gltf(root, source)?;
        self.dirty |= self.registry != before;
        Ok(result)
    }

    pub fn report(&self) -> Result<String, String> {
        let path = self
            .focused
            .as_deref()
            .ok_or("Click a project model first")?;
        self.report_path(path)
    }

    pub fn report_path(&self, path: &str) -> Result<String, String> {
        let id = self
            .registry
            .find(path)?
            .ok_or("Index this project model first")?;
        let asset = &self.registry.assets()[&id];
        let mut text = format!("{} (ID {})\n\nDirect dependencies", path, id.value());
        for dep in asset.dependencies().iter().take(50) {
            text.push_str(&format!("\n{}", self.registry.assets()[dep].source()));
        }
        let affected = self.registry.affected_by(id)?;
        text.push_str(&format!("\n\nAffected assets ({})", affected.len()));
        for dependent in affected.iter().filter(|&&other| other != id).take(50) {
            text.push_str(&format!("\n{}", self.registry.assets()[dependent].source()));
        }
        if asset.dependencies().len() > 50 || affected.len() > 51 {
            text.push_str("\nAdditional entries omitted.");
        }
        Ok(text)
    }

    pub fn project_path(root: &Path, file: &Path) -> Result<String, String> {
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        let file = file.canonicalize().map_err(|e| e.to_string())?;
        let relative = file
            .strip_prefix(root)
            .map_err(|_| "File is outside the project folder")?;
        relative
            .components()
            .map(|part| match part {
                Component::Normal(name) => name
                    .to_str()
                    .map(str::to_owned)
                    .ok_or("Path must be valid Unicode".into()),
                _ => Err("Invalid project path".into()),
            })
            .collect::<Result<Vec<_>, String>>()
            .map(|parts| parts.join("/"))
    }

    pub fn load(&mut self, path: &Path) -> Result<(), String> {
        let registry = AssetRegistry::load(path)?;
        self.saved = Some(registry.clone());
        self.registry = registry;
        self.file = Some(path.to_owned());
        self.dirty = false;
        Ok(())
    }

    /// Refuse to overwrite a registry changed since it was loaded or saved.
    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        let same_file = self.file.as_deref().is_some_and(|old| {
            old == path
                || old
                    .canonicalize()
                    .ok()
                    .zip(path.canonicalize().ok())
                    .is_some_and(|(a, b)| a == b)
        });
        if same_file {
            let current = AssetRegistry::load(path)?;
            if Some(&current) != self.saved.as_ref() {
                return Err(
                    "Registry changed on disk. Load it or save to a different file.".into(),
                );
            }
        }
        self.registry.save(path)?;
        self.saved = Some(self.registry.clone());
        self.file = Some(path.to_owned());
        self.dirty = false;
        Ok(())
    }

    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    pub fn indexed(&self) -> bool {
        self.focused
            .as_deref()
            .and_then(|p| self.registry.find(p).ok().flatten())
            .is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_detects_external_changes_without_losing_edits() {
        let root =
            std::env::temp_dir().join(format!("gana-editor-registry-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("model.gltf"), r#"{"asset":{"version":"2.0"}}"#).unwrap();
        let catalog = gana_assets::scan_asset_folder(&root).unwrap();
        let mut editor = ProjectRegistry::default();
        editor.focus(&catalog, 0).unwrap();
        editor.index(&root).unwrap();
        assert!(editor.dirty());
        assert!(editor.report().unwrap().contains("Affected assets"));
        let path = root.join("registry");
        editor.save(&path).unwrap();
        assert!(!editor.dirty());
        let mut external = AssetRegistry::load(&path).unwrap();
        external.register("external").unwrap();
        external.save(&path).unwrap();
        assert!(editor.save(&path).is_err());
        assert!(AssetRegistry::load(&path)
            .unwrap()
            .find("external")
            .unwrap()
            .is_some());
        editor.load(&path).unwrap();
        assert!(editor.indexed());
        std::fs::remove_dir_all(root).unwrap();
    }
}
