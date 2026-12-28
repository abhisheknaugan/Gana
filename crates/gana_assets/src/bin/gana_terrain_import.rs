//! Import a binary PGM or grayscale PNG into a new scene bundle.
use gana_core::{scene_io, Scene, TiledHeightmap};
use std::{io::Read, path::Path};

fn read_scene(path: &Path) -> Result<Scene, String> {
    if path.is_dir() {
        return scene_io::load_bundle(path);
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut text = String::new();
    file.take(scene_io::MAX_SCENE_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    scene_io::decode(&text)
}

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_terrain_import INPUT.pgm|INPUT.png NEW_BUNDLE [--tile-side 2..257] [--spacing N] [--height-range MIN MAX] [--scene SCENE_OR_BUNDLE] [--dry-run]";
    let mut args = std::env::args_os().skip(1);
    let input = args.next().ok_or(USAGE)?;
    let output = args.next().ok_or(USAGE)?;
    let mut side = None;
    let mut base = None;
    let mut spacing = None;
    let mut range = None;
    let mut dry_run = false;
    let number = |arg: Option<std::ffi::OsString>| {
        arg.and_then(|v| v.to_str().and_then(|s| s.parse::<f32>().ok()))
            .ok_or(USAGE)
    };
    while let Some(arg) = args.next() {
        if arg == "--tile-side" && side.is_none() {
            side = Some(
                args.next()
                    .and_then(|v| v.to_str().and_then(|s| s.parse::<usize>().ok()))
                    .ok_or(USAGE)?,
            );
        } else if arg == "--scene" && base.is_none() {
            base = Some(args.next().ok_or(USAGE)?);
        } else if arg == "--spacing" && spacing.is_none() {
            spacing = Some(number(args.next())?);
        } else if arg == "--height-range" && range.is_none() {
            range = Some([number(args.next())?, number(args.next())?]);
        } else if arg == "--dry-run" && !dry_run {
            dry_run = true;
        } else {
            return Err(USAGE.into());
        }
    }
    let side = side.unwrap_or(257);
    let path = Path::new(&input);
    let png = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"));
    let pgm = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pgm"));
    if !png && !pgm {
        return Err(USAGE.into());
    }
    let limit = if png {
        gana_assets::MAX_HEIGHTMAP_PNG_BYTES
    } else {
        TiledHeightmap::MAX_BYTES
    };
    let file = std::fs::File::open(&input).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err("Heightmap source exceeds the size limit".into());
    }
    let converted;
    let source = if png {
        converted = gana_assets::png_heightmap_pgm(&bytes)?;
        converted.as_slice()
    } else {
        bytes.as_slice()
    };
    let map = TiledHeightmap::decode(source)?.with_sampling(spacing, range)?;
    let [nx, nz] = map.tile_grid(side)?;
    let (width, depth, spacing) = map.dimensions();
    println!(
        "{width}x{depth} samples, spacing {spacing}, range {:?}, {nx}x{nz} tiles",
        map.height_range()
    );
    if dry_run {
        return Ok(());
    }
    let mut scene = match base {
        Some(path) => read_scene(Path::new(&path))?,
        None => Scene::default(),
    };
    let name = Path::new(&input)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Terrain");
    let objects = scene.append_tiled_heightmap(name, &map, side)?;
    scene_io::save_bundle(Path::new(&output), &scene)?;
    println!("Created bundle with {} terrain objects", objects.len());
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana terrain import: {error}");
        std::process::exit(1);
    }
}
