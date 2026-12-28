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
    pub bottom_height: i32,
    pub inspector_bottom: bool,
    pub scene_height: i32,
    pub side: Side,
    pub visible: bool,
    pub width: i32,
    pub scene_visible: bool,
    pub inspector_visible: bool,
    pub inspector_side: Option<Side>,
    pub floating: Option<(i32, i32)>,
    pub detached: bool,
    pub native_bounds: Option<(i32, i32, i32, i32)>,
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            bottom_height: 0,
            inspector_bottom: false,
            scene_height: 210,
            side: Side::Right,
            visible: true,
            width: PANEL,
            scene_visible: true,
            inspector_visible: true,
            inspector_side: None,
            floating: None,
            detached: false,
            native_bounds: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub bottom_height: i32,
    pub viewport_x: i32,
    pub viewport_width: i32,
    pub panel_x: Option<i32>,
    pub panel_width: i32,
    pub inspector_x: Option<i32>,
    pub inspector_offset: i32,
    pub floating: Option<FloatRect>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl FloatRect {
    pub fn contains(self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }
}

impl Dock {
    pub fn browser_width(self, width: i32) -> i32 {
        if self.inspector_bottom && self.visible && self.inspector_visible {
            (width - self.width.clamp(PANEL, MAX_PANEL)).max(1)
        } else {
            width
        }
    }

    pub fn dock_bottom(&mut self) {
        self.detached = false;
        self.floating = None;
        self.inspector_bottom = true;
        self.visible = true;
        self.inspector_visible = true;
        self.bottom_height = self.bottom_height.max(320);
    }

    pub fn standard() -> Self {
        Self::default()
    }

    pub fn scene_rows(self, geometry: Geometry, height: i32) -> usize {
        let shared = geometry.panel_x.is_some()
            && geometry.panel_x == geometry.inspector_x
            && geometry.floating.is_none()
            && self.scene_visible
            && self.inspector_visible;
        let bottom = if shared {
            312 + geometry.inspector_offset
        } else {
            height - crate::editor::BOTTOM - geometry.bottom_height
        };
        ((bottom - (88 + crate::editor::PANEL_SHIFT)).max(0) / 24) as usize
    }

    pub fn scene_split_at(self, geometry: Geometry, x: i32, y: i32) -> bool {
        self.scene_visible
            && self.inspector_visible
            && geometry.floating.is_none()
            && geometry.panel_x.is_some()
            && geometry.panel_x == geometry.inspector_x
            && geometry
                .panel_x
                .is_some_and(|left| (left..left + geometry.panel_width).contains(&x))
            && (309 + geometry.inspector_offset..=315 + geometry.inspector_offset).contains(&y)
    }

    pub fn bottom_pixels(self, height: i32) -> i32 {
        self.bottom_height.clamp(
            0,
            (height - crate::editor::TOP - crate::editor::BOTTOM - 180).max(0),
        )
    }

    pub fn viewport_height(self, height: i32) -> i32 {
        (height - crate::editor::TOP - crate::editor::BOTTOM - self.bottom_pixels(height)).max(1)
    }

