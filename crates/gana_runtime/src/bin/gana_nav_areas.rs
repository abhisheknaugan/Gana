//! Inspect or assign navigation polygon areas without overwriting a source file.
use gana_runtime::NavMesh;
use std::{ffi::OsStr, io::Write, path::Path, str::FromStr};

fn parse<T: FromStr>(value: &OsStr) -> Result<T, String> {
    value
        .to_str()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "Invalid numeric argument".into())
}

fn write_new(mesh: &NavMesh, path: &Path) -> Result<(), String> {
    let text = mesh.encode()?;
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
    Ok(())
}

fn print_selection(mesh: &NavMesh, selected: std::collections::BTreeSet<usize>) {
    println!("Selected {} polygons", selected.len());
    for polygon in selected {
        println!(
            "Polygon {polygon}: area {}",
            mesh.polygon_area(polygon).unwrap()
        );
    }
}

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let usage = "Usage: gana_nav_areas inspect INPUT | assign INPUT NEW_OUTPUT POLYGON AREA [POLYGON AREA ...] | box INPUT NEW_OUTPUT AREA MIN_X MIN_Y MIN_Z MAX_X MAX_Y MAX_Z | slope INPUT NEW_OUTPUT AREA MIN_DEG MAX_DEG | inspect-box INPUT MIN_X MIN_Y MIN_Z MAX_X MAX_Y MAX_Z | inspect-slope INPUT MIN_DEG MAX_DEG";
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
            write_new(&mesh, Path::new(&args[2]))?;
            println!("Assigned {} polygon areas", assignments.len());
        }
        "box" if args.len() == 10 => {
            let mut mesh = NavMesh::load(Path::new(&args[1]))?;
            let area = parse(&args[3])?;
            let min = [parse(&args[4])?, parse(&args[5])?, parse(&args[6])?];
            let max = [parse(&args[7])?, parse(&args[8])?, parse(&args[9])?];
            let count = mesh.assign_area_in_box(min, max, area)?;
            write_new(&mesh, Path::new(&args[2]))?;
            println!("Changed {count} polygon areas");
        }
        "slope" if args.len() == 6 => {
            let mut mesh = NavMesh::load(Path::new(&args[1]))?;
            let count =
                mesh.assign_areas_by_slope(parse(&args[4])?, parse(&args[5])?, parse(&args[3])?)?;
            write_new(&mesh, Path::new(&args[2]))?;
            println!("Changed {count} polygon areas");
        }
        "inspect-box" if args.len() == 8 => {
            let mesh = NavMesh::load(Path::new(&args[1]))?;
            let min = [parse(&args[2])?, parse(&args[3])?, parse(&args[4])?];
            let max = [parse(&args[5])?, parse(&args[6])?, parse(&args[7])?];
            print_selection(&mesh, mesh.polygons_in_box(min, max)?);
        }
        "inspect-slope" if args.len() == 4 => {
            let mesh = NavMesh::load(Path::new(&args[1]))?;
            print_selection(
                &mesh,
                mesh.polygons_by_slope(parse(&args[2])?, parse(&args[3])?)?,
            );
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
