use crate::editor::{Editor, Field};

#[derive(Default)]
pub struct Browser {
    pub query: String,
    pub scroll: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Mesh(u64),
    Project(usize),
    Media(usize),
}

/// Scene instances live in the hierarchy. This browser lists reusable content.
pub fn page(e: &Editor, start: usize, limit: usize) -> (Vec<(Item, String, &'static str)>, usize) {
    let query = e
        .edit
        .as_ref()
        .filter(|edit| edit.field == Field::BrowserSearch)
        .map_or(e.browser.query.as_str(), |edit| edit.text.as_str())
        .trim()
        .to_lowercase();
    let mut result = Vec::new();
    let mut count = 0;
    let mut add = |item, name: &str, kind: &'static str| {
        if !query.is_empty()
            && !name.to_lowercase().contains(&query)
            && !kind.to_lowercase().contains(&query)
        {
            return;
        }
        if count >= start && result.len() < limit {
            result.push((item, name.to_owned(), kind));
        }
        count += 1;
    };
    if let Some(catalog) = &e.project_catalog {
        for (i, asset) in catalog.assets.iter().enumerate() {
            add(
                Item::Project(i),
                &asset.relative_path.to_string_lossy(),
                "Project model",
            );
        }
    }
    if let Some(catalog) = &e.content_catalog {
        for (i, asset) in catalog.assets.iter().enumerate() {
            let kind = match asset.kind {
                gana_assets::ContentKind::Model => continue,
                gana_assets::ContentKind::Texture => "Texture",
                gana_assets::ContentKind::Audio => "Audio",
            };
            add(Item::Media(i), &asset.relative_path.to_string_lossy(), kind);
        }
    }
    for asset in &e.scene.assets {
        if e.scene.terrain(asset.id).is_none() {
            add(Item::Mesh(asset.id), &asset.name, "Mesh asset");
        }
    }
    (result, count)
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub top: i32,
    pub width: i32,
    pub header: i32,
    pub columns: usize,
    pub cell_width: i32,
    pub rows: usize,
}

impl Layout {
    pub const CELL_HEIGHT: i32 = 42;
    pub fn search_rect(self) -> crate::dock::FloatRect {
        if self.width >= 420 {
            crate::dock::FloatRect {
                x: self.width - 212,
                y: self.top + 5,
                width: 200,
                height: 24,
            }
        } else {
            crate::dock::FloatRect {
                x: 8,
                y: self.top + 36,
                width: self.width - 16,
                height: 24,
            }
        }
    }
    pub fn import_rect(self) -> crate::dock::FloatRect {
        crate::dock::FloatRect {
            x: 88,
            y: self.top + 5,
            width: 68,
            height: 24,
        }
    }
    pub fn new(width: i32, height: i32, dock: crate::dock::Dock) -> Option<Self> {
        let width = dock.browser_width(width);
        let bottom = dock.bottom_pixels(height);
        let header = if width >= 420 { 38 } else { 70 };
        if bottom < header + Self::CELL_HEIGHT || width < 240 {
            return None;
        }
        let top = height - crate::editor::BOTTOM - bottom;
        let columns = match width {
            1500.. => 6,
            1000.. => 4,
            650.. => 3,
            430.. => 2,
            _ => 1,
        };
        Some(Self {
            top,
            width,
            header,
            columns,
            cell_width: (width - 16) / columns as i32,
            rows: ((bottom - header) / Self::CELL_HEIGHT).max(1) as usize,
        })
    }
    pub fn cell(self, index: usize) -> crate::dock::FloatRect {
        crate::dock::FloatRect {
            x: 8 + (index % self.columns) as i32 * self.cell_width,
            y: self.top + self.header + (index / self.columns) as i32 * Self::CELL_HEIGHT,
            width: self.cell_width - 6,
            height: Self::CELL_HEIGHT - 4,
        }
    }
    pub fn hit(self, x: i32, y: i32) -> Option<usize> {
        if y < self.top + self.header || x < 8 {
            return None;
        }
        let row = ((y - self.top - self.header) / Self::CELL_HEIGHT) as usize;
        let col = ((x - 8) / self.cell_width) as usize;
        if row >= self.rows || col >= self.columns {
            return None;
        }
        let index = row * self.columns + col;
        self.cell(index).contains(x, y).then_some(index)
    }
    pub fn visible(self) -> usize {
        self.rows * self.columns
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn media_is_searchable_and_exposes_contextual_actions() {
        let mut e = Editor::default();
        e.content_catalog = Some(gana_assets::ContentCatalog {
            root: std::path::PathBuf::from("content"),
            assets: vec![gana_assets::ContentAsset {
                relative_path: std::path::PathBuf::from("wind.ogg"),
                bytes: 123,
                kind: gana_assets::ContentKind::Audio,
            }],
        });
        assert_eq!(page(&e, 0, 10).0[0].0, Item::Media(0));
        e.browser.query = "wind".into();
        assert_eq!(page(&e, 0, 10).1, 1);
        e.content_focus = Some(0);
        let rows = crate::details::rows(&e);
        assert!(rows.iter().any(|row| matches!(
            row,
            crate::details::Row::Action(_, crate::details::Action::PreviewContentAudio)
        )));
        assert!(rows.iter().any(|row| matches!(
            row,
            crate::details::Row::Action(_, crate::details::Action::AttachContentAudio)
        )));
    }
    #[test]
    fn scene_objects_are_not_content() {
        let mut e = Editor::default();
        e.add_terrain();
        assert_eq!(page(&e, 0, 10).1, 0);
    }
    #[test]
    fn header_and_cells_do_not_overlap() {
        for width in [240, 419, 420, 650, 1000, 1600] {
            let dock = crate::dock::Dock {
                bottom_height: 240,
                ..Default::default()
            };
            let l = Layout::new(width, 800, dock).unwrap();
            assert!(!l.search_rect().contains(l.import_rect().x + 1, l.top + 8));
            for i in 0..l.visible() {
                let c = l.cell(i);
                assert_eq!(l.hit(c.x + 2, c.y + 2), Some(i));
                assert_eq!(l.hit(c.x + c.width + 1, c.y + 2), None);
            }
        }
    }
}
