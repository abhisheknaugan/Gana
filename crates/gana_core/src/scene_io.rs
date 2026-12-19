//! Versioned scene text format. Object names are UTF-8 encoded as hex so each
//! object occupies one unambiguous line.

use crate::{Scene, SceneObject, Transform};
use std::fmt::Write;
use std::io::Write as IoWrite;
use std::path::Path;

const HEADER: &str = "gana-scene 1";
const MAX_OBJECTS: usize = 100_000;

/// Write beside the destination and replace it only after the new data is complete.
pub fn save(path: &Path, scene: &Scene) -> Result<(), String> {
    let data = encode(scene)?;
    let name = path.file_name().ok_or("Scene path has no file name")?;
    for attempt in 0..100 {
        let mut temp_name = name.to_os_string();
        temp_name.push(format!(".{}.{}.tmp", std::process::id(), attempt));
        let temp = path.with_file_name(temp_name);
        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
        {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        };
        let result = file
            .write_all(data.as_bytes())
            .and_then(|()| file.sync_all());
        drop(file);
        let result = result.and_then(|()| std::fs::rename(&temp, path));
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        return result.map_err(|e| e.to_string());
    }
    Err("Could not create a temporary scene file".into())
}

pub fn encode(scene: &Scene) -> Result<String, String> {
    if scene.objects.len() > MAX_OBJECTS {
        return Err("Scene has too many objects".into());
    }
    let mut out = format!("{HEADER}\n");
    for object in &scene.objects {
        if object.name.is_empty() || object.name.len() > 1024 {
            return Err("Object name must contain 1 to 1024 bytes".into());
        }
        validate_transform(&object.transform)?;
        out.push_str("object ");
        for byte in object.name.as_bytes() {
            write!(&mut out, "{byte:02x}").map_err(|e| e.to_string())?;
        }
        for value in object
            .transform
            .position
            .iter()
            .chain(&object.transform.rotation)
            .chain(&object.transform.scale)
        {
            write!(&mut out, " {value}").map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    Ok(out)
}

pub fn decode(text: &str) -> Result<Scene, String> {
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Err("Unsupported scene format".into());
    }
    let mut scene = Scene::default();
    for (index, line) in lines.enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let fail = || format!("Invalid scene data on line {}", index + 2);
        let parts: Vec<_> = line.split_whitespace().collect();
        if parts.len() != 11
            || parts[0] != "object"
            || parts[1].len() % 2 != 0
            || parts[1].len() > 2048
            || !parts[1].is_ascii()
        {
            return Err(fail());
        }
        let bytes = parts[1]
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                let hex = std::str::from_utf8(pair).map_err(|_| fail())?;
                u8::from_str_radix(hex, 16).map_err(|_| fail())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let name = String::from_utf8(bytes).map_err(|_| fail())?;
        if name.is_empty() {
            return Err(fail());
        }
        let mut values = [0.0; 9];
        for (value, part) in values.iter_mut().zip(&parts[2..]) {
            *value = part.parse().map_err(|_| fail())?;
        }
        let transform = Transform {
            position: values[0..3].try_into().map_err(|_| fail())?,
            rotation: values[3..6].try_into().map_err(|_| fail())?,
            scale: values[6..9].try_into().map_err(|_| fail())?,
        };
        validate_transform(&transform).map_err(|_| fail())?;
        scene.objects.push(SceneObject { name, transform });
        if scene.objects.len() > MAX_OBJECTS {
            return Err("Scene has too many objects".into());
        }
    }
    Ok(scene)
}

fn validate_transform(transform: &Transform) -> Result<(), String> {
    if !transform
        .position
        .iter()
        .chain(&transform.rotation)
        .chain(&transform.scale)
        .all(|v| v.is_finite())
        || transform.scale.iter().any(|v| *v < 0.001 || *v > 10_000.0)
    {
        return Err("Transforms must be finite and scale must be between 0.001 and 10000".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_replaces_scene() {
        let dir = std::env::temp_dir().join(format!(
            "gana-scene-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("test.gana");
        let mut scene = Scene::default();
        save(&path, &scene).unwrap();
        scene.objects.push(SceneObject {
            name: "Cube".into(),
            transform: Transform::default(),
        });
        save(&path, &scene).unwrap();
        assert_eq!(
            decode(&std::fs::read_to_string(&path).unwrap()).unwrap(),
            scene
        );
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn scene_round_trip() {
        let scene = Scene {
            objects: vec![SceneObject {
                name: "Cube α".into(),
                transform: Transform::default(),
            }],
        };
        assert_eq!(decode(&encode(&scene).unwrap()).unwrap(), scene);
    }

    #[test]
    fn rejects_invalid_data() {
        assert!(decode("gana-scene 2\n").is_err());
        assert!(decode("gana-scene 1\nobject 41 NaN 0 0 0 0 0 1 1 1\n").is_err());
        assert!(decode("gana-scene 1\nobject 41 0 0 0 0 0 0 0 1 1\n").is_err());
    }
}
