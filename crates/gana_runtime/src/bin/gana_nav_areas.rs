//! Inspect or assign navigation polygon areas without overwriting a source file.
use gana_runtime::NavMesh;
use std::{io::Write, path::Path};

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let usage = "Usage: gana_nav_areas inspect INPUT | assign INPUT NEW_OUTPUT POLYGON AREA [POLYGON AREA ...]";
    let command = args.first().and_then(|s| s.to_str()).ok_or(usage)?;
    match command {
        "inspect" if args.len() == 2 => {
            let mesh = NavMesh::load(Path::new(&args[1]))?;
            let mut counts = [0usize; 32];
            for polygon in 0..mesh.polygons().count() {
                let area = mesh.polygon_area(polygon).ok_or("Missing polygon area")?;
                counts[area as usize] += 1;
                if area != 0 {
                    println!("Polygon {polygon}: area {area}");
                }
            }
            for (area, count) in counts
                .into_iter()
                .enumerate()
                .filter(|(_, count)| *count != 0)
            {
                println!("Area {area}: {count} polygons");
            }
        }
        "assign" if args.len() >= 5 && (args.len() - 3).is_multiple_of(2) => {
            let mut mesh = NavMesh::load(Path::new(&args[1]))?;
            let mut assignments = Vec::new();
            for pair in args[3..].as_chunks::<2>().0 {
                let polygon = pair[0].to_str().and_then(|s| s.parse().ok()).ok_or(usage)?;
                let area = pair[1].to_str().and_then(|s| s.parse().ok()).ok_or(usage)?;
                assignments.push((polygon, area));
            }
            mesh.set_polygon_areas(&assignments)?;
            let text = mesh.encode()?;
            let path = Path::new(&args[2]);
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map_err(|e| e.to_string())?;
            let result = file.write_all(text.as_bytes());
            drop(file);
            if let Err(error) = result {
                let _ = std::fs::remove_file(path);
                return Err(error.to_string());
            }
            println!("Assigned {} polygon areas", assignments.len());
        }
        _ => return Err(usage.into()),
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana navigation areas: {error}");
        std::process::exit(1);
    }
}
