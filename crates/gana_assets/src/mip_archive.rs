//! Indexed, versioned RGBA8 mip products. Opening reads only the header.
use gana_core::{Texture, TextureUsage};
use std::io::{Read, Seek, SeekFrom, Write};

const MAGIC: &[u8; 8] = b"GANAMIP\0";
const VERSION: u32 = 1;
const HEADER: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MipArchiveInfo {
    pub width: u32,
    pub height: u32,
    pub usage: TextureUsage,
    pub source_id: u64,
    pub levels: u8,
}

#[derive(Clone, Copy)]
struct Entry {
    width: u32,
    height: u32,
    offset: u64,
    digest: [u8; 32],
}

/// A seekable mip product. Each level is checked when read.
/// Checksums detect corruption and do not authenticate untrusted files.
pub struct TextureMipArchive<R> {
    reader: R,
    info: MipArchiveInfo,
    entries: Vec<Entry>,
}

fn usage_byte(usage: TextureUsage) -> u8 {
    match usage {
        TextureUsage::Color => 0,
        TextureUsage::Data => 1,
        TextureUsage::Normal => 2,
    }
}

fn dimensions(width: u32, height: u32) -> Result<u8, String> {
    if width == 0
        || height == 0
        || (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .is_none()
    {
        return Err("Invalid mip archive dimensions".into());
    }
    Ok(width.max(height).ilog2() as u8 + 1)
}

fn io_error(error: std::io::Error) -> String {
    format!("Mip archive I/O: {error}")
}

/// Write a deterministic, uncompressed mip product to a new output stream.
/// The caller owns file replacement and cache invalidation.
pub fn write_texture_mip_archive<W: Write>(
    writer: &mut W,
    texture: &Texture,
    usage: TextureUsage,
) -> Result<(), String> {
    let levels = texture.mipmaps(usage);
    let mut header = Vec::with_capacity(HEADER);
    header.extend_from_slice(MAGIC);
    header.extend_from_slice(&VERSION.to_le_bytes());
    header.extend_from_slice(&texture.width().to_le_bytes());
    header.extend_from_slice(&texture.height().to_le_bytes());
    header.push(usage_byte(usage));
    header.push(levels.len() as u8);
    header.extend_from_slice(&[0, 0]);
    header.extend_from_slice(&texture.content_id().to_le_bytes());
    writer.write_all(&header).map_err(io_error)?;
    for level in &levels {
        writer
            .write_all(&super::digest::digest(level.pixels()))
            .map_err(io_error)?;
    }
    for level in &levels {
        writer.write_all(level.pixels()).map_err(io_error)?;
    }
    Ok(())
}

impl<R: Read + Seek> TextureMipArchive<R> {
    /// Validate metadata and exact file length without reading pixel payloads.
    pub fn open(mut reader: R) -> Result<Self, String> {
        reader.seek(SeekFrom::Start(0)).map_err(io_error)?;
        let mut header = [0u8; HEADER];
        reader.read_exact(&mut header).map_err(io_error)?;
        if &header[..8] != MAGIC || u32::from_le_bytes(header[8..12].try_into().unwrap()) != VERSION
        {
            return Err("Unsupported mip archive".into());
        }
        let width = u32::from_le_bytes(header[12..16].try_into().unwrap());
        let height = u32::from_le_bytes(header[16..20].try_into().unwrap());
        let usage = match header[20] {
            0 => TextureUsage::Color,
            1 => TextureUsage::Data,
            2 => TextureUsage::Normal,
            _ => return Err("Invalid mip archive usage".into()),
        };
        let levels = dimensions(width, height)?;
        if header[21] != levels || header[22..24] != [0, 0] {
            return Err("Invalid mip archive level table".into());
        }
        let source_id = u64::from_le_bytes(header[24..32].try_into().unwrap());
        let mut entries = Vec::with_capacity(levels as usize);
        let mut offset = HEADER as u64 + u64::from(levels) * 32;
        let (mut w, mut h) = (width, height);
        for _ in 0..levels {
            let mut digest = [0; 32];
            reader.read_exact(&mut digest).map_err(io_error)?;
            entries.push(Entry {
                width: w,
                height: h,
                offset,
                digest,
            });
            offset = u64::from(w)
                .checked_mul(u64::from(h))
                .and_then(|n| n.checked_mul(4))
                .and_then(|n| offset.checked_add(n))
                .ok_or("Mip archive size overflow")?;
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }
        let length = reader.seek(SeekFrom::End(0)).map_err(io_error)?;
        if length != offset {
            return Err("Mip archive length mismatch".into());
        }
        Ok(Self {
            reader,
            info: MipArchiveInfo {
                width,
                height,
                usage,
                source_id,
                levels,
            },
            entries,
        })
    }

    pub fn info(&self) -> MipArchiveInfo {
        self.info
    }

    /// Read only the requested level and verify its checksum.
    pub fn read_level(&mut self, level: u8) -> Result<Texture, String> {
        let entry = *self
            .entries
            .get(level as usize)
            .ok_or("Invalid mip level")?;
        self.reader
            .seek(SeekFrom::Start(entry.offset))
            .map_err(io_error)?;
        let mut pixels = vec![0; entry.width as usize * entry.height as usize * 4];
        self.reader.read_exact(&mut pixels).map_err(io_error)?;
        if super::digest::digest(&pixels) != entry.digest {
            return Err("Mip archive checksum mismatch".into());
        }
        let texture = Texture::new(entry.width, entry.height, pixels)?;
        if level == 0 && texture.content_id() != self.info.source_id {
            return Err("Mip archive source ID mismatch".into());
        }
        Ok(texture)
    }
}

/// A synchronized archive adapter for runtime streaming. Only requested levels
/// are read; the underlying reader may be a file.
pub struct ArchiveMipSource<R> {
    info: MipArchiveInfo,
    archive: std::sync::Mutex<TextureMipArchive<R>>,
}

impl<R: Read + Seek> ArchiveMipSource<R> {
    pub fn new(archive: TextureMipArchive<R>) -> Self {
        Self {
            info: archive.info(),
            archive: std::sync::Mutex::new(archive),
        }
    }
}

impl<R: Read + Seek + Send> gana_core::TextureMipSource for ArchiveMipSource<R> {
    fn content_id(&self) -> u64 {
        self.info.source_id
    }

    fn dimensions(&self) -> (u32, u32) {
        (self.info.width, self.info.height)
    }

    fn read_mip(&self, usage: TextureUsage, level: u8) -> Result<Texture, String> {
        if usage != self.info.usage {
            return Err("Mip archive usage mismatch".into());
        }
        self.archive
            .lock()
            .map_err(|_| "Mip archive lock poisoned")?
            .read_level(level)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn image() -> Texture {
        Texture::new(5, 3, (0..60).map(|n| (n * 13) as u8).collect()).unwrap()
    }

    #[test]
    fn archive_roundtrips_all_usages_and_odd_dimensions() {
        let image = image();
        for usage in [
            TextureUsage::Color,
            TextureUsage::Data,
            TextureUsage::Normal,
        ] {
            let mut bytes = Vec::new();
            write_texture_mip_archive(&mut bytes, &image, usage).unwrap();
            let mut second = Vec::new();
            write_texture_mip_archive(&mut second, &image, usage).unwrap();
            assert_eq!(bytes, second);
            let mut archive = TextureMipArchive::open(Cursor::new(bytes)).unwrap();
            assert_eq!(archive.info().source_id, image.content_id());
            assert_eq!(archive.info().usage, usage);
            let levels = image.mipmaps(usage);
            assert_eq!(archive.info().levels as usize, levels.len());
            for (level, expected) in levels.iter().enumerate().rev() {
                assert_eq!(&archive.read_level(level as u8).unwrap(), expected);
            }
            assert!(archive.read_level(255).is_err());
        }
    }

    #[test]
    fn archive_preserves_mips_above_legacy_texture_size() {
        let image = Texture::new(2049, 2, vec![127; 2049 * 2 * 4]).unwrap();
        let mut bytes = Vec::new();
        write_texture_mip_archive(&mut bytes, &image, TextureUsage::Data).unwrap();
        let mut archive = TextureMipArchive::open(Cursor::new(bytes)).unwrap();
        assert_eq!(archive.read_level(0).unwrap(), image);
        assert_eq!(archive.read_level(1).unwrap().width(), 1024);
    }

    #[test]
    fn archive_rejects_bad_metadata_and_corrupt_levels() {
        let mut bytes = Vec::new();
        write_texture_mip_archive(&mut bytes, &image(), TextureUsage::Color).unwrap();
        for index in [0, 8, 12, 20, 21, 22] {
            let mut bad = bytes.clone();
            bad[index] = 255;
            assert!(
                TextureMipArchive::open(Cursor::new(bad)).is_err(),
                "{index}"
            );
        }
        assert!(TextureMipArchive::open(Cursor::new(&bytes[..bytes.len() - 1])).is_err());
        let mut extra = bytes.clone();
        extra.push(0);
        assert!(TextureMipArchive::open(Cursor::new(extra)).is_err());
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        let mut archive = TextureMipArchive::open(Cursor::new(bytes)).unwrap();
        assert!(archive.read_level(0).is_ok());
        assert!(archive.read_level(archive.info().levels - 1).is_err());
    }
}
