//! Fit a terrain layer into the supported size and write a new PNG.
use gana_core::TextureUsage;
use std::{io::Write, path::Path};

fn run() -> Result<(), String> {
    const USAGE: &str =
        "Usage: gana_terrain_fit INPUT OUTPUT.png color|data|normal [--max-side 1..256] [--dry-run]";
    let mut args = std::env::args_os().skip(1);
    let input = args.next().ok_or(USAGE)?;
    let output = args.next().ok_or(USAGE)?;
    let usage = match args.next().as_deref().and_then(|arg| arg.to_str()) {
        Some("color") => TextureUsage::Color,
        Some("data") => TextureUsage::Data,
        Some("normal") => TextureUsage::Normal,
        _ => return Err(USAGE.into()),
    };
    let mut max_side = None;
    let mut dry_run = false;
    while let Some(flag) = args.next() {
        if flag == "--max-side" && max_side.is_none() {
            max_side = Some(
                args.next()
                    .and_then(|arg| arg.to_str().and_then(|value| value.parse::<u32>().ok()))
                    .filter(|&side| (1..=gana_core::MAX_TERRAIN_LAYER_SIDE).contains(&side))
                    .ok_or(USAGE)?,
            );
        } else if flag == "--dry-run" && !dry_run {
            dry_run = true;
        } else {
            return Err(USAGE.into());
        }
    }
    let max_side = max_side.unwrap_or(gana_core::MAX_TERRAIN_LAYER_SIDE);
    if !Path::new(&output)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        return Err(USAGE.into());
    }
    let source = gana_assets::import_texture(Path::new(&input))?;
    let (width, height) = source.fitted_dimensions(max_side)?;
    if dry_run {
        println!(
            "{}x{} -> {width}x{height} (no file written)",
            source.width(),
            source.height()
        );
        return Ok(());
    }
    let texture = source.fit_within(max_side, usage)?;
    let bytes = gana_assets::encode_png_texture(&texture);
    // Never overwrite an existing file, including the input.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&output)
        .map_err(|error| error.to_string())?;
    if let Err(error) = file.write_all(&bytes).and_then(|()| file.flush()) {
        drop(file);
        let _ = std::fs::remove_file(&output);
        return Err(error.to_string());
    }
    println!("Wrote {}x{} terrain PNG", texture.width(), texture.height());
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana terrain fit: {error}");
        std::process::exit(1);
    }
}
