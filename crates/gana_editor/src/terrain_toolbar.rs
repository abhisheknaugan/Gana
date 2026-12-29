use crate::editor::{Command, Editor};
use gana_core::BrushMode;

#[derive(Clone, Copy, Debug)]
pub struct Item {
    pub command: Command,
    pub label: &'static str,
    pub hint: &'static str,
    pub x: i32,
    pub y: i32,
    pub width: i32,
}

pub const HEIGHT: i32 = 28;

pub fn visible(editor: &Editor) -> bool {
    editor.play.is_none()
        && !editor.lighting_view
        && !editor.material_view
        && editor
            .selected
            .and_then(|i| editor.scene.objects.get(i))
            .and_then(|o| o.mesh)
            .is_some_and(|id| editor.scene.terrain(id).is_some())
}

pub fn active(command: Command, editor: &Editor) -> bool {
    if let Some(fill) = editor
        .vegetation_paint
        .filter(|_| editor.terrain_brush.is_some())
    {
        return matches!(
            (command, fill),
            (Command::PaintVegetation, true) | (Command::EraseVegetation, false)
        );
    }
    if let Some(layer) = editor.terrain_paint {
        return matches!(
            (command, layer),
            (Command::PaintTerrain, _)
                | (Command::PaintBase, 0)
                | (Command::PaintGrass, 1)
                | (Command::PaintSoil, 2)
                | (Command::PaintRock, 3)
        );
    }
    let Some(brush) = editor.terrain_brush else {
        return false;
    };
    matches!(
        (command, brush.mode),
        (Command::SculptRaise, BrushMode::Raise)
            | (Command::SculptLower, BrushMode::Lower)
            | (Command::SculptSmooth, BrushMode::Smooth)
            | (Command::SculptFlatten, BrushMode::Flatten)
    )
}

fn actions(editing: bool, painting: bool) -> Vec<(Command, &'static str, &'static str)> {
    use Command::*;
    let mut actions = if editing {
        vec![
            (SculptRaise, "Raise", "Raise terrain with the brush"),
            (SculptLower, "Lower", "Lower terrain with the brush"),
            (SculptSmooth, "Smooth", "Smooth nearby heights"),
            (
                SculptFlatten,
                "Flatten",
                "Flatten toward the height under the brush",
            ),
            (PaintTerrain, "Paint", "Paint terrain layers"),
        ]
    } else {
        vec![
            (SculptRaise, "Sculpt terrain", "Open terrain sculpting"),
            (PaintTerrain, "Paint terrain", "Open terrain painting"),
            (
                ErodeTerrain,
                "Erode slopes",
                "Relax steep slopes with thermal erosion",
            ),
            (
                ErodeConnectedTerrain,
                "Erode tiles",
                "Erode the connected terrain region across tile borders",
            ),
        ]
    };
    if painting {
        actions.extend([
            (PaintBase, "Base", "Paint the base color"),
            (PaintGrass, "Grass", "Paint grass color"),
            (PaintSoil, "Soil", "Paint soil color"),
            (PaintRock, "Rock", "Paint rock color"),
            (
                ImportLayerImage,
                "Layer image",
                "Import a PNG for the selected layer",
            ),
            (
                ClearLayerImage,
                "Clear image",
                "Restore the selected layer color",
            ),
            (FewerTiles, "Tile -", "Repeat the layer images fewer times"),
            (MoreTiles, "Tile +", "Repeat the layer images more times"),
        ]);
    }
    if editing {
        actions.extend([
            (BrushSmaller, "Radius -", "Decrease brush radius"),
            (BrushLarger, "Radius +", "Increase brush radius"),
            (SculptExit, "Done", "Leave terrain editing"),
        ]);
    }
    actions
}

pub fn panel_width(editing: bool, painting: bool) -> i32 {
    let actions = actions(editing, painting);
    let mut widths = [64; 2];
    for (index, (_, label, _)) in actions.iter().enumerate() {
        widths[index % 2] = widths[index % 2].max(label.len() as i32 * 7 + 18);
    }
    (widths.iter().sum::<i32>() + 29).max(240)
}

/// Coordinates are shared by drawing, input and hints.
pub fn layout(viewport_x: i32, viewport_width: i32, editing: bool, painting: bool) -> Vec<Item> {
    let actions = actions(editing, painting);
    let columns = if viewport_width >= 220 { 2 } else { 1 };
    let gap = 5;
    let width = (viewport_width - 24 - gap * (columns - 1)) / columns;
    let mut column = 0;
    let mut y = crate::editor::TOP + 64;
    let mut items = Vec::with_capacity(actions.len());
    for (command, label, hint) in actions {
        let starts_group = editing
            && matches!(
                command,
                Command::PaintTerrain
                    | Command::PaintBase
                    | Command::BrushSmaller
                    | Command::SculptExit
            );
        if starts_group && column != 0 {
            column = 0;
            y += HEIGHT + gap;
        }
        if starts_group && !items.is_empty() {
            y += 4;
        }
        items.push(Item {
            command,
            label,
            hint,
            x: viewport_x + 12 + column * (width + gap),
            y,
            width,
        });
        column += 1;
        if column == columns {
            column = 0;
            y += HEIGHT + gap;
        }
    }
    items
}

pub fn panel_height(width: i32, editing: bool, painting: bool) -> i32 {
    let items = layout(0, width, editing, painting);
    let bottom = items
        .iter()
        .map(|item| item.y + HEIGHT)
        .max()
        .unwrap_or(crate::editor::TOP + 64);
    44 + bottom - (crate::editor::TOP + 64) + 12
}
pub fn hit(items: &[Item], x: i32, y: i32) -> Option<Item> {
    items.iter().copied().find(|item| {
        (item.x..item.x + item.width).contains(&x) && (item.y..item.y + HEIGHT).contains(&y)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_follows_selection_and_wraps_in_narrow_viewports() {
        let mut editor = Editor::default();
        assert!(!visible(&editor));
        editor.add_terrain();
        assert!(visible(&editor));
        let items = layout(260, 230, true, true);
        assert_eq!(items.len(), 16);
        assert!(items[11].y > items[0].y);
        for item in &items {
            assert!(item.x >= 260 && item.x + item.width <= 490);
            assert_eq!(
                hit(&items, item.x + 1, item.y + 1).unwrap().command,
                item.command
            );
        }
        assert_eq!(layout(0, 800, false, false).len(), 4);
        assert!(hit(&items, 480, 1000).is_none());
        let height = panel_height(230, true, true);
        assert!(items
            .iter()
            .all(|item| 44 + item.y - (crate::editor::TOP + 64) + HEIGHT < height));
        editor.start_terrain_sculpt(BrushMode::Smooth);
        assert!(active(Command::SculptSmooth, &editor));
        assert!(!active(Command::SculptRaise, &editor));
        editor.start_terrain_paint(2);
        assert!(active(Command::PaintSoil, &editor));
        assert!(!active(Command::SculptRaise, &editor));
    }
}
