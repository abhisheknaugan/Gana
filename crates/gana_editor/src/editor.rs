use crate::math::{segment_distance, Camera, AXES, V3};
use gana_core::{Scene, SceneObject, Transform};
use std::path::PathBuf;

pub const TOP: i32 = 52;
pub const BOTTOM: i32 = 28;
pub const PANEL: i32 = 260;
pub type ScreenPoint = (f32, f32);
pub type Gizmo = (ScreenPoint, [ScreenPoint; 3]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Move,
    Rotate,
    Scale,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Value(usize, usize),
}

#[derive(Clone, Debug)]
pub struct Edit {
    pub field: Field,
    pub text: String,
    pub replace: bool,
}
#[derive(Clone, Debug)]
pub struct Drag {
    pub axis: usize,
    pub start: (f32, f32),
    pub direction: (f32, f32),
    pub original: Scene,
    pub transform: Transform,
}

pub struct Editor {
    pub scene: Scene,
    pub selected: Option<usize>,
    pub camera: Camera,
    pub mode: Mode,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    pub status: String,
    pub edit: Option<Edit>,
    pub drag: Option<Drag>,
    pub right_drag: Option<(i32, i32)>,
    pub list_scroll: usize,
    undo: Vec<Scene>,
    redo: Vec<Scene>,
}

impl Default for Editor {
    fn default() -> Self {
        let mut e = Self {
            scene: Scene::default(),
            selected: None,
            camera: Camera::default(),
            mode: Mode::Move,
            path: None,
            dirty: false,
            status: "Ready".into(),
            edit: None,
            drag: None,
            right_drag: None,
            list_scroll: 0,
            undo: Vec::new(),
            redo: Vec::new(),
        };
        e.scene.objects.push(SceneObject {
            name: "Cube".into(),
            transform: Transform {
                position: [0., 0.5, 0.],
                ..Transform::default()
            },
        });
        e.selected = Some(0);
        e
    }
}

