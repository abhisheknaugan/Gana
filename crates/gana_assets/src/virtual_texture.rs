//! Offline virtual texture products and checked, on-demand page reads.
use gana_core::{Texture, TextureUsage, VirtualTextureSource, MAX_TEXTURE_SIDE};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A validated scene binding and its shared, file-backed page source.
pub struct ResolvedVirtualTextureBinding {
    pub binding: gana_core::VirtualTextureBinding,
    pub source: Arc<FileVirtualTexture>,
}

/// Resolve project-relative manifests without decoding their page pixels.
/// Repeated references share a single validated manifest.
pub fn resolve_virtual_texture_bindings(
    scene: &gana_core::Scene,
    project_root: &Path,
) -> Result<Vec<ResolvedVirtualTextureBinding>, String> {
    scene.validate_virtual_texture_bindings()?;
    let root = project_root
        .canonicalize()
        .map_err(|e| format!("Invalid project root: {e}"))?;
    let mut sources = BTreeMap::<String, Arc<FileVirtualTexture>>::new();
    let mut resolved = Vec::with_capacity(scene.virtual_texture_bindings.len());
    for binding in &scene.virtual_texture_bindings {
        let source = if let Some(source) = sources.get(&binding.manifest) {
            Arc::clone(source)
        } else {
            let path = root
                .join(&binding.manifest)
                .canonicalize()
                .map_err(|e| format!("Cannot resolve {}: {e}", binding.manifest))?;
            if !path.starts_with(&root) || !path.is_file() {
                return Err(format!(
                    "Virtual texture is outside the project: {}",
                    binding.manifest
                ));
            }
            let source = Arc::new(FileVirtualTexture::open(&path)?);
            sources.insert(binding.manifest.clone(), Arc::clone(&source));
            source
        };
        if source.usage() != binding.channel.usage() {
            return Err(format!(
                "Virtual texture usage does not match {:?}: {}",
                binding.channel, binding.manifest
            ));
        }
        resolved.push(ResolvedVirtualTextureBinding {
            binding: binding.clone(),
            source,
        });
    }
    Ok(resolved)
}

fn usage_name(usage: TextureUsage) -> &'static str {
    match usage {
        TextureUsage::Color => "color",
        TextureUsage::Data => "data",
        TextureUsage::Normal => "normal",
    }
}

fn grid(width: u32, height: u32, tile: u32, mip: u8) -> (u32, u32) {
    let span = u64::from(tile) << mip;
    (
        u64::from(width).div_ceil(span) as u32,
        u64::from(height).div_ceil(span) as u32,
    )
}

fn root(width: u32, height: u32, tile: u32) -> u8 {
    let count = width.max(height).div_ceil(tile);
    (u32::BITS - (count - 1).leading_zeros()) as u8
}

fn valid_layout(width: u32, height: u32, tile: u32) -> bool {
    width > 0 && height > 0 && (32..=MAX_TEXTURE_SIDE).contains(&tile) && tile.is_power_of_two()
}

#[cfg(test)]
mod scale_tests {
    use super::*;

    #[test]
    fn virtual_layout_accepts_large_source_dimensions() {
        assert!(valid_layout(16384, 8192, 128));
        assert_eq!(grid(16384, 8192, 128, 0), (128, 64));
        assert!(!valid_layout(0, 8192, 128));
    }
}

fn page_name(mip: u8, x: u32, y: u32) -> String {
    format!("m{mip}-{x}-{y}.png")
}

fn pad_page(image: &Texture, side: u32) -> Texture {
    let mut pixels = Vec::with_capacity(side as usize * side as usize * 4);
    for y in 0..side {
        for x in 0..side {
            let i = ((y.min(image.height() - 1) * image.width() + x.min(image.width() - 1)) * 4)
                as usize;
            pixels.extend_from_slice(&image.pixels()[i..i + 4]);
        }
    }
    Texture::new(side, side, pixels).expect("validated page dimensions")
}

