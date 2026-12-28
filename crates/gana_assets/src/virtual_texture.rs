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
    (1..=4096).contains(&width)
        && (1..=4096).contains(&height)
        && (32..=MAX_TEXTURE_SIDE).contains(&tile)
        && tile.is_power_of_two()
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
                            let small = child.fit_within(half, usage)?;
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
        let bytes = super::read_file(manifest, 8 * 1024 * 1024)?;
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
        let expected: usize = (0..=root(width, height, tile))
            .map(|mip| {
                let (x, y) = grid(width, height, tile, mip);
                (x * y) as usize
            })
            .sum();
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

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{
        Material, MaterialTextureChannel, Mesh, MeshAsset, Scene, VirtualTextureBinding,
    };
    use std::time::{SystemTime, UNIX_EPOCH};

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
