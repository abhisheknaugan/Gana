//! Fit a terrain layer into the supported size and write a new PNG.
use gana_core::TextureUsage;
use std::{io::Write, path::Path};

fn run() -> Result<(), String> {
    const USAGE: &str =
        "Usage: gana_terrain_fit INPUT OUTPUT.png color|data|normal [--max-side 1..256]";
    let mut args = std::env::args_os().skip(1);
    let input = args.next().ok_or(USAGE)?;
    let output = args.next().ok_or(USAGE)?;
    let usage = match args.next().as_deref().and_then(|arg| arg.to_str()) {
        Some("color") => TextureUsage::Color,
        Some("data") => TextureUsage::Data,
        Some("normal") => TextureUsage::Normal,
        _ => return Err(USAGE.into()),
    };
    let max_side = match args.next() {
        None => gana_core::MAX_TERRAIN_LAYER_SIDE,
        Some(flag) if flag == "--max-side" => args
            .next()
            .and_then(|arg| arg.to_str().and_then(|value| value.parse::<u32>().ok()))
            .filter(|&side| (1..=gana_core::MAX_TERRAIN_LAYER_SIDE).contains(&side))
            .ok_or(USAGE)?,
        _ => return Err(USAGE.into()),
    };
    if args.next().is_some()
        || !Path::new(&output)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        return Err(USAGE.into());
    }
    let texture =
        gana_assets::import_terrain_texture_fitted_to(Path::new(&input), usage, max_side)?;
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