/// Build a page pyramid in a new directory. Each page is independently readable.
/// A manifest is written only after all pages succeed.
pub fn build_virtual_texture(
    input: &Path,
    output: &Path,
    tile: u32,
    usage: TextureUsage,
) -> Result<(), String> {
    if !valid_layout(1, 1, tile) {
        return Err("Virtual texture tile must be a power of two from 32 to 1024".into());
    }
    std::fs::create_dir(output).map_err(|e| format!("Cannot create new output directory: {e}"))?;
    let mut files = Vec::new();
    let mut entries = BTreeMap::new();
    let mut write_page = |mip, x, y, page: Texture| -> Result<(), String> {
        let path = output.join(page_name(mip, x, y));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        files.push(path);
        use std::io::Write;
        file.write_all(&super::encode_png_texture(&page))
            .map_err(|e| e.to_string())?;
        entries.insert((mip, x, y), page.content_id());
        Ok(())
    };
    let result = (|| {
        let (width, height) = super::visit_png_texture_tiles(input, tile, |x, y, image| {
            write_page(0, x / tile, y / tile, pad_page(&image, tile))
        })?;
        for mip in 1..=root(width, height, tile) {
            let (cols, rows) = grid(width, height, tile, mip);
            let (child_cols, child_rows) = grid(width, height, tile, mip - 1);
            let half = tile / 2;
            for y in 0..rows {
                for x in 0..cols {
                    let mut children = Vec::with_capacity(4);
                    for cy in 0..2 {
                        for cx in 0..2 {
                            let sx = (x * 2 + cx).min(child_cols - 1);
                            let sy = (y * 2 + cy).min(child_rows - 1);
                            let child = super::import_png_texture(&output.join(page_name(
                                mip - 1,
                                sx,
                                sy,
                            )))?;
                            let small = child.next_mip(usage);
                            children.push((
                                small,
                                x * 2 + cx >= child_cols,
                                y * 2 + cy >= child_rows,
                            ));
                        }
                    }
                    let mut pixels = Vec::with_capacity(tile as usize * tile as usize * 4);
                    for py in 0..tile {
                        for px in 0..tile {
                            let (child, clamp_x, clamp_y) =
                                &children[((py / half) * 2 + px / half) as usize];
                            let sx = if *clamp_x { half - 1 } else { px % half };
                            let sy = if *clamp_y { half - 1 } else { py % half };
                            let i = ((sy * half + sx) * 4) as usize;
                            pixels.extend_from_slice(&child.pixels()[i..i + 4]);
                        }
                    }
                    write_page(mip, x, y, Texture::new(tile, tile, pixels)?)?;
                }
            }
        }
        Ok((width, height))
    })();
    let result = result.and_then(|(width, height)| {
        let mut manifest = format!(
            "gana-virtual-texture 1\n{width} {height} {tile} {}\n",
            usage_name(usage)
        );
        for ((mip, x, y), id) in &entries {
            use std::fmt::Write;
            writeln!(&mut manifest, "{mip} {x} {y} {id:016x}").unwrap();
        }
        let path = output.join("pages.gvt");
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        files.push(path);
        use std::io::Write;
        file.write_all(manifest.as_bytes())
            .map_err(|e| e.to_string())
    });
    if result.is_err() {
        for file in files {
            let _ = std::fs::remove_file(file);
        }
        let _ = std::fs::remove_dir(output);
    }
    result
}

/// A validated page table. Pixel data is opened and checked only on demand.
pub struct FileVirtualTexture {
    directory: PathBuf,
    width: u32,
    height: u32,
    tile: u32,
    usage: TextureUsage,
    pages: BTreeMap<(u8, u32, u32), u64>,
}

