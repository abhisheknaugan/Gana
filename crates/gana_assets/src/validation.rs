//! Read-only validation of individual project content sources.
use crate::{ContentKind, ImportNotice};
use std::path::Path;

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
            let clip = crate::import_wav(&path)?;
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
}