    pub fn geometry_in(self, width: i32, height: i32) -> Geometry {
        let bottom_height = self.bottom_pixels(height);
        if self.inspector_bottom
            && self.visible
            && self.inspector_visible
            && !self.detached
            && bottom_height >= 74
        {
            let mut background = self;
            background.inspector_visible = false;
            let mut g = background.geometry(width);
            let panel_width = if g.panel_x.is_some() {
                g.panel_width
            } else {
                self.width.clamp(PANEL, MAX_PANEL).min(width.max(1))
            };
            let rect = FloatRect {
                x: width - panel_width,
                y: height - crate::editor::BOTTOM - bottom_height,
                width: panel_width,
                height: bottom_height,
            };
            g.bottom_height = bottom_height;
            g.panel_width = panel_width;
            g.inspector_x = Some(rect.x);
            g.inspector_offset = rect.y - 264;
            g.floating = Some(rect);
            return g;
        }
        let height = height - bottom_height;
        if self.detached {
            let mut background = self;
            background.inspector_visible = false;
            let mut geometry = background.geometry(width);
            geometry.bottom_height = bottom_height;
            return geometry;
        }
        let Some((x, y)) = self
            .floating
            .filter(|_| self.visible && self.inspector_visible)
        else {
            let mut geometry = self.geometry(width);
            geometry.bottom_height = bottom_height;
            return geometry;
        };
        let mut background = self;
        background.inspector_visible = false;
        let mut g = background.geometry(width);
        let fw = if g.panel_x.is_some() {
            g.panel_width
        } else {
            self.width.clamp(PANEL, MAX_PANEL).min(width.max(1))
        };
        let fh = 330.min((height - crate::editor::TOP - crate::editor::BOTTOM).max(1));
        let fx = x.clamp(0, (width - fw).max(0));
        let fy = y.clamp(
            crate::editor::TOP.min((height - fh).max(0)),
            (height - crate::editor::BOTTOM - fh).max(crate::editor::TOP),
        );
        let rect = FloatRect {
            x: fx,
            y: fy,
            width: fw,
            height: fh,
        };
        g.panel_width = fw;
        g.inspector_x = Some(fx);
        g.inspector_offset = fy - 264;
        g.floating = Some(rect);
        g.bottom_height = bottom_height;
        g
    }

    pub fn detach_inspector(&mut self) {
        self.inspector_bottom = false;
        self.detached = true;
        self.floating = None;
        self.visible = true;
        self.inspector_visible = true;
    }

    pub fn float_inspector(&mut self) {
        self.inspector_bottom = false;
        self.detached = false;
        self.floating.get_or_insert((300, 90));
        self.visible = true;
        self.inspector_visible = true;
    }

    pub fn move_float(&mut self, x: i32, y: i32, width: i32, height: i32) {
        self.floating = Some((x, y));
        if let Some(r) = self.geometry_in(width, height).floating {
            self.floating = Some((r.x, r.y));
        }
    }

    pub fn geometry(self, width: i32) -> Geometry {
        let width = width.max(1);
        let empty = Geometry {
            bottom_height: 0,
            viewport_x: 0,
            viewport_width: width,
            panel_x: None,
            panel_width: 0,
            inspector_x: None,
            inspector_offset: 0,
            floating: None,
        };
        if !self.visible || (!self.scene_visible && !self.inspector_visible) {
            return empty;
        }
        let split = self.scene_visible
            && self.inspector_visible
            && self.inspector_side.is_some_and(|side| side != self.side)
            && width >= MIN_VIEWPORT + 2 * PANEL;
        let count = if split { 2 } else { 1 };
        let panel_width = self
            .width
            .clamp(PANEL, MAX_PANEL)
            .min((width - MIN_VIEWPORT).max(0) / count);
        if panel_width < PANEL {
            return empty;
        }
        let inspector_side = self.inspector_side.unwrap_or(self.side);
        let primary_side = if self.scene_visible {
            self.side
        } else {
            inspector_side
        };
        let position = |side| match side {
            Side::Left => 0,
            Side::Right => width - panel_width,
        };
        let left = if primary_side == Side::Left || split {
            panel_width
        } else {
            0
        };
        let panel_x = position(primary_side);
        Geometry {
            bottom_height: 0,
            viewport_x: left,
            viewport_width: width - count * panel_width,
            panel_x: Some(panel_x),
            panel_width,
            inspector_x: self.inspector_visible.then_some(if split {
                position(inspector_side)
            } else {
                panel_x
            }),
            floating: None,
            inspector_offset: if split || !self.scene_visible {
                -210
            } else {
                self.scene_height.clamp(120, 500) - 210
            },
        }
    }