impl FileVirtualTexture {
    pub fn open(manifest: &Path) -> Result<Self, String> {
        let bytes = super::read_large_file(manifest)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| "Invalid virtual texture manifest")?;
        let mut lines = text.lines();
        if lines.next() != Some("gana-virtual-texture 1") {
            return Err("Unsupported virtual texture manifest".into());
        }
        let fields: Vec<_> = lines
            .next()
            .ok_or("Missing texture layout")?
            .split_whitespace()
            .collect();
        if fields.len() != 4 {
            return Err("Invalid texture layout".into());
        }
        let number = |s: &str| {
            s.parse::<u32>()
                .map_err(|_| "Invalid texture dimension".to_owned())
        };
        let (width, height, tile) = (number(fields[0])?, number(fields[1])?, number(fields[2])?);
        if !valid_layout(width, height, tile) {
            return Err("Invalid texture layout".into());
        }
        let usage = match fields[3] {
            "color" => TextureUsage::Color,
            "data" => TextureUsage::Data,
            "normal" => TextureUsage::Normal,
            _ => return Err("Invalid texture usage".into()),
        };
        let mut pages = BTreeMap::new();
        for line in lines {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() != 4 {
                return Err("Invalid texture page record".into());
            }
            let mip = u8::try_from(number(fields[0])?).map_err(|_| "Invalid mip")?;
            let (x, y) = (number(fields[1])?, number(fields[2])?);
            if mip > root(width, height, tile) {
                return Err("Invalid mip".into());
            }
            let (cols, rows) = grid(width, height, tile, mip);
            let id = u64::from_str_radix(fields[3], 16).map_err(|_| "Invalid page ID")?;
            if x >= cols || y >= rows || pages.insert((mip, x, y), id).is_some() {
                return Err("Invalid or duplicate texture page".into());
            }
        }
        let expected = (0..=root(width, height, tile))
            .try_fold(0usize, |total, mip| {
                let (x, y) = grid(width, height, tile, mip);
                (x as usize)
                    .checked_mul(y as usize)
                    .and_then(|n| total.checked_add(n))
            })
            .ok_or("Virtual texture page count overflow")?;
        if pages.len() != expected {
            return Err("Incomplete texture page table".into());
        }
        Ok(Self {
            directory: manifest.parent().unwrap_or(Path::new(".")).to_owned(),
            width,
            height,
            tile,
            usage,
            pages,
        })
    }
}

impl VirtualTextureSource for FileVirtualTexture {
    fn dimensions(&self) -> (u32, u32, u32) {
        (self.width, self.height, self.tile)
    }
    fn usage(&self) -> TextureUsage {
        self.usage
    }
    fn read_page(&self, mip: u8, x: u32, y: u32) -> Result<Texture, String> {
        let id = self
            .pages
            .get(&(mip, x, y))
            .ok_or("Unknown virtual texture page")?;
        let image = super::import_png_texture(&self.directory.join(page_name(mip, x, y)))?;
        if image.width() != self.tile || image.height() != self.tile || image.content_id() != *id {
            return Err("Virtual texture page checksum or size mismatch".into());
        }
        Ok(image)
    }
}

