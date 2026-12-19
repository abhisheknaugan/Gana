use crate::editor::PANEL;
use std::path::{Path, PathBuf};

const MAX_PANEL: i32 = 480;
const MIN_VIEWPORT: i32 = 320;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    Left,
    #[default]
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dock {
    pub side: Side,
    pub visible: bool,
    pub width: i32,
    pub scene_visible: bool,
    pub inspector_visible: bool,
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            side: Side::Right,
            visible: true,
            width: PANEL,
            scene_visible: true,
            inspector_visible: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub viewport_x: i32,
    pub viewport_width: i32,
    pub panel_x: Option<i32>,
    pub panel_width: i32,
}

impl Dock {
    pub fn geometry(self, width: i32) -> Geometry {
        let width = width.max(1);
        let panel_width = self
            .width
            .clamp(PANEL, MAX_PANEL)
            .min((width - MIN_VIEWPORT).max(0));
        let panel_width = if panel_width < PANEL { 0 } else { panel_width };
        if !self.visible || (!self.scene_visible && !self.inspector_visible) || panel_width == 0 {
            return Geometry {
                viewport_x: 0,
                viewport_width: width,
                panel_x: None,
                panel_width: 0,
            };
        }
        match self.side {
            Side::Left => Geometry {
                viewport_x: panel_width,
                viewport_width: width - panel_width,
                panel_x: Some(0),
                panel_width,
            },
            Side::Right => Geometry {
                viewport_x: 0,
                viewport_width: width - panel_width,
                panel_x: Some(width - panel_width),
                panel_width,
            },
        }
    }

    pub fn inspector_offset(self) -> i32 {
        if self.scene_visible {
            0
        } else {
            -210
        }
    }

    pub fn toggle_scene(&mut self) {
        if !self.visible {
            self.visible = true;
            self.scene_visible = true;
        } else {
            self.scene_visible = !self.scene_visible;
        }
    }

    pub fn toggle_inspector(&mut self) {
        if !self.visible {
            self.visible = true;
            self.inspector_visible = true;
        } else {
            self.inspector_visible = !self.inspector_visible;
        }
    }

    pub fn move_to(&mut self, side: Side) {
        self.side = side;
        self.visible = true;
        if !self.scene_visible && !self.inspector_visible {
            self.scene_visible = true;
            self.inspector_visible = true;
        }
    }

    pub fn toggle(&mut self) {
        if self.visible && !self.scene_visible && !self.inspector_visible {
            self.scene_visible = true;
            self.inspector_visible = true;
            return;
        }
        self.visible = !self.visible;
        if self.visible && !self.scene_visible && !self.inspector_visible {
            self.scene_visible = true;
            self.inspector_visible = true;
        }
    }

    pub fn resize(&mut self, pointer_x: i32, window_width: i32) {
        let requested = match self.side {
            Side::Left => pointer_x,
            Side::Right => window_width.saturating_sub(pointer_x),
        };
        let max = (window_width - MIN_VIEWPORT).clamp(PANEL, MAX_PANEL);
        self.width = requested.clamp(PANEL, max);
    }

    pub fn encode(self) -> String {
        let side = match self.side {
            Side::Left => "left",
            Side::Right => "right",
        };
        format!(
            "version=2\nside={side}\nvisible={}\nwidth={}\nscene={}\ninspector={}\n",
            self.visible, self.width, self.scene_visible, self.inspector_visible
        )
    }

    pub fn decode(text: &str) -> Option<Self> {
        let mut version = None;
        let mut side = None;
        let mut visible = None;
        let mut width = None;
        let mut scene = None;
        let mut inspector = None;
        for line in text.lines() {
            let (key, value) = line.split_once('=')?;
            match key {
                "version" if version.is_none() => version = Some(value),
                "side" if side.is_none() => {
                    side = Some(match value {
                        "left" => Side::Left,
                        "right" => Side::Right,
                        _ => return None,
                    })
                }
                "visible" if visible.is_none() => visible = Some(value.parse::<bool>().ok()?),
                "width" if width.is_none() => width = Some(value.parse::<i32>().ok()?),
                "scene" if scene.is_none() => scene = Some(value.parse::<bool>().ok()?),
                "inspector" if inspector.is_none() => inspector = Some(value.parse::<bool>().ok()?),
                _ => return None,
            }
        }
        let (scene_visible, inspector_visible) = match version? {
            "1" if scene.is_none() && inspector.is_none() => (true, true),
            "2" => (scene?, inspector?),
            _ => return None,
        };
        let width = width?;
        if !(PANEL..=MAX_PANEL).contains(&width) {
            return None;
        }
        Some(Self {
            side: side?,
            visible: visible?,
            width,
            scene_visible,
            inspector_visible,
        })
    }
}

