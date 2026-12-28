//! Scene outline rows and transform-independent folder editing.
use crate::editor::{Editor, Field};
use gana_core::Scene;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Terrain,
    Lighting,
    Environment,
    Point(usize),
    Spot(usize),
    Folder(u64),
    Object(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Member {
    Object(u64),
    Point(usize),
    Spot(usize),
}

impl Member {
    pub fn from_item(scene: &Scene, item: Item) -> Option<Self> {
        match item {
            Item::Object(i) => scene
                .objects
                .get(i)
                .filter(|o| o.parent.is_none())
                .map(|o| Self::Object(o.id)),
            Item::Point(i) => Some(Self::Point(i)),
            Item::Spot(i) => Some(Self::Spot(i)),
            _ => None,
        }
    }
    fn folder(self, organization: &gana_core::SceneOrganization) -> Option<u64> {
        match self {
            Self::Object(id) => organization.objects.get(&id),
            Self::Point(i) => organization.point_lights.get(&i),
            Self::Spot(i) => organization.spot_lights.get(&i),
        }
        .copied()
    }

    fn set(self, organization: &mut gana_core::SceneOrganization, folder: Option<u64>) {
        fn update<K: Ord>(
            map: &mut std::collections::BTreeMap<K, u64>,
            key: K,
            folder: Option<u64>,
        ) {
            if let Some(folder) = folder {
                map.insert(key, folder);
            } else {
                map.remove(&key);
            }
        }
        match self {
            Self::Object(id) => update(&mut organization.objects, id, folder),
            Self::Point(i) => update(&mut organization.point_lights, i, folder),
            Self::Spot(i) => update(&mut organization.spot_lights, i, folder),
        }
    }

    fn exists(self, scene: &Scene) -> bool {
        match self {
            Self::Object(id) => scene
                .objects
                .iter()
                .any(|o| o.id == id && o.parent.is_none()),
            Self::Point(i) => i < scene.point_lights.len(),
            Self::Spot(i) => i < scene.spot_lights.len(),
        }
    }
}

pub fn rows(scene: &Scene, collapsed: &HashSet<Item>) -> Vec<(Item, usize, bool)> {
    let mut children: HashMap<Item, Vec<Item>> = HashMap::new();
    let mut roots = vec![Item::Terrain, Item::Lighting, Item::Environment];
    for (i, _) in scene.point_lights.iter().enumerate() {
        children
            .entry(
                scene
                    .organization
                    .point_lights
                    .get(&i)
                    .copied()
                    .map_or(Item::Lighting, Item::Folder),
            )
            .or_default()
            .push(Item::Point(i));
    }
    for (i, _) in scene.spot_lights.iter().enumerate() {
        children
            .entry(
                scene
                    .organization
                    .spot_lights
                    .get(&i)
                    .copied()
                    .map_or(Item::Lighting, Item::Folder),
            )
            .or_default()
            .push(Item::Spot(i));
    }
    for folder in &scene.organization.folders {
        let item = Item::Folder(folder.id);
        if let Some(parent) = folder.parent {
            children.entry(Item::Folder(parent)).or_default().push(item);
        } else {
            roots.push(item);
        }
    }
    let indices: HashMap<_, _> = scene
        .objects
        .iter()
        .enumerate()
        .map(|(i, o)| (o.id, i))
        .collect();
    for (index, object) in scene.objects.iter().enumerate() {
        let item = Item::Object(index);
        let parent = if let Some(parent) = object.parent {
            indices.get(&parent).copied().map(Item::Object)
        } else if let Some(folder) = scene.organization.objects.get(&object.id) {
            Some(Item::Folder(*folder))
        } else if object.mesh.is_some_and(|id| scene.terrain(id).is_some()) {
            Some(Item::Terrain)
        } else {
            None
        };
        if let Some(parent) = parent {
            children.entry(parent).or_default().push(item);
        } else {
            roots.push(item);
        }
    }
    let mut stack: Vec<_> = roots.into_iter().rev().map(|item| (item, 0)).collect();
    let mut result = Vec::new();
    while let Some((item, depth)) = stack.pop() {
        let descendants = children.get(&item);
        let expandable =
            descendants.is_some_and(|list| !list.is_empty()) || matches!(item, Item::Folder(_));
        result.push((item, depth, expandable));
        if !collapsed.contains(&item) {
            if let Some(list) = descendants {
                stack.extend(list.iter().rev().map(|&child| (child, depth + 1)));
            }
        }
    }
    result
}

pub fn name(scene: &Scene, item: Item) -> String {
    match item {
        Item::Terrain => "Terrain".into(),
        Item::Lighting => "Lighting".into(),
        Item::Environment => "Environment".into(),
        Item::Point(i) => format!("Point light {}", i + 1),
        Item::Spot(i) => format!("Spot light {}", i + 1),
        Item::Folder(id) => scene
            .organization
            .folders
            .iter()
            .find(|f| f.id == id)
            .map_or_else(|| "Folder".into(), |f| f.name.clone()),
        Item::Object(i) => scene
            .objects
            .get(i)
            .map_or_else(String::new, |o| o.name.clone()),
    }
}

impl Editor {
    pub fn select_outline_light(&mut self, item: Item) {
        let folder = match item {
            Item::Point(i) if i < self.scene.point_lights.len() => {
                self.point_light_index = Some(i);
                self.spot_light_index = None;
                self.scene.organization.point_lights.get(&i).copied()
            }
            Item::Spot(i) if i < self.scene.spot_lights.len() => {
                self.spot_light_index = Some(i);
                self.point_light_index = None;
                self.scene.organization.spot_lights.get(&i).copied()
            }
            _ => return,
        };
        self.selected = None;
        self.outline_selected = Some(item);
        self.outline_collapsed.remove(&Item::Lighting);
        let mut cursor = folder;
        let mut visited = HashSet::new();
        while let Some(id) = cursor {
            if !visited.insert(id) {
                break;
            }
            self.outline_collapsed.remove(&Item::Folder(id));
            cursor = self
                .scene
                .organization
                .folders
                .iter()
                .find(|f| f.id == id)
                .and_then(|f| f.parent);
        }
        self.asset_view = false;
        self.project_view = false;
        self.content_focus = None;
        self.details.asset_mode = false;
        self.details.project_mode = false;
        self.details.material_slot = None;
        self.details.query.clear();
        self.details.scroll = 0;
        self.lighting_view = false;
        self.environment_view = false;
        self.material_view = false;
        self.audio_view = false;
        self.water_view = false;
        self.particle_page = None;
        self.dock.visible = true;
        self.dock.scene_visible = true;
        self.dock.inspector_visible = true;
        self.scroll_to_outline(item);
    }
    fn selected_folder_member(&self) -> Option<Member> {
        match self.outline_selected {
            Some(Item::Point(i)) => return Some(Member::Point(i)),
            Some(Item::Spot(i)) => return Some(Member::Spot(i)),
            _ => {}
        }
        self.selected
            .and_then(|i| self.scene.objects.get(i))
            .filter(|o| o.parent.is_none())
            .map(|o| Member::Object(o.id))
    }

    pub fn new_scene_folder(&mut self, move_selection: bool) {
        let object = if move_selection {
            match self.selected_folder_member() {
                Some(member) if member.exists(&self.scene) => Some(member),
                _ => {
                    self.status = "Select a root object or light first".into();
                    return;
                }
            }
        } else {
            None
        };
        let parent = if !move_selection {
            match self.outline_selected {
                Some(Item::Folder(id)) => Some(id),
                _ => None,
            }
        } else {
            None
        };
        let mut next = self.scene.organization.clone();
        match next.create("New folder".into(), parent) {
            Ok(id) => {
                if let Some(object) = object {
                    object.set(&mut next, Some(id));
                }
                self.checkpoint();
                self.scene.organization = next;
                self.outline_selected = Some(Item::Folder(id));
                self.selected = None;
                self.folder_move = None;
                self.asset_view = false;
                self.dock.visible = true;
                self.dock.scene_visible = true;
                self.outline_collapsed.remove(&Item::Folder(id));
                if let Some(parent) = parent {
                    self.outline_collapsed.remove(&Item::Folder(parent));
                }
                self.begin_edit(Field::SceneFolderName(id));
                self.scroll_to_outline(Item::Folder(id));
                self.status = "Name the scene folder".into();
            }
            Err(error) => self.status = error,
        }
    }

    pub fn scroll_to_outline(&mut self, item: Item) {
        if let Some(index) = rows(&self.scene, &self.outline_collapsed)
            .iter()
            .position(|r| r.0 == item)
        {
            let visible = ((self.dock.scene_height.clamp(120, 500) - 34) / 24).max(1) as usize;
            self.list_scroll = (index + 1).saturating_sub(visible);
        }
    }

    pub fn begin_folder_move(&mut self) {
        match self.selected_folder_member() {
            Some(member) if member.exists(&self.scene) => {
                self.folder_move = Some(member);
                self.asset_view = false;
                self.dock.visible = true;
                self.dock.scene_visible = true;
                self.status = "Click a scene folder to move the selection".into();
            }
            _ => self.status = "Select a root object or light first".into(),
        }
    }

    pub fn finish_folder_move(&mut self, folder: u64) {
        let Some(object) = self.folder_move.take() else {
            return;
        };
        if !self
            .scene
            .organization
            .folders
            .iter()
            .any(|f| f.id == folder)
            || !object.exists(&self.scene)
        {
            self.status = "Folder or root object no longer exists".into();
            return;
        }
        if object.folder(&self.scene.organization) != Some(folder) {
            self.checkpoint();
            object.set(&mut self.scene.organization, Some(folder));
        }
        self.outline_collapsed.remove(&Item::Folder(folder));
        self.outline_selected = match object {
            Member::Point(i) => Some(Item::Point(i)),
            Member::Spot(i) => Some(Item::Spot(i)),
            Member::Object(_) => None,
        };
        self.status = "Object moved to scene folder".into();
    }

    pub fn remove_from_folder(&mut self) {
        let Some(member) = self.selected_folder_member() else {
            return;
        };
        if member.folder(&self.scene.organization).is_some() {
            self.checkpoint();
            member.set(&mut self.scene.organization, None);
            self.status = "Item removed from scene folder".into();
        }
    }

    pub fn edit_selected_folder(&mut self, delete: bool) {
        let Some(Item::Folder(id)) = self.outline_selected else {
            self.status = "Select a scene folder first".into();
            return;
        };
        if delete {
            if self.scene.organization.folders.iter().any(|f| f.id == id) {
                self.checkpoint();
                if let Err(error) = self.scene.organization.remove(id) {
                    self.status = error;
                    return;
                }
                self.outline_selected = None;
                self.outline_collapsed.remove(&Item::Folder(id));
                self.status = "Folder removed, contents preserved".into();
            }
        } else {
            self.begin_edit(Field::SceneFolderName(id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{SceneObject, Transform};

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
    fn outline_shows_systems_folders_and_object_children() {
        let mut scene = Scene {
            objects: vec![object(1, None), object(2, Some(1)), object(3, None)],
            point_lights: vec![Default::default()],
            ..Default::default()
        };
        let house = scene.organization.create("House".into(), None).unwrap();
        let bathroom = scene
            .organization
            .create("Bathroom".into(), Some(house))
            .unwrap();
        scene.organization.objects.insert(1, bathroom);
        let all = rows(&scene, &HashSet::new());
        assert!(all.contains(&(Item::Point(0), 1, false)));
        assert!(all.contains(&(Item::Object(1), 3, false)));
        assert!(all.contains(&(Item::Object(2), 0, false)));
        let collapsed = rows(&scene, &HashSet::from([Item::Folder(house)]));
        assert!(!collapsed.iter().any(|r| r.0 == Item::Object(1)));
    }

    #[test]
    fn selecting_spotlight_reveals_it_and_edits_its_details() {
        let mut editor = Editor::default();
        editor.add_spot_light();
        editor.outline_collapsed.insert(Item::Lighting);
        editor.select_outline_light(Item::Spot(0));
        assert!(!editor.outline_collapsed.contains(&Item::Lighting));
        assert!(rows(&editor.scene, &editor.outline_collapsed)
            .iter()
            .any(|r| r.0 == Item::Spot(0)));
        assert!(crate::details::active(&editor));
        assert!(crate::details::rows(&editor).iter().any(|r| matches!(
            r,
            crate::details::Row::Property("Outer angle", _, Field::SpotLight(12))
        )));
        editor.begin_edit(Field::SpotLight(6));
        editor.edit.as_mut().unwrap().text = "4.5".into();
        editor.commit_edit();
        assert_eq!(editor.scene.spot_lights[0].point.intensity, 4.5);
    }

    #[test]
    fn folder_edits_are_undoable_and_do_not_reparent_objects() {
        let mut editor = Editor::default();
        editor.replace_scene(
            Scene {
                objects: vec![object(1, None)],
                ..Default::default()
            },
            None,
        );
        editor.selected = Some(0);
        let transforms = editor.scene.world_transforms().unwrap();
        editor.new_scene_folder(true);
        let Some(Item::Folder(id)) = editor.outline_selected else {
            panic!("Missing folder");
        };
        editor.edit.as_mut().unwrap().text = "House".into();
        editor.commit_edit();
        assert_eq!(editor.scene.organization.objects.get(&1), Some(&id));
        assert_eq!(editor.scene.objects[0].parent, None);
        assert_eq!(editor.scene.world_transforms().unwrap(), transforms);
        editor.edit_selected_folder(true);
        assert!(editor.scene.organization.is_empty());
        editor.undo();
        assert_eq!(editor.scene.organization.objects.get(&1), Some(&id));
    }
}