impl Editor {
    pub fn checkpoint(&mut self) {
        self.undo.push(self.scene.clone());
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
    }
    fn normalize_selection(&mut self) {
        if self.selected.is_some_and(|i| i >= self.scene.objects.len()) {
            self.selected = self.scene.objects.len().checked_sub(1);
        }
        self.edit = None;
        self.drag = None;
    }
    pub fn undo(&mut self) {
        if let Some(old) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.scene, old));
            self.dirty = true;
            self.normalize_selection();
            self.status = "Undo".into();
        }
    }
    pub fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.scene, next));
            self.dirty = true;
            self.normalize_selection();
            self.status = "Redo".into();
        }
    }
    fn unique_name(&self, base: &str) -> String {
        if !self.scene.objects.iter().any(|o| o.name == base) {
            return base.into();
        }
        for n in 2..=100_001 {
            let name = format!("{base} {n}");
            if !self.scene.objects.iter().any(|o| o.name == name) {
                return name;
            }
        }
        format!("{base} {}", self.scene.objects.len())
    }
    pub fn add_cube(&mut self) {
        self.checkpoint();
        let name = self.unique_name("Cube");
        let x = if self.scene.objects.is_empty() {
            0.
        } else {
            self.scene.objects.len() as f32 * 1.5
        };
        self.scene.objects.push(SceneObject {
            name,
            transform: Transform {
                position: [x, 0.5, 0.],
                ..Transform::default()
            },
        });
        self.selected = Some(self.scene.objects.len() - 1);
        self.reveal_selection();
        self.status = "Cube added".into();
    }
    pub fn duplicate(&mut self) {
        if let Some(mut obj) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .cloned()
        {
            self.checkpoint();
            obj.name = self.unique_name(&obj.name);
            obj.transform.position[0] += 1.5;
            self.scene.objects.push(obj);
            self.selected = Some(self.scene.objects.len() - 1);
            self.reveal_selection();
            self.status = "Object duplicated".into();
        }
    }
    pub fn delete(&mut self) {
        if let Some(i) = self.selected.filter(|i| *i < self.scene.objects.len()) {
            self.checkpoint();
            self.scene.objects.remove(i);
            self.selected = None;
            self.edit = None;
            self.status = "Object deleted".into();
        }
    }
    fn reveal_selection(&mut self) {
        if let Some(i) = self.selected {
            self.list_scroll = i.saturating_sub(6);
        }
    }
    pub fn replace_scene(&mut self, scene: Scene, path: Option<PathBuf>) {
        self.scene = scene;
        self.path = path;
        self.selected = None;
        self.edit = None;
        self.drag = None;
        self.undo.clear();
        self.redo.clear();
        self.dirty = false;
        self.list_scroll = 0;
    }
    pub fn begin_edit(&mut self, field: Field) {
        if let Some(o) = self.selected.and_then(|i| self.scene.objects.get(i)) {
            let text = match field {
                Field::Name => o.name.clone(),
                Field::Value(g, a) => format!(
                    "{:.3}",
                    [
                        o.transform.position,
                        o.transform.rotation,
                        o.transform.scale
                    ][g][a]
                ),
            };
            self.edit = Some(Edit {
                field,
                text,
                replace: true,
            });
        }
    }
    pub fn edit_char(&mut self, ch: char) {
        if let Some(edit) = &mut self.edit {
            if ch == '\u{8}' {
                if edit.replace {
                    edit.text.clear();
                    edit.replace = false;
                } else {
                    edit.text.pop();
                }
            } else if !ch.is_control()
                && edit.text.len() < 128
                && (edit.field == Field::Name || "0123456789.-+eE".contains(ch))
            {
                if edit.replace {
                    edit.text.clear();
                    edit.replace = false;
                }
                edit.text.push(ch);
            }
        }
    }
    pub fn commit_edit(&mut self) {
        let Some(edit) = self.edit.take() else { return };
        let Some(i) = self.selected.filter(|i| *i < self.scene.objects.len()) else {
            return;
        };
        match edit.field {
            Field::Name if !edit.text.trim().is_empty() => {
                if self.scene.objects[i].name != edit.text {
                    self.checkpoint();
                    self.scene.objects[i].name = edit.text;
                }
            }
            Field::Value(g, a) => match edit.text.parse::<f32>() {
                Ok(v) if v.is_finite() && (g != 2 || (0.001..=10_000.).contains(&v)) => {
                    let t = &self.scene.objects[i].transform;
                    if [t.position, t.rotation, t.scale][g][a] != v {
                        self.checkpoint();
                        let t = &mut self.scene.objects[i].transform;
                        match g {
                            0 => t.position[a] = v,
                            1 => t.rotation[a] = v,
                            _ => t.scale[a] = v,
                        }
                    }
                }
                _ => self.status = "Invalid value".into(),
            },
            _ => self.status = "Name cannot be empty".into(),
        }
    }
    pub fn gizmo(&self, w: f32, h: f32) -> Option<Gizmo> {
        let o = self.selected.and_then(|i| self.scene.objects.get(i))?;
        let p = V3::from(o.transform.position);
        let center = self.camera.project(p, w, h)?;
        let size = ((p - self.camera.position).length() * 0.14).clamp(0.35, 1000.);
        let mut ends = [center; 3];
        for a in 0..3 {
            ends[a] = self.camera.project(p + AXES[a] * size, w, h)?;
        }
        Some((center, ends))
    }
    pub fn start_gizmo(&mut self, p: (f32, f32), w: f32, h: f32) -> bool {
        let Some((center, ends)) = self.gizmo(w, h) else {
            return false;
        };
        let mut best = None;
        let mut distance = 9.;
        for (a, end) in ends.iter().enumerate() {
            let (d, t) = segment_distance(p, center, *end);
            if d < distance && t > 0.2 {
                distance = d;
                best = Some(a);
            }
        }
        let Some(axis) = best else { return false };
        let end = ends[axis];
        let dx = end.0 - center.0;
        let dy = end.1 - center.1;
        let len = (dx * dx + dy * dy).sqrt();
        let Some(transform) = self
            .selected
            .and_then(|i| self.scene.objects.get(i))
            .map(|o| o.transform.clone())
        else {
            return false;
        };
        self.drag = Some(Drag {
            axis,
            start: p,
            direction: (dx / len, dy / len),
            original: self.scene.clone(),
            transform,
        });
        true
    }
    pub fn drag_gizmo(&mut self, p: (f32, f32)) {
        let Some(d) = &self.drag else { return };
        let Some(i) = self.selected.filter(|i| *i < self.scene.objects.len()) else {
            return;
        };
        let delta = (p.0 - d.start.0) * d.direction.0 + (p.1 - d.start.1) * d.direction.1;
        let factor = (V3::from(d.transform.position) - self.camera.position).length() * 0.0018;
        let t = &mut self.scene.objects[i].transform;
        *t = d.transform.clone();
        match self.mode {
            Mode::Move => t.position[d.axis] += delta * factor,
            Mode::Rotate => t.rotation[d.axis] += delta * 0.7,
            Mode::Scale => {
                t.scale[d.axis] = (t.scale[d.axis] * (delta * 0.01).exp()).clamp(0.001, 10_000.)
            }
        }
    }
    pub fn finish_gizmo(&mut self, cancel: bool) {
        if let Some(d) = self.drag.take() {
            if cancel {
                self.scene = d.original;
            } else if self.scene != d.original {
                self.undo.push(d.original);
                if self.undo.len() > 100 {
                    self.undo.remove(0);
                }
                self.redo.clear();
                self.dirty = true;
                self.status = "Transform updated".into();
            }
        }
    }
    pub fn pick(&mut self, p: (f32, f32), w: f32, h: f32) {
        let ray = self.camera.ray(p.0, p.1, w, h);
        self.selected = self
            .scene
            .objects
            .iter()
            .enumerate()
            .filter_map(|(i, o)| {
                crate::math::hit_cube(self.camera.position, ray, &o.transform).map(|d| (i, d))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i);
        self.edit = None;
        self.status = if self.selected.is_some() {
            "Object selected"
        } else {
            "No selection"
        }
        .into();
    }
    pub fn move_camera(&mut self, local: V3, dt: f32, fast: bool) {
        let (r, _, f) = self.camera.basis();
        let v = r * local.0 + V3(0., 1., 0.) * local.1 + f * local.2;
        self.camera.position = self.camera.position + v.unit() * (dt * if fast { 18. } else { 6. });
    }
    pub fn focus(&mut self) {
        if let Some(o) = self.selected.and_then(|i| self.scene.objects.get(i)) {
            let size = o.transform.scale.iter().copied().fold(1.0_f32, f32::max);
            self.camera.position =
                V3::from(o.transform.position) - self.camera.forward() * (size * 3.5);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_can_be_undone_and_redone() {
        let mut e = Editor::default();
        e.add_cube();
        assert_eq!(e.scene.objects.len(), 2);
        e.undo();
        assert_eq!(e.scene.objects.len(), 1);
        e.redo();
        assert_eq!(e.scene.objects.len(), 2);
    }
    #[test]
    fn invalid_scale_is_rejected() {
        let mut e = Editor::default();
        e.begin_edit(Field::Value(2, 0));
        e.edit_char('-');
        e.edit_char('1');
        e.commit_edit();
        assert_eq!(e.scene.objects[0].transform.scale[0], 1.);
    }
    #[test]
    fn picking_initial_cube() {
        let mut e = Editor::default();
        let p = e.camera.project(V3(0., 0.5, 0.), 800., 600.).unwrap();
        e.selected = None;
        e.pick(p, 800., 600.);
        assert_eq!(e.selected, Some(0));
    }
}