/// Copy checked virtual products into a bundle using their project-relative paths.
/// Existing files are verified and never overwritten. The manifest is installed
/// after its pages, so a failed copy cannot replace a referenced product.
pub fn copy_scene_virtual_textures(
    scene: &gana_core::Scene,
    source_roots: &[&Path],
    destination: &Path,
) -> Result<(), String> {
    use std::io::Write;
    scene.validate_virtual_texture_bindings()?;
    if scene.virtual_texture_bindings.is_empty() {
        return Ok(());
    }
    let destination = destination.canonicalize().map_err(|e| e.to_string())?;
    let mut products = BTreeMap::new();
    for binding in &scene.virtual_texture_bindings {
        if let Some(usage) = products.insert(binding.manifest.as_str(), binding.channel.usage()) {
            if usage != binding.channel.usage() {
                return Err(format!(
                    "Virtual texture usage mismatch for {}",
                    binding.manifest
                ));
            }
        }
    }
    for (manifest, usage) in products {
        let source_path = source_roots
            .iter()
            .find_map(|root| {
                let root = root.canonicalize().ok()?;
                let path = root.join(manifest).canonicalize().ok()?;
                (path.starts_with(&root) && path.is_file()).then_some(path)
            })
            .ok_or_else(|| format!("Missing virtual texture {manifest}"))?;
        let source = FileVirtualTexture::open(&source_path)?;
        if source.usage != usage {
            return Err(format!("Virtual texture usage mismatch for {manifest}"));
        }
        let manifest_bytes = super::read_large_file(&source_path)?;
        let relative = Path::new(manifest);
        let mut parent = destination.clone();
        if let Some(parts) = relative.parent() {
            for part in parts.components() {
                let std::path::Component::Normal(part) = part else {
                    return Err("Invalid virtual texture path".into());
                };
                parent.push(part);
                match std::fs::create_dir(&parent) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        if !std::fs::symlink_metadata(&parent)
                            .map_err(|e| e.to_string())?
                            .file_type()
                            .is_dir()
                        {
                            return Err(
                                "Virtual texture destination contains a non-directory".into()
                            );
                        }
                    }
                    Err(e) => return Err(e.to_string()),
                }
            }
        }
        let target = destination.join(relative);
        let existing_manifest = match std::fs::symlink_metadata(&target) {
            Ok(meta) => {
                if !meta.file_type().is_file() || super::read_large_file(&target)? != manifest_bytes
                {
                    return Err(format!(
                        "Virtual texture destination conflicts with {manifest}"
                    ));
                }
                true
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(e.to_string()),
        };
        let mut written = Vec::new();
        let result = (|| {
            for (&(mip, x, y), &expected) in &source.pages {
                let name = page_name(mip, x, y);
                let src = source.directory.join(&name);
                let dst = parent.join(&name);
                match std::fs::symlink_metadata(&dst) {
                    Ok(meta) => {
                        if !meta.file_type().is_file() {
                            return Err("Invalid virtual texture destination page".into());
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        if existing_manifest {
                            return Err("Existing virtual texture is incomplete".into());
                        }
                        if !std::fs::symlink_metadata(&src)
                            .map_err(|e| e.to_string())?
                            .file_type()
                            .is_file()
                        {
                            return Err("Invalid virtual texture source page".into());
                        }
                        let bytes = super::read_file(&src, 8 * 1024 * 1024)?;
                        let mut file = std::fs::OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(&dst)
                            .map_err(|e| e.to_string())?;
                        written.push(dst.clone());
                        file.write_all(&bytes)
                            .and_then(|()| file.sync_all())
                            .map_err(|e| e.to_string())?;
                    }
                    Err(e) => return Err(e.to_string()),
                }
                let page = super::import_png_texture(&dst)?;
                if page.width() != source.tile
                    || page.height() != source.tile
                    || page.content_id() != expected
                {
                    return Err("Virtual texture destination page checksum mismatch".into());
                }
            }
            if !existing_manifest {
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)
                    .map_err(|e| e.to_string())?;
                written.push(target.clone());
                file.write_all(&manifest_bytes)
                    .and_then(|()| file.sync_all())
                    .map_err(|e| e.to_string())?;
                drop(file);
                let copied = FileVirtualTexture::open(&target)?;
                if copied.width != source.width
                    || copied.height != source.height
                    || copied.tile != source.tile
                    || copied.usage != source.usage
                    || copied.pages != source.pages
                {
                    return Err("Virtual texture manifest changed during copy".into());
                }
            }
            Ok(())
        })();
        if result.is_err() {
            for path in written.into_iter().rev() {
                let _ = std::fs::remove_file(path);
            }
        }
        result?;
    }
    Ok(())
}