    pub fn dock_inspector(&mut self, side: Side) {
        self.inspector_bottom = false;
        self.detached = false;
        self.floating = None;
        self.inspector_side = (side != self.side).then_some(side);
        self.inspector_visible = true;
        self.visible = true;
    }

    pub fn join_inspector(&mut self) {
        self.inspector_bottom = false;
        self.detached = false;
        self.floating = None;
        self.inspector_side = None;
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
        if self.inspector_side == Some(side) && self.side != side {
            self.inspector_side = Some(self.side);
        }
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

    pub fn resize(&mut self, pointer_x: i32, window_width: i32, side: Side) {
        let requested = match side {
            Side::Left => pointer_x,
            Side::Right => window_width.saturating_sub(pointer_x),
        };
        let count = if !self.detached
            && self.scene_visible
            && self.inspector_visible
            && self.inspector_side.is_some_and(|s| s != self.side)
            && window_width >= MIN_VIEWPORT + 2 * PANEL
        {
            2
        } else {
            1
        };
        let max = ((window_width - MIN_VIEWPORT) / count).clamp(PANEL, MAX_PANEL);
        self.width = requested.clamp(PANEL, max);
    }

    pub fn encode(self) -> String {
        let side = match self.side {
            Side::Left => "left",
            Side::Right => "right",
        };
        format!(
            "version=8\nside={side}\nvisible={}\nwidth={}\nscene={}\ninspector={}\ninspector_side={}\nfloat={}\ndetached={}\nbounds={}\nbottom_height={}\nscene_height={}\ninspector_bottom={}\n",
            self.visible, self.width, self.scene_visible, self.inspector_visible,
            match self.inspector_side { None => "shared", Some(Side::Left) => "left", Some(Side::Right) => "right" },
            self.floating.map_or_else(|| "none".to_string(), |(x,y)| format!("{x},{y}")), self.detached,
            self.native_bounds.map_or_else(|| "none".to_string(), |(x,y,w,h)| format!("{x},{y},{w},{h}")), self.bottom_height, self.scene_height, self.inspector_bottom
        )
    }

    pub fn decode(text: &str) -> Option<Self> {
        let mut version = None;
        let mut side = None;
        let mut visible = None;
        let mut width = None;
        let mut scene = None;
        let mut inspector = None;
        let mut inspector_side = None;
        let mut floating = None;
        let mut detached = None;
        let mut bounds = None;
        let mut bottom_height = None;
        let mut scene_height = None;
        let mut inspector_bottom = None;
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
                "inspector_bottom" if inspector_bottom.is_none() => {
                    inspector_bottom = Some(value.parse::<bool>().ok()?)
                }
                "bottom_height" if bottom_height.is_none() => {
                    bottom_height = Some(value.parse::<i32>().ok()?)
                }
                "scene_height" if scene_height.is_none() => {
                    scene_height = Some(value.parse::<i32>().ok()?)
                }
                "bounds" if bounds.is_none() => {
                    bounds = Some(if value == "none" {
                        None
                    } else {
                        let values: Vec<i32> = value
                            .split(',')
                            .map(str::parse)
                            .collect::<Result<_, _>>()
                            .ok()?;
                        let [x, y, w, h] = values.as_slice() else {
                            return None;
                        };
                        if !(-100000..=100000).contains(x)
                            || !(-100000..=100000).contains(y)
                            || !(290..=500).contains(w)
                            || !(370..=2000).contains(h)
                        {
                            return None;
                        }
                        Some((*x, *y, *w, *h))
                    });
                }
                "detached" if detached.is_none() => detached = Some(value.parse::<bool>().ok()?),
                "float" if floating.is_none() => {
                    floating = Some(if value == "none" {
                        None
                    } else {
                        let (x, y) = value.split_once(',')?;
                        let (x, y) = (x.parse::<i32>().ok()?, y.parse::<i32>().ok()?);
                        if !(0..=100000).contains(&x) || !(0..=100000).contains(&y) {
                            return None;
                        }
                        Some((x, y))
                    });
                }
                "inspector_side" if inspector_side.is_none() => {
                    inspector_side = Some(match value {
                        "shared" => None,
                        "left" => Some(Side::Left),
                        "right" => Some(Side::Right),
                        _ => return None,
                    })
                }
                _ => return None,
            }
        }
        let (scene_visible, inspector_visible) = match version? {
            "1" if scene.is_none()
                && inspector.is_none()
                && inspector_side.is_none()
                && floating.is_none() =>
            {
                (true, true)
            }
            "2" if inspector_side.is_none() && floating.is_none() => (scene?, inspector?),
            "3" if floating.is_none() => (scene?, inspector?),
            "4" if detached.is_none() => (scene?, inspector?),
            "5" | "6" | "7" | "8" => (scene?, inspector?),
            _ => return None,
        };
        let width = width?;
        let (bottom_height, scene_height) = if matches!(version?, "6" | "7" | "8") {
            let (b, s) = (bottom_height?, scene_height?);
            if !(0..=500).contains(&b) || !(120..=500).contains(&s) {
                return None;
            }
            (b, s)
        } else {
            (180, 210)
        };
        if !(PANEL..=MAX_PANEL).contains(&width) {
            return None;
        }
        Some(Self {
            bottom_height,
            inspector_bottom: if matches!(version?, "7" | "8") {
                inspector_bottom?
            } else {
                false
            },
            scene_height,
            side: side?,
            visible: visible?,
            width,
            scene_visible,
            inspector_visible,
            native_bounds: if matches!(version?, "5" | "6" | "7" | "8") {
                bounds?
            } else {
                None
            },
            detached: if matches!(version?, "5" | "6" | "7" | "8") {
                detached?
            } else {
                false
            },
            floating: if matches!(version?, "4" | "5" | "6" | "7" | "8") {
                floating?
            } else {
                None
            },
            inspector_side: if matches!(version?, "3" | "4" | "5" | "6" | "7" | "8") {
                inspector_side?
            } else {
                None
            },
        })
    }
}

