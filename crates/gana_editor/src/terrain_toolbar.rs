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

/// Coordinates are in window space, shared by drawing, input and hints.
pub fn layout(viewport_x: i32, viewport_width: i32, editing: bool, painting: bool) -> Vec<Item> {
    use Command::*;
    let mut actions = vec![
        (SculptRaise, "Raise", "Raise terrain with the brush"),
        (SculptLower, "Lower", "Lower terrain with the brush"),
        (SculptSmooth, "Smooth", "Smooth nearby heights"),
        (
            SculptFlatten,
            "Flatten",
            "Flatten toward the height under the brush",
        ),
        (PaintTerrain, "Paint", "Paint terrain layers"),
    ];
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
    let mut x = viewport_x + 12;
    let mut y = crate::editor::TOP + 64;
    let right = viewport_x + viewport_width - 8;
    actions
        .into_iter()
        .map(|(command, label, hint)| {
            let width = label.len() as i32 * 8 + 18;
            if x > viewport_x + 12 && x + width > right {
                x = viewport_x + 12;
                y += HEIGHT + 5;
            }
            let item = Item {
                command,
                label,
                hint,
                x,
                y,
                width,
            };
            x += width + 5;
            item
        })
        .collect()
}

pub fn hit(items: &[Item], x: i32, y: i32) -> Option<Item> {
    items.iter().copied().find(|item| {
        (item.x..item.x + item.width).contains(&x) && (item.y..item.y + HEIGHT).contains(&y)
    })
}

pub fn contains(items: &[Item], viewport_x: i32, x: i32, y: i32) -> bool {
    ((viewport_x + 12..viewport_x + 180).contains(&x) && (94..114).contains(&y))
        || items.iter().any(|item| {
            (item.x..item.x + item.width + 5).contains(&x) && (item.y..item.y + HEIGHT).contains(&y)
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
        assert_eq!(layout(0, 800, false, false).len(), 5);
        assert!(contains(&items, 260, 275, 100));
        assert!(!contains(&items, 260, 480, 350));
        editor.start_terrain_sculpt(BrushMode::Smooth);
        assert!(active(Command::SculptSmooth, &editor));
        assert!(!active(Command::SculptRaise, &editor));
        editor.start_terrain_paint(2);
        assert!(active(Command::PaintSoil, &editor));
        assert!(!active(Command::SculptRaise, &editor));
    }
}
