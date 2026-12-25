//! Inspect, repair or sculpt aligned terrain objects in a new scene bundle.
use gana_core::{scene_io, Brush, BrushMode, Scene, TerrainSeamPolicy};
use std::{
    ffi::OsStr,
    io::{BufWriter, Read, Write},
    path::Path,
    str::FromStr,
};

const USAGE: &str = "Usage: gana_terrain_seams list INPUT | groups|inspect|check|paint-inspect|paint-check INPUT [OBJECT_ID ...] | normals INPUT NEW_CSV [OBJECT_ID ...] | stitch|paint-stitch INPUT NEW_BUNDLE average|lowest [OBJECT_ID ...] | sculpt INPUT NEW_BUNDLE raise|lower|smooth|flatten X Z RADIUS STRENGTH [OBJECT_ID ...] | paint INPUT NEW_BUNDLE X Z RADIUS STRENGTH LAYER [OBJECT_ID ...]";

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

fn parse<T: FromStr>(value: &OsStr) -> Result<T, String> {
    value
        .to_str()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "Invalid argument".into())
}

fn terrain_objects(scene: &Scene, args: &[&OsStr]) -> Result<Vec<u64>, String> {
    if args.is_empty() {
        Ok(scene
            .objects
            .iter()
            .filter(|o| o.mesh.and_then(|m| scene.terrain(m)).is_some())
            .map(|o| o.id)
            .collect())
    } else {
        args.iter().map(|arg| parse(arg)).collect()
    }
}

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let args: Vec<_> = args.iter().map(|s| s.as_os_str()).collect();
    match args.as_slice() {
        [command, input] if *command == "list" => {
            let scene = read_scene(Path::new(input))?;
            for object in &scene.objects {
                if let Some(mesh) = object.mesh.filter(|m| scene.terrain(*m).is_some()) {
                    println!(
                        "Object {} mesh {} position {:?} {}",
                        object.id, mesh, object.transform.position, object.name
                    );
                }
            }
        }
        [command, input, rest @ ..] if *command == "inspect" || *command == "check" => {
            let scene = read_scene(Path::new(input))?;
            let ids = terrain_objects(&scene, rest)?;
            let report = scene.inspect_terrain_seams(&ids)?;
            println!("Shared samples: {}  Mismatches: {}  Maximum height difference: {}  Affected objects: {:?}",
                report.shared_samples, report.mismatched_samples, report.max_height_difference, report.affected_objects);
            if *command == "check" && report.mismatched_samples != 0 {
                return Err("Terrain seams differ".into());
            }
        }
        [command, input, rest @ ..] if *command == "groups" => {
            let scene = read_scene(Path::new(input))?;
            let ids = terrain_objects(&scene, rest)?;
            let groups = scene.terrain_seam_groups(&ids)?;
            for (index, group) in groups.iter().enumerate() {
                let report = scene.inspect_terrain_seams(group)?;
                println!(
                    "Group {}: {:?}, mismatched samples: {}",
                    index + 1,
                    group,
                    report.mismatched_samples
                );
            }
            println!("Connected groups: {}", groups.len());
        }
        [command, input, rest @ ..] if *command == "paint-inspect" || *command == "paint-check" => {
            let scene = read_scene(Path::new(input))?;
            let ids = terrain_objects(&scene, rest)?;
            let report = scene.inspect_terrain_paint_seams(&ids)?;
            println!(
                "Shared samples: {}  Paint mismatches: {}  Affected objects: {:?}",
                report.shared_samples, report.mismatched_samples, report.affected_objects
            );
            if *command == "paint-check" && report.mismatched_samples != 0 {
                return Err("Terrain paint seams differ".into());
            }
        }
        [command, input, output, rest @ ..] if *command == "normals" => {
            let scene = read_scene(Path::new(input))?;
            let ids = terrain_objects(&scene, rest)?;
            let normals = scene.terrain_seam_normals(&ids)?;
            let path = Path::new(output);
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map_err(|e| e.to_string())?;
            let write_result = (|| -> std::io::Result<()> {
                let mut writer = BufWriter::new(file);
                writeln!(writer, "object_id,x,z,nx,ny,nz")?;
                for (id, points) in &normals {
                    for (&[x, z], &[nx, ny, nz]) in points {
                        writeln!(writer, "{id},{x},{z},{nx},{ny},{nz}")?;
                    }
                }
                writer.flush()
            })();
            if let Err(error) = write_result {
                let _ = std::fs::remove_file(path);
                return Err(error.to_string());
            }
            println!(
                "Wrote {} shared-border normals",
                normals.values().map(|points| points.len()).sum::<usize>()
            );
        }
        [command, input, output, policy, rest @ ..]
            if *command == "stitch" || *command == "paint-stitch" =>
        {
            let policy = match policy.to_str() {
                Some("average") => TerrainSeamPolicy::Average,
                Some("lowest") => TerrainSeamPolicy::LowestObjectId,
                _ => return Err(USAGE.into()),
            };
            let mut scene = read_scene(Path::new(input))?;
            let ids = terrain_objects(&scene, rest)?;
            let (samples, objects) = if *command == "paint-stitch" {
                let result = scene.stitch_terrain_paint_seams(&ids, policy)?;
                (
                    result.before.mismatched_samples,
                    result.changed_objects.len(),
                )
            } else {
                let result = scene.stitch_terrain_seams(&ids, policy)?;
                (
                    result.before.mismatched_samples,
                    result.changed_objects.len(),
                )
            };
            scene_io::save_bundle(Path::new(output), &scene)?;
            println!("Repaired {samples} shared samples across {objects} objects");
        }
        [command, input, output, mode, x, z, radius, strength, rest @ ..]
            if *command == "sculpt" =>
        {
            let mode = match mode.to_str() {
                Some("raise") => BrushMode::Raise,
                Some("lower") => BrushMode::Lower,
                Some("smooth") => BrushMode::Smooth,
                Some("flatten") => BrushMode::Flatten,
                _ => return Err(USAGE.into()),
            };
            let mut scene = read_scene(Path::new(input))?;
            let ids = terrain_objects(&scene, rest)?;
            let result = scene.sculpt_terrain_tiles(
                &ids,
                [parse(x)?, parse(z)?],
                Brush {
                    mode,
                    radius: parse(radius)?,
                    strength: parse(strength)?,
                },
            )?;
            scene_io::save_bundle(Path::new(output), &scene)?;
            println!(
                "Changed {} tile samples across {} objects",
                result.changed_tile_samples,
                result.changed_objects.len()
            );
        }
        [command, input, output, x, z, radius, strength, layer, rest @ ..]
            if *command == "paint" =>
        {
            let mut scene = read_scene(Path::new(input))?;
            let ids = terrain_objects(&scene, rest)?;
            let result = scene.paint_terrain_tiles(
                &ids,
                [parse(x)?, parse(z)?],
                parse(radius)?,
                parse(strength)?,
                parse(layer)?,
            )?;
            scene_io::save_bundle(Path::new(output), &scene)?;
            println!(
                "Changed {} paint samples across {} objects",
                result.changed_tile_samples,
                result.changed_objects.len()
            );
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana terrain seams: {error}");
        std::process::exit(1);
    }
}
