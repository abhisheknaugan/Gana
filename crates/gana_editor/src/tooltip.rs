use crate::editor::{Command, Editor, BOTTOM, TOP};

pub struct Tool {
    pub x: i32,
    pub width: i32,
    pub label: &'static str,
    pub hint: &'static str,
    pub command: Option<Command>,
}

pub const CONTENT_TOOL: usize = 9;
pub const TOOLS: [Tool; 10] = [
    Tool {
        x: 10,
        width: 30,
        label: "New",
        hint: "New scene  --  Ctrl+N",
        command: Some(Command::New),
    },
    Tool {
        x: 42,
        width: 30,
        label: "Open",
        hint: "Open scene  --  Ctrl+O",
        command: Some(Command::Open),
    },
    Tool {
        x: 74,
        width: 30,
        label: "Save",
        hint: "Save scene  --  Ctrl+S",
        command: Some(Command::Save),
    },
    Tool {
        x: 122,
        width: 66,
        label: "Move",
        hint: "Move selection  --  1",
        command: Some(Command::Move),
    },
    Tool {
        x: 190,
        width: 76,
        label: "Rotate",
        hint: "Rotate selection  --  2",
        command: Some(Command::Rotate),
    },
    Tool {
        x: 268,
        width: 66,
        label: "Scale",
        hint: "Scale selection  --  3",
        command: Some(Command::Scale),
    },
    Tool {
        x: 336,
        width: 64,
        label: "Snap",
        hint: "Toggle snapping  --  G",
        command: Some(Command::ToggleSnap),
    },
    Tool {
        x: 416,
        width: 76,
        label: "Search",
        hint: "Find a command  --  Ctrl+P",
        command: None,
    },
    Tool {
        x: 504,
        width: 64,
        label: "Play",
        hint: "Play the scene on terrain",
        command: Some(Command::PlayScene),
    },
    Tool {
        x: 580,
        width: 82,
        label: "Content",
        hint: "Show or hide project content",
        command: None,
    },
];

