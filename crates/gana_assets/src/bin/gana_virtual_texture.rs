//! Compile a PNG into an on-demand virtual texture page pyramid.
use gana_core::TextureUsage;
use std::path::Path;

fn run() -> Result<(), String> {
    const USAGE: &str =
        "Usage: gana_virtual_texture INPUT.png NEW_DIRECTORY color|data|normal [TILE_SIDE]";
    let mut args = std::env::args_os().skip(1);
    let input = args.next().ok_or(USAGE)?;
    let output = args.next().ok_or(USAGE)?;
    let usage = match args.next().as_deref().and_then(|v| v.to_str()) {
        Some("color") => TextureUsage::Color,
        Some("data") => TextureUsage::Data,
        Some("normal") => TextureUsage::Normal,
        _ => return Err(USAGE.into()),
    };
    let tile = match args.next() {
        Some(value) => value
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or(USAGE)?,
        None => 256,
    };
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    gana_assets::build_virtual_texture(Path::new(&input), Path::new(&output), tile, usage)?;
    println!("Wrote virtual texture pages and pages.gvt");
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana virtual texture: {error}");
        std::process::exit(1);
    }
}
