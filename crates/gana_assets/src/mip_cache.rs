//! Content-addressed cache for seekable texture mip products.
use super::{digest, write_texture_mip_archive, ArchiveMipSource, CacheState, TextureMipArchive};
use gana_core::{Texture, TextureUsage};
use std::{
    fs::{self, File, OpenOptions},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

const CACHE_VERSION: &[u8] = b"gana-texture-mips-1";
static TEMP_ID: AtomicU64 = AtomicU64::new(0);

fn cache_key(texture: &Texture, usage: TextureUsage) -> String {
    let mut manifest = Vec::new();
    manifest.extend_from_slice(CACHE_VERSION);
    manifest.extend_from_slice(&texture.width().to_le_bytes());
    manifest.extend_from_slice(&texture.height().to_le_bytes());
    manifest.push(match usage {
        TextureUsage::Color => 0,
        TextureUsage::Data => 1,
        TextureUsage::Normal => 2,
    });
    manifest.extend_from_slice(&digest::digest(texture.pixels()));
    digest::hex(&digest::digest(&manifest))
}

fn open_verified(
    path: &Path,
    image: &Texture,
    usage: TextureUsage,
) -> Result<TextureMipArchive<File>, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut archive = TextureMipArchive::open(file)?;
    let info = archive.info();
    if info.source_id != image.content_id()
        || info.usage != usage
        || (info.width, info.height) != (image.width(), image.height())
    {
        return Err("Mip cache metadata mismatch".into());
    }
    // Check every level before accepting a cache hit. The reader retains no pixels.
    for level in 0..info.levels {
        archive.read_level(level)?;
    }
    Ok(archive)
}

/// Open or build an uncompressed mip cache in a caller-owned directory.
/// A corrupt cache entry is replaced. Cache I/O errors are reported to the caller.
pub fn open_cached_texture_mips(
    texture: &Texture,
    usage: TextureUsage,
    cache_dir: &Path,
) -> Result<(ArchiveMipSource<File>, CacheState), String> {
    let path = cache_dir.join(format!("{}.mips", cache_key(texture, usage)));
    if let Ok(archive) = open_verified(&path, texture, usage) {
        return Ok((ArchiveMipSource::new(archive), CacheState::Hit));
    }
    fs::create_dir_all(cache_dir).map_err(|e| e.to_string())?;
    let temp = cache_dir.join(format!(
        ".{}.{}.tmp",
        std::process::id(),
        TEMP_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|e| e.to_string())?;
    let result = (|| {
        write_texture_mip_archive(&mut file, texture, usage)?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        fs::rename(&temp, &path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
        result?;
    }
    let archive = open_verified(&path, texture, usage)?;
    Ok((ArchiveMipSource::new(archive), CacheState::Built))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::TextureMipSource;

    #[test]
    fn cache_separates_usage_and_rebuilds_corruption() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("mip-cache-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let texture = Texture::new(4, 4, [20, 100, 200, 255].repeat(16)).unwrap();
        let (source, state) =
            open_cached_texture_mips(&texture, TextureUsage::Color, &dir).unwrap();
        assert_eq!(state, CacheState::Built);
        drop(source);
        let (source, state) =
            open_cached_texture_mips(&texture, TextureUsage::Color, &dir).unwrap();
        assert_eq!(state, CacheState::Hit);
        assert!(source.read_mip(TextureUsage::Normal, 0).is_err());
        drop(source);
        let path = dir.join(format!("{}.mips", cache_key(&texture, TextureUsage::Color)));
        let mut bytes = fs::read(&path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&path, bytes).unwrap();
        let (source, state) =
            open_cached_texture_mips(&texture, TextureUsage::Color, &dir).unwrap();
        assert_eq!(state, CacheState::Built);
        drop(source);
        let (source, state) =
            open_cached_texture_mips(&texture, TextureUsage::Normal, &dir).unwrap();
        assert_eq!(state, CacheState::Built);
        drop(source);
        fs::remove_dir_all(dir).unwrap();
    }
}