pub fn hit(x: i32, y: i32) -> Option<usize> {
    if !(58..89).contains(&y) {
        return None;
    }
    TOOLS
        .iter()
        .position(|tool| (tool.x..tool.x + tool.width).contains(&x))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Hint {
    pub x: i32,
    pub y: i32,
    pub text: &'static str,
}

pub fn target_at(x: i32, y: i32, w: i32, h: i32, editor: &Editor) -> Option<Hint> {
    if editor.palette.is_some() || editor.drag.is_some() || editor.right_drag.is_some() {
        return None;
    }
    if let Some(index) = hit(x, y) {
        let tool = &TOOLS[index];
        return Some(Hint {
            x: tool.x,
            y: 58,
            text: if editor.play.is_some() && tool.command == Some(Command::PlayScene) {
                "Stop play"
            } else {
                tool.hint
            },
        });
    }
    let geometry = editor.dock.geometry_in(w, h);
    if let Some(crate::details::Hit::Row(row)) = crate::details::hit(editor, geometry, h, x, y) {
        let text = match row {
            crate::details::Row::Property(_, _, field) if crate::details::numeric(field) => {
                Some("Drag to adjust, Shift for fine steps, click to type")
            }
            crate::details::Row::Action(_, crate::details::Action::ChooseColor) => {
                Some("Open the color picker")
            }
            _ => None,
        };
        if let Some(text) = text {
            return Some(Hint { x, y, text });
        }
    }
    if editor.workspace == crate::editor_chrome::Workspace::Terrain
        && crate::terrain_toolbar::visible(editor)
    {
        let panel = crate::editor_chrome::positioned_panel(
            editor,
            geometry.viewport_x,
            geometry.viewport_width,
            h,
        );
        if panel.contains(x, y) {
            let items = crate::terrain_toolbar::layout(
                panel.x,
                panel.width,
                editor.terrain_brush.is_some(),
                editor.terrain_paint.is_some(),
            );
            let local_y = y - panel.y - 44 + crate::editor::TOP + 64;
            if let Some(item) = crate::terrain_toolbar::hit(&items, x, local_y) {
                return Some(Hint {
                    x: item.x,
                    y: item.y + panel.y + 44 - (crate::editor::TOP + 64),
                    text: item.hint,
                });
            }
        }
    }
    if !geometry.floating.is_some_and(|r| r.contains(x, y))
        && crate::dock::divider_at(x, y, geometry, h)
    {
        return Some(Hint {
            x: x - 12,
            y,
            text: "Drag to resize the panel dock",
        });
    }
    let primary = geometry.panel_x.or(geometry.inspector_x)?;
    let split = geometry.floating.is_some() || geometry.inspector_x.is_some_and(|ix| ix != primary);
    let on_inspector = geometry.floating.is_some_and(|r| r.contains(x, y))
        || (geometry.floating.is_none()
            && split
            && geometry
                .inspector_x
                .is_some_and(|ix| (ix..ix + geometry.panel_width).contains(&x)));
    if geometry.floating.is_some() && !on_inspector && geometry.panel_x.is_none() {
        return None;
    }
    let left = if on_inspector {
        geometry.inspector_x?
    } else {
        primary
    };
    let actual_y = y;
    let y = if geometry.floating.is_none() {
        y - crate::editor::PANEL_SHIFT
            - if on_inspector || (editor.dock.inspector_visible && !editor.dock.scene_visible) {
                geometry.inspector_offset
            } else {
                0
            }
    } else if on_inspector {
        y - geometry.inspector_offset
    } else {
        y - crate::editor::PANEL_SHIFT
    };
    let local = x - left;
    if !(0..geometry.panel_width).contains(&local) || actual_y < TOP || actual_y >= h - BOTTOM {
        return None;
    }
    let hint = |top, text| {
        Some(Hint {
            x: left + 12,
            y: top + actual_y - y,
            text,
        })
    };
    if editor.dock.scene_visible && (56..86).contains(&y) {
        if local >= geometry.panel_width - 20 {
            return hint(56, "Hide the scene panel");
        }
        return match local {
            0..=72 => hint(56, "Scene  --  Show scene objects"),
            152..=179 => hint(56, "Drag to move the panel dock"),
            _ => None,
        };
    }
    if editor.dock.scene_visible && (88..256).contains(&y) {
        let row = ((y - 88) / 24) as usize;
        if row >= 7 || !(8..252).contains(&local) {
            return None;
        }
        let index = if editor.asset_view {
            editor.asset_scroll
        } else {
            editor.list_scroll
        } + row;
        return if editor.asset_view && index < editor.scene.assets.len() {
            hint(88 + row as i32 * 24, "Place this mesh in the scene")
        } else if !editor.asset_view && index < editor.scene.objects.len() {
            hint(
                88 + row as i32 * 24,
                if editor.parenting.is_some() {
                    "Choose this object as parent"
                } else {
                    "Select this scene object"
                },
            )
        } else {
            None
        };
    }
    if geometry.inspector_x.is_none() || (split && !on_inspector) {
        return None;
    }
    if (266..300).contains(&y) {
        if geometry.floating.is_some() && on_inspector && (12..110).contains(&local) {
            return hint(266, "Drag to move the floating inspector");
        }
        if geometry.floating.is_some() && on_inspector && (12..110).contains(&local) {
            return hint(266, "Drag to move the floating inspector");
        }
        if local >= geometry.panel_width - 20 {
            return hint(266, "Hide the inspector");
        }
        return if editor.lighting_view {
            match local {
                0..=185 => hint(266, "Back to the inspector"),
                190..=239
                    if editor.spot_light_index.is_some()
                        || editor
                            .point_light_index
                            .is_some_and(|i| i < editor.scene.point_lights.len()) =>
                {
                    hint(266, "Return to scene lighting")
                }
                190..=239 => hint(266, "Reset scene lighting"),
                _ => None,
            }
        } else {
            match local {
                0..=112 => hint(266, "Inspect object properties"),
                114..=185 => hint(266, "Edit the object material"),
                190..=239 if editor.material_view => hint(266, "Reset the material override"),
                190..=239 => hint(266, "Edit scene lighting"),
                _ => None,
            }
        };
    }
    let field_index = |start: i32, count: i32| {
        let dy = y - start;
        (dy >= 0 && dy / 34 < count && dy % 34 < 26).then_some((dy / 34) as usize)
    };
    if editor.lighting_view {
        if editor
            .spot_light_index
            .is_some_and(|i| i < editor.scene.spot_lights.len())
        {
            if (136..geometry.panel_width - 12).contains(&local) {
                let names: &[&str] = if editor.spot_cone_page {
                    &[
                        "Direction X",
                        "Direction Y",
                        "Direction Z",
                        "Inner half angle in degrees",
                        "Outer half angle in degrees",
                    ]
                } else {
                    &[
                        "Position X",
                        "Position Y",
                        "Position Z",
                        "Red light channel",
                        "Green light channel",
                        "Blue light channel",
                        "Light intensity",
                        "Light radius",
                    ]
                };
                if let Some(i) = field_index(326, names.len() as i32) {
                    return hint(326 + i as i32 * 34, names[i]);
                }
            }
            if editor.spot_cone_page && (510..536).contains(&y) {
                return hint(510, "Aim the spot at the selected object");
            }
            if (590..607).contains(&y) {
                return hint(590, "Switch between cone and light settings");
            }
            if (609..635).contains(&y) {
                return match local {
                    12..=83 => hint(609, "Edit the next spot light"),
                    90..=161 => hint(609, "Add a spot light"),
                    168..=239 => hint(609, "Remove this spot light"),
                    _ => None,
                };
            }
            return None;
        }
        if (647..673).contains(&y) && local >= 136 {
            return hint(647, "Add or edit spot lights");
        }
        if editor
            .point_light_index
            .is_some_and(|i| i < editor.scene.point_lights.len())
        {
            if (136..geometry.panel_width - 12).contains(&local) {
                if let Some(i) = field_index(326, 8) {
                    return hint(
                        326 + i as i32 * 34,
                        [
                            "Position X",
                            "Position Y",
                            "Position Z",
                            "Red light channel",
                            "Green light channel",
                            "Blue light channel",
                            "Light intensity",
                            "Light radius",
                        ][i],
                    );
                }
            }
            if (609..635).contains(&y) {
                return match local {
                    12..=83 => hint(609, "Edit the next point light"),
                    90..=161 => hint(609, "Add a point light"),
                    168..=239 => hint(609, "Remove this point light"),
                    _ => None,
                };
            }
            return None;
        }
        if (611..637).contains(&y) && local >= 136 {
            return hint(611, "Add or edit point lights");
        }
        if (136..geometry.panel_width - 12).contains(&local) {
            if let Some(i) = field_index(326, 5) {
                return hint(
                    326 + i as i32 * 34,
                    [
                        "Light direction toward X",
                        "Light direction toward Y",
                        "Light direction toward Z",
                        "Directional light intensity",
                        "Ambient brightness",
                    ][i],
                );
            }
            if (506..532).contains(&y) {
                return hint(506, "Toggle directional shadows");
            }
            if (543..569).contains(&y) && local < 247 && (local - 136) % 37 < 36 {
                return hint(543, "Set shadow map quality");
            }
        }
    } else if editor
        .selected
        .and_then(|i| editor.scene.objects.get(i))
        .is_some()
    {
        if editor.material_view {
            if (136..geometry.panel_width - 12).contains(&local) {
                if let Some(i) = field_index(326, 6) {
                    return hint(
                        326 + i as i32 * 34,
                        [
                            "Red base color",
                            "Green base color",
                            "Blue base color",
                            "Material opacity",
                            "Surface roughness",
                            "Metallic amount",
                        ][i],
                    );
                }
            }
        } else if (12..geometry.panel_width - 12).contains(&local) && (310..336).contains(&y) {
            return hint(310, "Edit the object name");
        } else if !editor.material_view {
            for (top, text) in [
                (366, "Local position in scene units"),
                (425, "Local rotation in degrees"),
                (484, "Local scale factor"),
            ] {
                if (top..top + 26).contains(&y)
                    && (12..geometry.panel_width - 12).contains(&local)
                    && (local - 12) % ((geometry.panel_width - 36) / 3 + 6)
                        < (geometry.panel_width - 36) / 3
                {
                    return hint(top, text);
                }
            }
        }
    }
    None
}

#[derive(Default)]
pub struct Hover {
    target: Option<Hint>,
    pub visible: bool,
}

impl Hover {
    pub fn update(&mut self, target: Option<Hint>) -> bool {
        if target == self.target {
            return false;
        }
        self.target = target;
        self.visible = false;
        true
    }

    pub fn clear(&mut self) {
        self.target = None;
        self.visible = false;
    }

    pub fn reveal(&mut self, target: Option<Hint>) {
        self.visible = self.target.is_some() && self.target == target;
    }

    pub fn current(&self) -> Option<Hint> {
        self.target.filter(|_| self.visible)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_hit_testing_respects_gaps_and_edges() {
        for (index, tool) in TOOLS.iter().enumerate() {
            assert_eq!(hit(tool.x, 58), Some(index));
            assert_eq!(hit(tool.x + tool.width - 1, 88), Some(index));
            assert_eq!(hit(tool.x + tool.width, 70), None);
            assert_eq!(hit(tool.x, 89), None);
        }
    }

    #[test]
    fn hover_reveals_only_the_current_tool() {
        let editor = Editor::default();
        let target = |x| target_at(x, 70, 1000, 700, &editor);
        let mut hover = Hover::default();
        assert!(hover.update(target(12)));
        assert!(hover.current().is_none());
        hover.reveal(target(12));
        assert_eq!(hover.current().unwrap().text, TOOLS[0].hint);
        assert!(!hover.update(target(20)));
        let open = TOOLS[1].x + 2;
        assert!(hover.update(target(open)));
        hover.reveal(target(12));
        assert!(hover.current().is_none());
        hover.reveal(target(open));
        assert_eq!(hover.current().unwrap().text, TOOLS[1].hint);
        hover.clear();
        assert!(hover.current().is_none());
    }

    #[test]
    fn panel_hints_follow_visible_controls() {
        let mut editor = Editor::default();
        let at = |x, y, e: &Editor| {
            target_at(740 + x, y + crate::editor::PANEL_SHIFT, 1000, 700, e).map(|h| h.text)
        };
        assert_eq!(at(90, 70, &editor), None);
        assert_eq!(at(190, 70, &editor), None);
        assert_eq!(at(20, 320, &editor), Some("Edit the object name"));
        assert_eq!(at(20, 430, &editor), Some("Local rotation in degrees"));
        assert_eq!(at(140, 340, &editor), None);
        editor.material_view = true;
        assert_eq!(at(140, 330, &editor), Some("Red base color"));
        assert_eq!(at(20, 430, &editor), None);
        editor.lighting_view = true;
        assert_eq!(at(140, 430, &editor), Some("Directional light intensity"));
        assert_eq!(at(140, 510, &editor), Some("Toggle directional shadows"));
        editor.selected = None;
        assert!(at(140, 330, &editor).is_some());
        editor.lighting_view = false;
        assert_eq!(at(20, 320, &editor), None);
        assert!(target_at(900, 680, 1000, 700, &editor).is_none());
    }
    #[test]
    fn hints_follow_independent_panel_visibility() {
        let mut editor = Editor::default();
        editor.dock.move_to(crate::dock::Side::Left);
        assert_eq!(
            target_at(246, 118, 1000, 700, &editor).unwrap().text,
            "Hide the scene panel"
        );
        assert_eq!(
            target_at(246, 328, 1000, 700, &editor).unwrap().text,
            "Hide the inspector"
        );
        editor.dock.toggle_scene();
        assert_eq!(
            target_at(20, 158, 1000, 700, &editor).unwrap().text,
            "Edit the object name"
        );
        assert_eq!(
            target_at(246, 118, 1000, 700, &editor).unwrap().text,
            "Hide the inspector"
        );
        editor.dock.toggle_inspector();
        assert!(target_at(20, 158, 1000, 700, &editor).is_none());
    }

    #[test]
    fn floating_inspector_hints_stay_inside_its_bounds() {
        let mut editor = Editor::default();
        editor.dock.scene_visible = false;
        editor.dock.float_inspector();
        assert_eq!(
            target_at(325, 110, 1200, 780, &editor).unwrap().text,
            "Drag to move the floating inspector"
        );
        assert_eq!(
            target_at(320, 150, 1200, 780, &editor).unwrap().text,
            "Edit the object name"
        );
        assert!(target_at(320, 450, 1200, 780, &editor).is_none());
    }

    #[test]
    fn separate_inspector_hints_follow_its_side() {
        let mut editor = Editor::default();
        editor.dock.dock_inspector(crate::dock::Side::Left);
        assert_eq!(
            target_at(20, 158, 1200, 700, &editor).unwrap().text,
            "Edit the object name"
        );
        assert_eq!(
            target_at(246, 118, 1200, 700, &editor).unwrap().text,
            "Hide the inspector"
        );
        assert_eq!(
            target_at(1186, 118, 1200, 700, &editor).unwrap().text,
            "Hide the scene panel"
        );
        assert!(target_at(1150, 368, 1200, 700, &editor).is_none());
        assert_eq!(
            target_at(260, 148, 1200, 700, &editor).unwrap().text,
            "Drag to resize the panel dock"
        );
    }

    #[test]
    fn panel_hints_follow_dock_visibility_and_side() {
        let mut editor = Editor::default();
        editor.dock.move_to(crate::dock::Side::Left);
        assert_eq!(
            target_at(160, 118, 1000, 700, &editor).unwrap().text,
            "Drag to move the panel dock"
        );
        assert_eq!(
            target_at(20, 368, 1000, 700, &editor).unwrap().text,
            "Edit the object name"
        );
        editor.dock.visible = false;
        assert!(target_at(20, 368, 1000, 700, &editor).is_none());
    }
}
