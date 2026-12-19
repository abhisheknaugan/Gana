use crate::math::{segment_distance, Camera, AXES, V3};
use gana_core::{Scene, SceneObject, Transform};
use std::path::PathBuf;

pub const TOP: i32 = 52;
pub const BOTTOM: i32 = 28;
pub const PANEL: i32 = 260;
pub type ScreenPoint = (f32, f32);
pub type Gizmo = (ScreenPoint, [ScreenPoint; 3]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    New,
    Open,
    Save,
    SaveAs,
    AddCube,
    Duplicate,
    Delete,
    Undo,
    Redo,
    Focus,
    Move,
    Rotate,
    Scale,
    ToggleSnap,
}

pub const COMMANDS: [(Command, &str, &str); 14] = [
    (Command::New, "New scene", "Ctrl+N"),
    (Command::Open, "Open scene", "Ctrl+O"),
    (Command::Save, "Save scene", "Ctrl+S"),
    (Command::SaveAs, "Save scene as", "Ctrl+Shift+S"),
    (Command::AddCube, "Add cube", ""),
    (Command::Duplicate, "Duplicate object", "Ctrl+D"),
    (Command::Delete, "Delete object", "Delete"),
    (Command::Undo, "Undo", "Ctrl+Z"),
    (Command::Redo, "Redo", "Ctrl+Y"),
    (Command::Focus, "Focus selection", "F"),
    (Command::Move, "Move tool", "1"),
    (Command::Rotate, "Rotate tool", "2"),
    (Command::Scale, "Scale tool", "3"),
    (Command::ToggleSnap, "Toggle snapping", "G"),
];

#[derive(Default)]
pub struct Palette {
    pub query: String,
    pub selected: usize,
}

impl Palette {
    pub fn matches(&self) -> Vec<Command> {
        let query = self.query.to_ascii_lowercase();
        COMMANDS
            .iter()
            .filter(|(_, name, shortcut)| {
                let text = format!("{name} {shortcut}").to_ascii_lowercase();
                query.split_whitespace().all(|word| text.contains(word))
            })
            .map(|(command, _, _)| *command)
            .collect()
    }
    pub fn step(&mut self, direction: i32) {
        let count = self.matches().len();
        if count != 0 {
            self.selected = (self.selected as i32 + direction).rem_euclid(count as i32) as usize;
        }
    }
    pub fn input(&mut self, ch: char) {
        if ch == '\u{8}' {
            self.query.pop();
        } else if !ch.is_control() && self.query.len() < 80 {
            self.query.push(ch);
        } else {
            return;
        }
        self.selected = 0;
    }
    pub fn current(&self) -> Option<Command> {
        self.matches().get(self.selected).copied()
    }
}

pub struct PaletteLayout {
    pub x: f32,
    pub y: f32,
    pub width: f32,
}
impl PaletteLayout {
    pub const ROWS: usize = 7;
    pub fn new(view_width: f32) -> Self {
        let width = (view_width - 24.).clamp(180., 480.);
        Self {
            x: (view_width - width) * 0.5,
            y: 68.,
            width,
        }
    }
    pub fn row_y(&self, row: usize) -> f32 {
        self.y + 76. + row as f32 * 28.
    }
    pub fn page(selected: usize) -> usize {
        selected / Self::ROWS * Self::ROWS
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        if x < self.x || x >= self.x + self.width {
            return None;
        }
        (0..Self::ROWS).find(|&row| (self.row_y(row)..self.row_y(row) + 28.).contains(&y))
    }
}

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
    pub snap: bool,
    pub palette: Option<Palette>,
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
            snap: false,
            palette: None,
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
    pub fn toggle_snap(&mut self) {
        self.snap = !self.snap;
        self.status = if self.snap {
            "Snapping on"
        } else {
            "Snapping off"
        }
        .into();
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
            Mode::Move => {
                let value = t.position[d.axis] + delta * factor;
                t.position[d.axis] = if self.snap {
                    snap_value(value, 1.)
                } else {
                    value
                };
            }
            Mode::Rotate => {
                let value = t.rotation[d.axis] + delta * 0.7;
                t.rotation[d.axis] = if self.snap {
                    snap_value(value, 15.)
                } else {
                    value
                };
            }
            Mode::Scale => {
                let value = (t.scale[d.axis] * (delta * 0.01).exp()).clamp(0.001, 10_000.);
                t.scale[d.axis] = if self.snap {
                    snap_value(value, 0.1).clamp(0.1, 10_000.)
                } else {
                    value
                };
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

fn snap_value(value: f32, step: f32) -> f32 {
    (value / step).round() * step
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_search_and_navigation() {
        let mut palette = Palette::default();
        assert_eq!(palette.matches().len(), COMMANDS.len());
        palette.step(-1);
        assert_eq!(palette.current(), Some(Command::ToggleSnap));
        palette.input('s');
        palette.input('n');
        assert_eq!(palette.current(), Some(Command::ToggleSnap));
        palette.input('\u{8}');
        palette.input('z');
        assert!(palette.current().is_none());
    }
    #[test]
    fn snapping_applies_to_drag_and_cancel_restores_scene() {
        let mut e = Editor {
            mode: Mode::Rotate,
            ..Editor::default()
        };
        e.toggle_snap();
        let original = e.scene.clone();
        e.drag = Some(Drag {
            axis: 1,
            start: (0., 0.),
            direction: (1., 0.),
            transform: original.objects[0].transform.clone(),
            original: original.clone(),
        });
        e.drag_gizmo((30., 0.));
        assert_eq!(e.scene.objects[0].transform.rotation[1], 15.);
        e.finish_gizmo(true);
        assert_eq!(e.scene, original);
        assert_eq!(snap_value(-1.6, 1.), -2.);
    }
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
