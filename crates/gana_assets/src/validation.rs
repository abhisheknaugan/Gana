//! Read-only validation of individual project content sources.
use crate::{ContentAsset, ContentCatalog, ContentKind, ImportNotice};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub enum ContentDetails {
    Model {
        vertices: usize,
        triangles: usize,
    },
    Texture {
        width: u32,
        height: u32,
    },
    Audio {
        sample_rate: u32,
        channels: usize,
        seconds: f64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContentValidation {
    pub details: ContentDetails,
    pub notices: Vec<ImportNotice>,
    pub missing_dependencies: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContentAuditEntry {
    pub source: PathBuf,
    pub result: Result<ContentValidation, String>,
}

/// Incremental, read-only validation of a catalog snapshot.
pub struct ContentAudit {
    root: PathBuf,
    assets: Vec<ContentAsset>,
    cursor: usize,
    results: Vec<ContentAuditEntry>,
}

impl ContentAudit {
    pub fn new(catalog: &ContentCatalog) -> Self {
        Self {
            root: catalog.root.clone(),
            assets: catalog.assets.clone(),
            cursor: 0,
            results: Vec::new(),
        }
    }

    /// Validate at most 128 sources per call. A zero budget makes no changes.
    pub fn step(&mut self, budget: usize) -> usize {
        let end = self
            .cursor
            .saturating_add(budget.min(128))
            .min(self.assets.len());
        let start = self.cursor;
        for asset in &self.assets[start..end] {
            self.results.push(ContentAuditEntry {
                source: asset.relative_path.clone(),
                result: validate_content(&self.root, &asset.relative_path),
            });
        }
        self.cursor = end;
        end - start
    }

    pub fn progress(&self) -> (usize, usize) {
        (self.cursor, self.assets.len())
    }
    pub fn is_complete(&self) -> bool {
        self.cursor == self.assets.len()
    }
    pub fn results(&self) -> &[ContentAuditEntry] {
        &self.results
    }
}

/// Decode one source without writing a cache or modifying the project.
pub fn validate_content(root: &Path, relative: &Path) -> Result<ContentValidation, String> {
    if relative
        .components()
        .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err("Expected a project-relative content path".into());
    }
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let path = root
        .join(relative)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if !path.starts_with(&root) || !path.is_file() {
        return Err("Content source leaves the project folder".into());
    }
    let kind = ContentKind::from_path(&path).ok_or("Unsupported content format")?;
    let mut notices = Vec::new();
    let mut missing_dependencies = Vec::new();
    let details = match kind {
        ContentKind::Model => {
            notices = crate::inspect_model_compatibility(&path)?;
            for dependency in crate::inspect_model_dependencies(&path)? {
                if let Err(error) = dependency.fingerprint {
                    missing_dependencies.push((dependency.uri, error));
                }
            }
            let asset = crate::import_model(&path)?;
            ContentDetails::Model {
                vertices: asset.mesh.vertices().len(),
                triangles: asset.mesh.triangles().len(),
            }
        }
        ContentKind::Texture => {
            let image = crate::import_texture(&path)?;
            ContentDetails::Texture {
                width: image.width(),
                height: image.height(),
            }
        }
        ContentKind::Audio => {
            let clip = crate::import_audio(&path)?;
            ContentDetails::Audio {
                sample_rate: clip.sample_rate(),
                channels: clip.channels(),
                seconds: clip.duration(),
            }
        }
    };
    Ok(ContentValidation {
        details,
        notices,
        missing_dependencies,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_real_sources_and_rejects_paths_outside_the_project() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets");
        let image = validate_content(&root, Path::new("texture-test.jpg")).unwrap();
        assert_eq!(
            image.details,
            ContentDetails::Texture {
                width: 2,
                height: 2
            }
        );
        let model = validate_content(&root, Path::new("courtyard.obj")).unwrap();
        assert!(matches!(
            model.details,
            ContentDetails::Model { triangles: 1.., .. }
        ));
        assert!(model.missing_dependencies.is_empty());
        assert!(validate_content(&root, Path::new("../assets/texture-test.jpg")).is_err());
        assert!(validate_content(&root, Path::new("missing.png")).is_err());
    }

    #[test]
    fn audit_resumes_and_preserves_failures() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets");
        let mut catalog = crate::scan_content_folder(&root).unwrap();
        catalog.assets.truncate(1);
        catalog.assets.push(ContentAsset {
            relative_path: "missing.png".into(),
            bytes: 0,
            kind: ContentKind::Texture,
        });
        let mut audit = ContentAudit::new(&catalog);
        assert_eq!(audit.step(0), 0);
        assert_eq!(audit.step(1), 1);
        assert_eq!(audit.progress(), (1, 2));
        assert!(!audit.is_complete());
        assert_eq!(audit.step(128), 1);
        assert!(audit.is_complete());
        assert!(audit.results()[1].result.is_err());
        assert_eq!(audit.step(1), 0);
    }
}