pub fn layout_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("Gana").join("editor-layout-v5.txt"))
}

pub fn load_layout(path: &Path) -> Dock {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| Dock::decode(&s))
        .or_else(|| {
            if path
                .file_name()
                .is_some_and(|name| name == "editor-layout-v5.txt")
            {
                let old = path.with_file_name("editor-layout-v4.txt");
                let mut dock = Dock::decode(&std::fs::read_to_string(old).ok()?)?;
                if dock.bottom_height == 204 && !dock.inspector_bottom {
                    dock.bottom_height = 0;
                }
                Some(dock)
            } else {
                None
            }
        })
        .map(|mut dock| {
            // Older layouts placed the hierarchy on the left and Details on the
            // opposite side. Start those layouts in the shared right sidebar.
            if !std::fs::read_to_string(path).is_ok_and(|s| s.lines().next() == Some("version=8")) {
                dock.side = Side::Right;
                dock.visible = true;
                dock.scene_visible = true;
                dock.inspector_visible = true;
                dock.join_inspector();
                dock.bottom_height = 0;
            }
            dock
        })
        .unwrap_or_else(Dock::standard)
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
    geometry.panel_x.is_some_and(|left| {
        (152..180).contains(&(x - left))
            && (56 + crate::editor::PANEL_SHIFT..86 + crate::editor::PANEL_SHIFT).contains(&y)
    })
}

pub fn divider_side_at(x: i32, y: i32, geometry: Geometry, height: i32) -> Option<Side> {
    if !(crate::editor::TOP..height - crate::editor::BOTTOM).contains(&y)
        || geometry.panel_x.is_none()
    {
        return None;
    }
    if geometry.viewport_x > 0 && (x - geometry.viewport_x).abs() <= 4 {
        return Some(Side::Left);
    }
    let right_edge = geometry.viewport_x + geometry.viewport_width;
    let has_right = geometry.panel_x.is_some_and(|p| p >= right_edge)
        || (geometry.floating.is_none() && geometry.inspector_x.is_some_and(|p| p >= right_edge));
    if has_right && (x - right_edge).abs() <= 4 {
        return Some(Side::Right);
    }
    None
}

