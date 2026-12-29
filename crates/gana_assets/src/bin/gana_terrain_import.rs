//! Import a binary PGM, grayscale PNG or projected elevation GeoTIFF into a scene bundle.
use gana_core::{scene_io, Scene, TiledHeightmap};
use std::path::Path;

fn read_scene(path: &Path) -> Result<Scene, String> {
    scene_io::load_scene(path)
}

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_terrain_import INPUT.pgm|INPUT.png|INPUT.tif|INPUT.tiff NEW_BUNDLE [--tile-side 2..257] [--spacing N] [--height-range MIN MAX] [--scene SCENE_OR_BUNDLE] [--dry-run]";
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
    let tiff = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("tif") || ext.eq_ignore_ascii_case("tiff"));
    if !png && !pgm && !tiff {
        return Err(USAGE.into());
    }
    let raster = if tiff {
        Some(gana_assets::ElevationRaster::open(path)?)
    } else {
        None
    };
    let bytes = if tiff {
        Vec::new()
    } else {
        gana_assets::read_heightmap_source(path, png)?
    };
    let converted;
    let source = if png {
        converted = gana_assets::png_heightmap_pgm(&bytes)?;
        converted.as_slice()
    } else {
        bytes.as_slice()
    };
    let map = match &raster {
        Some(raster) => raster.heightmap()?,
        None => TiledHeightmap::decode(source)?,
    }
    .with_sampling(spacing, range)?;
    let [nx, nz] = map.tile_grid(side)?;
    let (width, depth, spacing) = map.dimensions();
    println!(
        "{width}x{depth} samples, spacing {spacing}, range {:?}, {nx}x{nz} tiles",
        map.height_range()
    );
    if let Some(raster) = &raster {
        println!(
            "Source EPSG:{}, first sample {:?}",
            raster.epsg(),
            raster.first_sample()
        );
    }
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
