//! Synthetic CPU benchmark for indexed mip reads and generation.
use gana_assets::{write_texture_mip_archive, TextureMipArchive};
use gana_core::{Texture, TextureUsage};
use std::{hint::black_box, io::Cursor, time::Instant};

fn main() -> Result<(), String> {
    let side = 512u32;
    let pixels = (0..side * side * 4)
        .map(|n| (n.wrapping_mul(37) >> 3) as u8)
        .collect();
    let image = Texture::new(side, side, pixels)?;
    let start = Instant::now();
    let mut bytes = Vec::new();
    write_texture_mip_archive(&mut bytes, &image, TextureUsage::Color)?;
    println!(
        "synthetic {}x{} archive {} bytes, build {:?}",
        side,
        side,
        bytes.len(),
        start.elapsed()
    );
    let start = Instant::now();
    let mut archive = TextureMipArchive::open(Cursor::new(bytes))?;
    println!("memory-backed open {:?}", start.elapsed());
    for level in [0, 2, 5, 9] {
        let start = Instant::now();
        let texture = black_box(archive.read_level(level)?);
        let read = start.elapsed();
        let start = Instant::now();
        let generated = black_box(image.mip_level(TextureUsage::Color, level).unwrap());
        let generation = start.elapsed();
        assert_eq!(texture, generated);
        println!("level {level}: checksum/read {read:?}, generation {generation:?}");
    }
    Ok(())
}