pub fn divider_at(x: i32, y: i32, geometry: Geometry, height: i32) -> bool {
    divider_side_at(x, y, geometry, height).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_layout_keeps_scene_and_details_together_on_right() {
        let dock = Dock::standard();
        let geometry = dock.geometry_in(1200, 800);
        assert_eq!(dock.side, Side::Right);
        assert_eq!(geometry.panel_x, Some(1200 - geometry.panel_width));
        assert_eq!(geometry.inspector_x, geometry.panel_x);
        assert_eq!(geometry.bottom_height, 0);
        assert!(dock.scene_rows(geometry, 800) >= 7);
        assert_eq!(Dock::decode(&dock.encode()), Some(dock));
    }

    #[test]
    fn bottom_inspector_reserves_space_and_round_trips() {
        let mut dock = Dock::standard();
        dock.bottom_height = 204;
        let original = dock.geometry_in(1200, 800);
        assert_eq!(original.bottom_height, 204);
        assert_eq!(dock.viewport_height(800), 468);
        dock.dock_bottom();
        let geometry = dock.geometry_in(1200, 800);
        let rect = geometry.floating.unwrap();
        assert_eq!(rect.y, 800 - crate::editor::BOTTOM - 320);
        assert_eq!(rect.x, dock.browser_width(1200));
        assert_eq!(Dock::decode(&dock.encode()), Some(dock));
        dock.float_inspector();
        assert!(!dock.inspector_bottom);
        dock.dock_inspector(Side::Left);
        assert!(!dock.inspector_bottom);
    }

    #[test]
    fn shared_scene_split_resizes_without_consuming_viewport() {
        let dock = Dock {
            bottom_height: 180,
            scene_height: 300,
            ..Default::default()
        };
        let geometry = dock.geometry_in(1000, 800);
        assert!(dock.scene_split_at(geometry, 850, 402));
        assert_eq!(geometry.inspector_offset, 90);
        assert_eq!(dock.viewport_height(800), 492);
        assert!(dock.scene_rows(geometry, 800) > 7);
    }

    #[test]
    fn layouts_partition_the_window() {
        let mut dock = Dock::default();
        assert_eq!(
            dock.geometry(1000),
            Geometry {
                bottom_height: 0,
                viewport_x: 0,
                viewport_width: 740,
                panel_x: Some(740),
                panel_width: 260,
                inspector_x: Some(740),
                inspector_offset: 0,
                floating: None
            }
        );
        dock.move_to(Side::Left);
        dock.resize(400, 1000, Side::Left);
        assert_eq!(
            dock.geometry(1000),
            Geometry {
                bottom_height: 0,
                viewport_x: 400,
                viewport_width: 600,
                panel_x: Some(0),
                panel_width: 400,
                inspector_x: Some(0),
                inspector_offset: 0,
                floating: None
            }
        );
        dock.toggle();
        assert_eq!(dock.geometry(1000).viewport_width, 1000);
        assert_eq!(dock.geometry(1).viewport_width, 1);
    }

    #[test]
    fn grip_and_drop_zones_follow_the_dock() {
        let mut dock = Dock::default();
        assert!(grip_at(900, 118, dock.geometry(1000)));
        assert!(divider_at(740, 100, dock.geometry(1000), 800));
        dock.move_to(Side::Left);
        assert!(grip_at(160, 118, dock.geometry(1000)));
        assert!(divider_at(260, 100, dock.geometry(1000), 800));
        dock.toggle();
        assert!(!grip_at(160, 118, dock.geometry(1000)));
        assert_eq!(side_at(100, 1000), Side::Left);
        assert_eq!(side_at(900, 1000), Side::Right);
    }

    #[test]
    fn resizing_respects_side_and_viewport_budget() {
        let mut dock = Dock::default();
        dock.resize(600, 1000, Side::Right);
        assert_eq!(dock.width, 400);
        dock.move_to(Side::Left);
        dock.resize(900, 700, Side::Left);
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
        assert_eq!(dock.geometry(1000).inspector_offset, -210);
        assert!(dock.geometry(1000).panel_x.is_some());
        dock.toggle_inspector();
        assert!(dock.geometry(1000).panel_x.is_none());
        let mut restored = dock;
        restored.toggle();
        assert!(restored.scene_visible && restored.inspector_visible);
        dock.toggle_scene();
        assert!(dock.scene_visible && !dock.inspector_visible);
        assert_eq!(dock.geometry(1000).inspector_offset, 0);
        assert_eq!(Dock::decode(&dock.encode()), Some(dock));
        let old = Dock::decode("version=1\nside=left\nvisible=true\nwidth=300").unwrap();
        assert!(old.scene_visible && old.inspector_visible);
    }

    #[test]
    fn separate_docks_keep_viewport_and_dividers_consistent() {
        let mut dock = Dock::default();
        dock.dock_inspector(Side::Left);
        let g = dock.geometry(1200);
        assert_eq!(
            (g.viewport_x, g.viewport_width, g.panel_x, g.inspector_x),
            (260, 680, Some(940), Some(0))
        );
        assert_eq!(g.inspector_offset, -210);
        assert_eq!(divider_side_at(260, 100, g, 800), Some(Side::Left));
        assert_eq!(divider_side_at(940, 100, g, 800), Some(Side::Right));
        dock.resize(340, 1200, Side::Left);
        assert_eq!(dock.width, 340);
        assert_eq!(dock.geometry(700).inspector_offset, 0);
        dock.move_to(Side::Left);
        assert_eq!(dock.inspector_side, Some(Side::Right));
        dock.join_inspector();
        assert_eq!(dock.geometry(1200).inspector_offset, 0);
    }

    #[test]
    fn detached_inspector_leaves_main_layout_and_can_redock() {
        let mut dock = Dock::default();
        dock.detach_inspector();
        assert!(dock.detached);
        let g = dock.geometry_in(1200, 780);
        assert!(g.inspector_x.is_none());
        assert_eq!(g.viewport_width, 940);
        assert_eq!(Dock::decode(&dock.encode()), Some(dock));
        dock.join_inspector();
        assert!(!dock.detached);
        assert!(dock.geometry_in(1200, 780).inspector_x.is_some());
    }

    #[test]
    fn floating_inspector_preserves_viewport_and_clamps_position() {
        let mut dock = Dock::default();
        dock.float_inspector();
        let g = dock.geometry_in(1200, 780);
        assert_eq!(g.viewport_width, 940);
        let r = g.floating.unwrap();
        assert!(r.contains(310, 100));
        dock.move_float(9999, 9999, 1200, 780);
        let r = dock.geometry_in(1200, 780).floating.unwrap();
        assert_eq!((r.x, r.y), (940, 422));
        assert_eq!(Dock::decode(&dock.encode()), Some(dock));
        dock.dock_inspector(Side::Left);
        assert!(dock.geometry_in(1200, 780).floating.is_none());
    }

    #[test]
    fn layout_round_trips_and_rejects_invalid_settings() {
        let dock = Dock {
            bottom_height: 180,
            inspector_bottom: false,
            scene_height: 210,
            side: Side::Left,
            visible: false,
            width: 410,
            scene_visible: false,
            inspector_visible: true,
            inspector_side: Some(Side::Right),
            floating: Some((300, 90)),
            detached: false,
            native_bounds: Some((-20, 80, 320, 400)),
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