pub fn layout_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("Gana").join("editor-layout.txt"))
}

pub fn load_layout(path: &Path) -> Dock {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| Dock::decode(&s))
        .unwrap_or_default()
}

pub fn save_layout(path: &Path, dock: Dock) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, dock.encode())?;
    std::fs::rename(temp, path)
}

pub fn side_at(x: i32, width: i32) -> Side {
    if x < width / 2 {
        Side::Left
    } else {
        Side::Right
    }
}

pub fn grip_at(x: i32, y: i32, geometry: Geometry) -> bool {
    geometry
        .panel_x
        .is_some_and(|left| (152..180).contains(&(x - left)) && (56..86).contains(&y))
}

pub fn divider_at(x: i32, y: i32, geometry: Geometry, height: i32) -> bool {
    let Some(left) = geometry.panel_x else {
        return false;
    };
    let edge = if geometry.viewport_x > 0 {
        left + geometry.panel_width
    } else {
        left
    };
    (x - edge).abs() <= 4 && (crate::editor::TOP..height - crate::editor::BOTTOM).contains(&y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_partition_the_window() {
        let mut dock = Dock::default();
        assert_eq!(
            dock.geometry(1000),
            Geometry {
                viewport_x: 0,
                viewport_width: 740,
                panel_x: Some(740),
                panel_width: 260
            }
        );
        dock.move_to(Side::Left);
        dock.resize(400, 1000);
        assert_eq!(
            dock.geometry(1000),
            Geometry {
                viewport_x: 400,
                viewport_width: 600,
                panel_x: Some(0),
                panel_width: 400
            }
        );
        dock.toggle();
        assert_eq!(dock.geometry(1000).viewport_width, 1000);
        assert_eq!(dock.geometry(1).viewport_width, 1);
    }

    #[test]
    fn grip_and_drop_zones_follow_the_dock() {
        let mut dock = Dock::default();
        assert!(grip_at(900, 70, dock.geometry(1000)));
        assert!(divider_at(740, 100, dock.geometry(1000), 800));
        dock.move_to(Side::Left);
        assert!(grip_at(160, 70, dock.geometry(1000)));
        assert!(divider_at(260, 100, dock.geometry(1000), 800));
        dock.toggle();
        assert!(!grip_at(160, 70, dock.geometry(1000)));
        assert_eq!(side_at(100, 1000), Side::Left);
        assert_eq!(side_at(900, 1000), Side::Right);
    }

    #[test]
    fn resizing_respects_side_and_viewport_budget() {
        let mut dock = Dock::default();
        dock.resize(600, 1000);
        assert_eq!(dock.width, 400);
        dock.move_to(Side::Left);
        dock.resize(900, 700);
        assert_eq!(dock.width, 380);
        assert_eq!(dock.geometry(500).viewport_width, 500);
        assert_eq!(dock.geometry(700).viewport_width, 320);
        assert_eq!(dock.width, 380);
    }

    #[test]
    fn panels_toggle_independently_and_restore() {
        let mut dock = Dock::default();
        dock.toggle_scene();
        assert!(!dock.scene_visible && dock.inspector_visible);
        assert_eq!(dock.inspector_offset(), -210);
        assert!(dock.geometry(1000).panel_x.is_some());
        dock.toggle_inspector();
        assert!(dock.geometry(1000).panel_x.is_none());
        let mut restored = dock;
        restored.toggle();
        assert!(restored.scene_visible && restored.inspector_visible);
        dock.toggle_scene();
        assert!(dock.scene_visible && !dock.inspector_visible);
        assert_eq!(dock.inspector_offset(), 0);
        assert_eq!(Dock::decode(&dock.encode()), Some(dock));
        let old = Dock::decode("version=1\nside=left\nvisible=true\nwidth=300").unwrap();
        assert!(old.scene_visible && old.inspector_visible);
    }

    #[test]
    fn layout_round_trips_and_rejects_invalid_settings() {
        let dock = Dock {
            side: Side::Left,
            visible: false,
            width: 410,
            scene_visible: false,
            inspector_visible: true,
        };
        assert_eq!(Dock::decode(&dock.encode()), Some(dock));
        assert_eq!(
            Dock::decode("version=2\nside=left\nvisible=true\nwidth=410"),
            None
        );
        assert_eq!(
            Dock::decode("version=1\nside=left\nvisible=true\nwidth=9999"),
            None
        );
        assert_eq!(Dock::decode("version=1\nside=left\nvisible=true"), None);
    }
}
