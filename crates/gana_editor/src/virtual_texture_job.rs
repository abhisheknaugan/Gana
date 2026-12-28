//! Background compilation of a PNG into a new virtual texture product.
use gana_core::{MaterialTextureChannel, TextureUsage, VirtualTextureSource};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

pub struct VirtualTextureJob {
    result: mpsc::Receiver<Result<PathBuf, String>>,
}

/// Resolve a selected PNG inside the indexed content folder.
pub fn selected_png(root: &Path, relative: &Path) -> Option<PathBuf> {
    if !relative.extension()?.to_str()?.eq_ignore_ascii_case("png") || relative.is_absolute() {
        return None;
    }
    let root = root.canonicalize().ok()?;
    let path = root.join(relative).canonicalize().ok()?;
    (path.starts_with(&root) && path.is_file()).then_some(path)
}

/// Validate a selected product and convert it to a portable project reference.
pub fn project_manifest(
    root: &Path,
    path: &Path,
    channel: MaterialTextureChannel,
) -> Result<String, String> {
    let root = root
        .canonicalize()
        .map_err(|e| format!("Invalid project folder: {e}"))?;
    let path = path
        .canonicalize()
        .map_err(|e| format!("Cannot resolve virtual texture: {e}"))?;
    let relative = path
        .strip_prefix(&root)
        .map_err(|_| "Virtual texture must be inside the project folder")?;
    if !path.is_file()
        || !path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("gvt"))
    {
        return Err("Select a virtual texture manifest".into());
    }
    let source = gana_assets::FileVirtualTexture::open(&path)?;
    if source.usage() != channel.usage() {
        return Err(format!("Virtual texture usage does not match {channel:?}"));
    }
    relative
        .to_str()
        .map(|s| s.replace('\\', "/"))
        .ok_or_else(|| "Project path is not valid UTF-8".into())
}

impl VirtualTextureJob {
    pub fn start(input: PathBuf, output: PathBuf, usage: TextureUsage) -> Result<Self, String> {
        let (sender, result) = mpsc::channel();
        std::thread::Builder::new()
            .name("gana-virtual-texture-build".into())
            .spawn(move || {
                let result = (|| {
                    gana_assets::build_virtual_texture(&input, &output, 256, usage)?;
                    let manifest = output.join("pages.gvt");
                    gana_assets::FileVirtualTexture::open(&manifest)?;
                    Ok(manifest)
                })();
                let _ = sender.send(result);
            })
            .map_err(|e| format!("Cannot start virtual texture build: {e}"))?;
        Ok(Self { result })
    }

    pub fn poll(&self) -> Option<Result<PathBuf, String>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err("Virtual texture worker stopped".into()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant, SystemTime};

    #[test]
    fn builds_selected_png_without_overwriting_existing_products() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "gana-editor-virtual-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&root).unwrap();
        let image = gana_core::Texture::new(2, 2, [10, 20, 30, 255].repeat(4)).unwrap();
        std::fs::write(
            root.join("source.PNG"),
            gana_assets::encode_png_texture(&image),
        )
        .unwrap();
        let input = selected_png(&root, Path::new("source.PNG")).unwrap();
        assert!(selected_png(&root, Path::new("../source.PNG")).is_none());
        assert!(selected_png(&root, &input).is_none());
        let wait = |job: VirtualTextureJob| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Some(result) = job.poll() {
                    break result;
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let output = root.join("product");
        let manifest = wait(
            VirtualTextureJob::start(input.clone(), output.clone(), TextureUsage::Normal).unwrap(),
        )
        .unwrap();
        let original = std::fs::read(&manifest).unwrap();
        assert_eq!(
            project_manifest(&root, &manifest, MaterialTextureChannel::Normal).unwrap(),
            "product/pages.gvt"
        );
        assert!(project_manifest(&root, &manifest, MaterialTextureChannel::BaseColor).is_err());
        assert!(project_manifest(
            &output,
            &root.join("source.PNG"),
            MaterialTextureChannel::Normal
        )
        .is_err());
        assert!(project_manifest(
            &root,
            &root.join("source.PNG"),
            MaterialTextureChannel::Normal
        )
        .is_err());
        assert!(
            wait(VirtualTextureJob::start(input, output, TextureUsage::Color).unwrap()).is_err()
        );
        assert_eq!(std::fs::read(manifest).unwrap(), original);
        std::fs::remove_dir_all(root).unwrap();
    }
}
