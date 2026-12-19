use crate::editor::PANEL;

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
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            side: Side::Right,
            visible: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub viewport_x: i32,
    pub viewport_width: i32,
    pub panel_x: Option<i32>,
}

impl Dock {
    pub fn geometry(self, width: i32) -> Geometry {
        let width = width.max(1);
        let panel_width = PANEL.min(width.saturating_sub(1));
        if !self.visible || panel_width == 0 {
            return Geometry {
                viewport_x: 0,
                viewport_width: width,
                panel_x: None,
            };
        }
        match self.side {
            Side::Left => Geometry {
                viewport_x: panel_width,
                viewport_width: width - panel_width,
                panel_x: Some(0),
            },
            Side::Right => Geometry {
                viewport_x: 0,
                viewport_width: width - panel_width,
                panel_x: Some(width - panel_width),
            },
        }
    }

    pub fn move_to(&mut self, side: Side) {
        self.side = side;
        self.visible = true;
    }

    pub fn toggle(&mut self) {
        self.visible = !self.visible;
    }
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
                panel_x: Some(740)
            }
        );
        dock.move_to(Side::Left);
        assert_eq!(
            dock.geometry(1000),
            Geometry {
                viewport_x: 260,
                viewport_width: 740,
                panel_x: Some(0)
            }
        );
        dock.toggle();
        assert_eq!(
            dock.geometry(1000),
            Geometry {
                viewport_x: 0,
                viewport_width: 1000,
                panel_x: None
            }
        );
        dock.move_to(Side::Right);
        assert!(dock.visible);
        assert_eq!(dock.geometry(1).viewport_width, 1);
    }

    #[test]
    fn grip_and_drop_zones_follow_the_dock() {
        let mut dock = Dock::default();
        assert!(grip_at(900, 70, dock.geometry(1000)));
        assert!(!grip_at(100, 70, dock.geometry(1000)));
        dock.move_to(Side::Left);
        assert!(grip_at(160, 70, dock.geometry(1000)));
        dock.toggle();
        assert!(!grip_at(160, 70, dock.geometry(1000)));
        assert_eq!(side_at(100, 1000), Side::Left);
        assert_eq!(side_at(900, 1000), Side::Right);
    }
}
