//! Transform-independent folders for organizing the editor's scene outline.
use crate::Scene;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneFolder {
    pub id: u64,
    pub parent: Option<u64>,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SceneOrganization {
    pub folders: Vec<SceneFolder>,
    /// Root object ID to folder ID. Object parenting remains independent.
    pub objects: BTreeMap<u64, u64>,
    pub point_lights: BTreeMap<usize, u64>,
    pub spot_lights: BTreeMap<usize, u64>,
}

impl SceneOrganization {
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
            && self.objects.is_empty()
            && self.point_lights.is_empty()
            && self.spot_lights.is_empty()
    }

    pub fn valid_name(name: &str) -> bool {
        !name.trim().is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
    }

    pub fn create(&mut self, name: String, parent: Option<u64>) -> Result<u64, String> {
        if !Self::valid_name(&name)
            || parent.is_some_and(|id| !self.folders.iter().any(|f| f.id == id))
        {
            return Err("Invalid scene folder name or parent".into());
        }
        let id = self
            .folders
            .iter()
            .map(|f| f.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or("Scene folder IDs exhausted")?;
        self.folders.push(SceneFolder { id, parent, name });
        Ok(id)
    }

    pub fn remove(&mut self, id: u64) -> Result<(), String> {
        let index = self
            .folders
            .iter()
            .position(|f| f.id == id)
            .ok_or("Missing scene folder")?;
        let parent = self.folders.remove(index).parent;
        for folder in &mut self.folders {
            if folder.parent == Some(id) {
                folder.parent = parent;
            }
        }
        self.objects.retain(|_, folder| {
            if *folder != id {
                return true;
            }
            if let Some(parent) = parent {
                *folder = parent;
                true
            } else {
                false
            }
        });
        for lights in [&mut self.point_lights, &mut self.spot_lights] {
            lights.retain(|_, folder| {
                if *folder != id {
                    return true;
                }
                if let Some(parent) = parent {
                    *folder = parent;
                    true
                } else {
                    false
                }
            });
        }
        Ok(())
    }

    pub fn remove_light(&mut self, index: usize, spot: bool) {
        let lights = if spot {
            &mut self.spot_lights
        } else {
            &mut self.point_lights
        };
        *lights = std::mem::take(lights)
            .into_iter()
            .filter_map(|(i, folder)| {
                if i == index {
                    None
                } else {
                    Some((i - usize::from(i > index), folder))
                }
            })
            .collect();
    }

    pub fn validate(&self, scene: &Scene) -> Result<(), String> {
        let mut folders = HashMap::new();
        for folder in &self.folders {
            if folder.id == 0
                || !Self::valid_name(&folder.name)
                || folders.insert(folder.id, folder.parent).is_some()
            {
                return Err("Invalid or duplicate scene folder".into());
            }
        }
        let mut complete = HashSet::new();
        for &id in folders.keys() {
            let mut path = HashSet::new();
            let mut cursor = Some(id);
            while let Some(current) = cursor {
                if complete.contains(&current) {
                    break;
                }
                if !path.insert(current) {
                    return Err("Scene folder cycle".into());
                }
                cursor = *folders.get(&current).ok_or("Missing parent scene folder")?;
            }
            complete.extend(path);
        }
        let roots: HashSet<_> = scene
            .objects
            .iter()
            .filter(|o| o.parent.is_none())
            .map(|o| o.id)
            .collect();
        if self
            .objects
            .iter()
            .any(|(object, folder)| !roots.contains(object) || !folders.contains_key(folder))
        {
            return Err("Scene folder refers to a missing folder or non-root object".into());
        }
        for (lights, count) in [
            (&self.point_lights, scene.point_lights.len()),
            (&self.spot_lights, scene.spot_lights.len()),
        ] {
            if lights
                .iter()
                .any(|(&index, folder)| index >= count || !folders.contains_key(folder))
            {
                return Err("Scene folder refers to a missing light or folder".into());
            }
        }
        Ok(())
    }
}

pub(crate) fn encode(organization: &SceneOrganization, out: &mut String) {
    use std::fmt::Write;
    for folder in &organization.folders {
        write!(
            out,
            "scene-folder {} {} ",
            folder.id,
            folder.parent.unwrap_or(0)
        )
        .unwrap();
        for byte in folder.name.as_bytes() {
            write!(out, "{byte:02x}").unwrap();
        }
        out.push('\n');
    }
    for (object, folder) in &organization.objects {
        writeln!(out, "scene-folder-item {object} {folder}").unwrap();
    }
    for (kind, lights) in [
        ("point", &organization.point_lights),
        ("spot", &organization.spot_lights),
    ] {
        for (index, folder) in lights {
            writeln!(out, "scene-folder-{kind} {index} {folder}").unwrap();
        }
    }
}

pub(crate) fn decode_line(organization: &mut SceneOrganization, line: &str) -> Result<(), String> {
    let fields: Vec<_> = line.split_whitespace().collect();
    let number = |text: &str| {
        text.parse::<u64>()
            .map_err(|_| "Invalid scene folder ID".to_string())
    };
    match fields.as_slice() {
        ["scene-folder", id, parent, hex]
            if hex.len() <= 256
                && hex.len().is_multiple_of(2)
                && hex.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            let bytes = hex
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
                .collect();
            let name = String::from_utf8(bytes).map_err(|_| "Invalid scene folder name")?;
            let parent = number(parent)?;
            organization.folders.push(SceneFolder {
                id: number(id)?,
                parent: (parent != 0).then_some(parent),
                name,
            });
        }
        ["scene-folder-item", object, folder] => {
            if organization
                .objects
                .insert(number(object)?, number(folder)?)
                .is_some()
            {
                return Err("Duplicate scene folder item".into());
            }
        }
        [kind @ ("scene-folder-point" | "scene-folder-spot"), index, folder] => {
            let index = usize::try_from(number(index)?).map_err(|_| "Invalid scene light index")?;
            let lights = if *kind == "scene-folder-point" {
                &mut organization.point_lights
            } else {
                &mut organization.spot_lights
            };
            if lights.insert(index, number(folder)?).is_some() {
                return Err("Duplicate scene folder light".into());
            }
        }
        _ => return Err("Invalid scene folder record".into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SceneObject, Transform};

    fn object(id: u64, parent: Option<u64>) -> SceneObject {
        SceneObject {
            id,
            parent,
            mesh: None,
            material: None,
            name: format!("Object {id}"),
            transform: Transform::default(),
        }
    }

    #[test]
    fn folders_round_trip_without_changing_world_poses() {
        let mut scene = Scene {
            objects: vec![object(1, None), object(2, Some(1)), object(3, None)],
            ..Default::default()
        };
        let before = scene.world_transforms().unwrap();
        let house = scene.organization.create("House".into(), None).unwrap();
        let bathroom = scene
            .organization
            .create("Bathroom 🛁".into(), Some(house))
            .unwrap();
        scene.organization.objects.insert(1, bathroom);
        scene.organization.objects.insert(3, house);
        scene.organization.validate(&scene).unwrap();
        assert_eq!(scene.world_transforms().unwrap(), before);
        let encoded = crate::scene_io::encode(&scene).unwrap();
        assert!(encoded.starts_with("gana-scene 64\n"));
        let loaded = crate::scene_io::decode(&encoded).unwrap();
        assert_eq!(loaded.organization, scene.organization);
        assert_eq!(loaded.world_transforms().unwrap(), before);
        scene.organization.remove(house).unwrap();
        assert_eq!(scene.organization.folders[0].parent, None);
        assert!(!scene.organization.objects.contains_key(&3));
        scene.organization.validate(&scene).unwrap();
    }

    #[test]
    fn invalid_references_cycles_and_duplicate_records_are_rejected() {
        let mut scene = Scene {
            objects: vec![object(1, None), object(2, Some(1))],
            ..Default::default()
        };
        let a = scene.organization.create("A".into(), None).unwrap();
        let b = scene.organization.create("B".into(), Some(a)).unwrap();
        scene.organization.folders[0].parent = Some(b);
        assert!(scene.organization.validate(&scene).is_err());
        scene.organization.folders[0].parent = None;
        scene.organization.objects.insert(2, a);
        assert!(scene.organization.validate(&scene).is_err());
        scene.organization.objects.clear();
        assert!(decode_line(&mut scene.organization, "scene-folder-item 1 1").is_ok());
        assert!(decode_line(&mut scene.organization, "scene-folder-item 1 2").is_err());
        assert!(decode_line(&mut scene.organization, "scene-folder 7 0 zzzz").is_err());
    }

    #[test]
    fn parenting_removes_folder_membership() {
        let mut scene = Scene {
            objects: vec![object(1, None), object(2, None)],
            ..Default::default()
        };
        let folder = scene.organization.create("House".into(), None).unwrap();
        scene.organization.objects.insert(2, folder);
        scene.reparent_preserving_world(2, Some(1)).unwrap();
        assert!(scene.organization.objects.is_empty());
        scene.organization.validate(&scene).unwrap();
    }

    #[test]
    fn light_folders_round_trip_and_follow_light_removal() {
        let mut scene = Scene {
            point_lights: vec![Default::default(); 3],
            spot_lights: vec![Default::default()],
            ..Default::default()
        };
        let folder = scene.organization.create("House".into(), None).unwrap();
        scene.organization.point_lights.insert(2, folder);
        scene.organization.spot_lights.insert(0, folder);
        let text = crate::scene_io::encode(&scene).unwrap();
        let loaded = crate::scene_io::decode(&text).unwrap();
        assert_eq!(loaded.organization, scene.organization);
        scene.point_lights.remove(0);
        scene.organization.remove_light(0, false);
        assert_eq!(scene.organization.point_lights.get(&1), Some(&folder));
        scene.organization.validate(&scene).unwrap();
        scene.organization.remove(folder).unwrap();
        assert!(scene.organization.is_empty());
    }
}