/// Save a portable bundle, publishing the directory only after products are copied.
pub fn save_bundle_with_virtual_textures(
    directory: &Path,
    scene: &gana_core::Scene,
    source_roots: &[&Path],
) -> Result<(), String> {
    use std::time::{SystemTime, UNIX_EPOCH};
    if std::fs::symlink_metadata(directory).is_ok() {
        return Err("Scene bundle destination already exists".into());
    }
    let parent = directory
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let staging = parent.join(format!(".gana-bundle-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&staging).map_err(|e| e.to_string())?;
    let result = (|| {
        let bundle = staging.join("bundle");
        gana_core::scene_io::save_bundle(&bundle, scene)?;
        copy_scene_virtual_textures(scene, source_roots, &bundle)?;
        crate::copy_scene_audio_streams(scene, source_roots, &bundle)?;
        if std::fs::symlink_metadata(directory).is_ok() {
            return Err("Scene bundle destination already exists".into());
        }
        std::fs::rename(bundle, directory).map_err(|e| e.to_string())
    })();
    if let (Ok(staged), Ok(parent)) = (staging.canonicalize(), parent.canonicalize()) {
        if staged.parent() == Some(parent.as_path()) && staged.file_name() == staging.file_name() {
            let _ = std::fs::remove_dir_all(staged);
        }
    }
    result
}

/// Publish a new world directory and its referenced virtual texture products.
/// The caller builds the world in the supplied staging directory. Failed builds
/// and failed product copies leave the destination unpublished.
pub fn export_world_with_virtual_textures(
    directory: &Path,
    scene: &gana_core::Scene,
    source_roots: &[&Path],
    build: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    use std::time::{SystemTime, UNIX_EPOCH};
    if std::fs::symlink_metadata(directory).is_ok() {
        return Err("World destination already exists".into());
    }
    scene.validate_virtual_texture_bindings()?;
    let parent = directory
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let staging = parent.join(format!(".gana-world-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&staging).map_err(|e| e.to_string())?;
    let result = (|| {
        let world = staging.join("world");
        build(&world)?;
        copy_scene_virtual_textures(scene, source_roots, &world)?;
        crate::copy_scene_audio_streams(scene, source_roots, &world)?;
        if std::fs::symlink_metadata(directory).is_ok() {
            return Err("World destination already exists".into());
        }
        std::fs::rename(world, directory).map_err(|e| e.to_string())
    })();
    if let (Ok(staged), Ok(parent)) = (staging.canonicalize(), parent.canonicalize()) {
        if staged.parent() == Some(parent.as_path()) && staged.file_name() == staging.file_name() {
            let _ = std::fs::remove_dir_all(staged);
        }
    }
    result
}

/// Install products before replacing the bundle manifest. Old products remain
/// available to readers holding the previous manifest.
pub fn update_bundle_with_virtual_textures(
    directory: &Path,
    scene: &gana_core::Scene,
    source_roots: &[&Path],
) -> Result<(), String> {
    gana_core::scene_io::load_bundle(directory)?;
    copy_scene_virtual_textures(scene, source_roots, directory)?;
    crate::copy_scene_audio_streams(scene, source_roots, directory)?;
    gana_core::scene_io::update_bundle(directory, scene)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{
        Material, MaterialTextureChannel, Mesh, MeshAsset, Scene, VirtualTextureBinding,
    };
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn virtual_normal_pages_preserve_unresolved_variance() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-normal-pages-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let pixels: Vec<_> = (0..64 * 64)
            .flat_map(|i| {
                if i % 2 == 0 {
                    [191, 128, 238, 255]
                } else {
                    [64, 127, 238, 255]
                }
            })
            .collect();
        let image = Texture::new(64, 64, pixels).unwrap();
        let input = root.join("normal.png");
        std::fs::write(&input, super::super::encode_png_texture(&image)).unwrap();
        build_virtual_texture(&input, &root.join("pages"), 32, TextureUsage::Normal).unwrap();
        let source = FileVirtualTexture::open(&root.join("pages/pages.gvt")).unwrap();
        let page = source.read_page(1, 0, 0).unwrap();
        assert_eq!(&page.pixels()[..4], &[128, 128, 238, 255]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn portable_bundle_preserves_products_and_rejects_conflicts() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-portable-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let project = root.join("project");
        let other = root.join("other");
        std::fs::create_dir(&project).unwrap();
        std::fs::create_dir(&other).unwrap();
        let input = root.join("source.png");
        let image = Texture::new(2, 2, [20, 40, 80, 255].repeat(4)).unwrap();
        std::fs::write(&input, super::super::encode_png_texture(&image)).unwrap();
        build_virtual_texture(&input, &project.join("product"), 32, TextureUsage::Color).unwrap();
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Material::default()], vec![0])
            .unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        let binding = VirtualTextureBinding {
            mesh,
            material: 0,
            channel: MaterialTextureChannel::BaseColor,
            manifest: "product/pages.gvt".into(),
        };
        scene.set_virtual_texture_binding(binding.clone()).unwrap();
        let bundle = root.join("bundle");
        save_bundle_with_virtual_textures(&bundle, &scene, &[&project]).unwrap();
        assert!(save_bundle_with_virtual_textures(&bundle, &scene, &[&project]).is_err());
        let relocated = root.join("relocated");
        std::fs::rename(&bundle, &relocated).unwrap();
        let loaded = gana_core::scene_io::load_bundle(&relocated).unwrap();
        assert_eq!(
            loaded.virtual_texture_bindings,
            scene.virtual_texture_bindings
        );
        let resolved = resolve_virtual_texture_bindings(&loaded, &relocated).unwrap();
        assert_eq!(
            resolved[0].source.read_page(0, 0, 0).unwrap().pixels()[..4],
            [20, 40, 80, 255]
        );
        update_bundle_with_virtual_textures(&relocated, &scene, &[&relocated]).unwrap();
        let different = Texture::new(2, 2, [90, 80, 70, 255].repeat(4)).unwrap();
        std::fs::write(&input, super::super::encode_png_texture(&different)).unwrap();
        build_virtual_texture(&input, &other.join("product"), 32, TextureUsage::Color).unwrap();
        assert!(
            update_bundle_with_virtual_textures(&relocated, &scene, &[&other, &relocated]).is_err()
        );
        assert_eq!(
            resolve_virtual_texture_bindings(&scene, &relocated).unwrap()[0]
                .source
                .read_page(0, 0, 0)
                .unwrap()
                .pixels()[..4],
            [20, 40, 80, 255]
        );
        std::fs::write(project.join("product").join(page_name(0, 0, 0)), b"invalid").unwrap();
        let failed = root.join("failed");
        assert!(save_bundle_with_virtual_textures(&failed, &scene, &[&project]).is_err());
        assert!(!failed.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn scene_bindings_share_checked_products_and_reject_wrong_usage() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "gana-virtual-resolve-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&root).unwrap();
        let image = Texture::new(2, 2, [20, 40, 80, 255].repeat(4)).unwrap();
        let input = root.join("source.png");
        std::fs::write(&input, super::super::encode_png_texture(&image)).unwrap();
        build_virtual_texture(&input, &root.join("product"), 32, TextureUsage::Color).unwrap();
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Material::default()], vec![0])
            .unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        let binding = VirtualTextureBinding {
            mesh,
            material: 0,
            channel: MaterialTextureChannel::BaseColor,
            manifest: "product/pages.gvt".into(),
        };
        scene.set_virtual_texture_binding(binding.clone()).unwrap();
        scene
            .set_virtual_texture_binding(VirtualTextureBinding {
                channel: MaterialTextureChannel::Emissive,
                ..binding.clone()
            })
            .unwrap();
        let resolved = resolve_virtual_texture_bindings(&scene, &root).unwrap();
        assert!(Arc::ptr_eq(&resolved[0].source, &resolved[1].source));
        assert_eq!(
            resolved[0].source.read_page(0, 0, 0).unwrap().pixels()[..4],
            [20, 40, 80, 255]
        );
        scene
            .set_virtual_texture_binding(VirtualTextureBinding {
                channel: MaterialTextureChannel::Normal,
                ..binding
            })
            .unwrap();
        assert!(resolve_virtual_texture_bindings(&scene, &root).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
