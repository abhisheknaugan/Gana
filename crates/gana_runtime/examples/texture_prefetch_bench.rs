//! Synthetic wall-time comparison of synchronous and background mip generation.
use gana_core::{Texture, TextureMipSource, TextureUsage};
use gana_runtime::{AsyncTextureMipSource, TextureMipWorkers};
use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

fn main() -> Result<(), String> {
    let image = Texture::new(
        256,
        256,
        (0..256 * 256 * 4).map(|n| (n * 13) as u8).collect(),
    )?;
    let start = Instant::now();
    for _ in 0..8 {
        std::hint::black_box(image.read_mip(TextureUsage::Color, 2)?);
    }
    println!("8 synchronous mip generations {:?}", start.elapsed());
    let workers = Arc::new(TextureMipWorkers::new(2, 16)?);
    let sources: Vec<_> = (0..8)
        .map(|_| {
            AsyncTextureMipSource::with_workers(
                Arc::new(image.clone()),
                TextureUsage::Color,
                1,
                256 * 256 * 4,
                workers.clone(),
            )
        })
        .collect::<Result<_, _>>()?;
    let start = Instant::now();
    for source in &sources {
        let _ = source.try_read_mip(TextureUsage::Color, 2)?;
    }
    println!("initial scheduling {:?}", start.elapsed());
    let mut done = [false; 8];
    while done.contains(&false) {
        for (i, source) in sources.iter().enumerate() {
            if !done[i] {
                done[i] = source.try_read_mip(TextureUsage::Color, 2)?.is_some();
            }
        }
        if start.elapsed() > Duration::from_secs(30) {
            return Err("Prefetch timed out".into());
        }
        thread::sleep(Duration::from_millis(1));
    }
    println!(
        "background completion including polling {:?}",
        start.elapsed()
    );
    Ok(())
}
