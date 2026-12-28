//! Split a large PNG into independently usable RGBA8 texture tiles.
use std::io::Write;
use std::path::Path;

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_texture_tiles INPUT.png NEW_DIRECTORY [TILE_SIDE]";
    let mut args = std::env::args_os().skip(1);
    let input = args.next().ok_or(USAGE)?;
    let output = args.next().ok_or(USAGE)?;
    let side = match args.next() {
        Some(value) => value
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or(USAGE)?,
        None => 1024,
    };
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    let output = Path::new(&output);
    std::fs::create_dir(output).map_err(|e| format!("Cannot create new output directory: {e}"))?;
    let mut created = Vec::new();
    let result = (|| {
        let mut entries = Vec::new();
        let (width, height) = gana_assets::visit_png_texture_tiles(
            Path::new(&input),
            side,
            |x, y, tile| {
                let name = format!("tile-{x}-{y}.png");
                let path = output.join(&name);
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .map_err(|e| e.to_string())?;
                created.push(path);
                file.write_all(&gana_assets::encode_png_texture(&tile))
                    .map_err(|e| e.to_string())?;
                entries.push(format!("    {{\"file\": \"{name}\", \"x\": {x}, \"y\": {y}, \"width\": {}, \"height\": {}}}", tile.width(), tile.height()));
                Ok(())
            },
        )?;
        let manifest = format!("{{\n  \"version\": 1,\n  \"width\": {width},\n  \"height\": {height},\n  \"tile_side\": {side},\n  \"tiles\": [\n{}\n  ]\n}}\n", entries.join(",\n"));
        let path = output.join("tiles.json");
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        created.push(path);
        file.write_all(manifest.as_bytes())
            .map_err(|e| e.to_string())?;
        Ok((width, height, entries.len()))
    })();
    match result {
        Ok((width, height, count)) => {
            println!("Wrote {count} tiles for {width}x{height} PNG");
            Ok(())
        }
        Err(error) => {
            for path in created {
                let _ = std::fs::remove_file(path);
            }
            let _ = std::fs::remove_dir(output);
            Err(error)
        }
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana texture tiles: {error}");
        std::process::exit(1);
    }
}
