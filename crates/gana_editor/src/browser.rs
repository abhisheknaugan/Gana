use crate::editor::{Editor, Field};
use std::cell::RefCell;

#[derive(Default)]
pub struct Browser {
    pub query: String,
    pub scroll: usize,
    catalog_search: RefCell<Option<CatalogSearch>>,
}

#[derive(Default)]
struct CatalogSearch {
    query: String,
    project: (usize, usize),
    content: (usize, usize),
    matches: Vec<Item>,
}

impl Browser {
    /// Call when replacing or editing either source catalog.
    pub fn invalidate_catalog_search(&self) {
        *self.catalog_search.borrow_mut() = None;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Mesh(u64),
    Project(usize),
    Media(usize),
    Paged(u64),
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
    if let Some(paged) = &e.paged_catalog {
        let (assets, mut count) = paged.page_or_error(&query, start, limit);
        let mut result: Vec<_> = assets
            .into_iter()
            .map(|(index, asset)| {
                (
                    Item::Paged(index),
                    asset.relative_path.to_string_lossy().into_owned(),
                    crate::paged_browser::kind_label(asset.kind),
                )
            })
            .collect();
        for asset in &e.scene.assets {
            if e.scene.terrain(asset.id).is_some()
                || (!query.is_empty()
                    && !asset.name.to_lowercase().contains(&query)
                    && !"mesh asset".contains(&query))
            {
                continue;
            }
            if count >= start && result.len() < limit {
                result.push((Item::Mesh(asset.id), asset.name.clone(), "Mesh asset"));
            }
            count += 1;
        }
        return (result, count);
    }
    let project = e
        .project_catalog
        .as_ref()
        .map_or((0, 0), |c| (c.assets.as_ptr() as usize, c.assets.len()));
    let content = e
        .content_catalog
        .as_ref()
        .map_or((0, 0), |c| (c.assets.as_ptr() as usize, c.assets.len()));
    let mut cache = e.browser.catalog_search.borrow_mut();
    if cache
        .as_ref()
        .is_none_or(|c| c.query != query || c.project != project || c.content != content)
    {
        let mut matches = Vec::new();
        let matches_name = |name: &str, kind: &str| {
            query.is_empty() || name.to_lowercase().contains(&query) || kind.contains(&query)
        };
        if let Some(catalog) = &e.project_catalog {
            for (i, asset) in catalog.assets.iter().enumerate() {
                if matches_name(&asset.relative_path.to_string_lossy(), "project model") {
                    matches.push(Item::Project(i));
                }
            }
        }
        if let Some(catalog) = &e.content_catalog {
            for (i, asset) in catalog.assets.iter().enumerate() {
                let kind = match asset.kind {
                    gana_assets::ContentKind::Model => continue,
                    gana_assets::ContentKind::Texture => "texture",
                    gana_assets::ContentKind::Audio => "audio",
                };
                if matches_name(&asset.relative_path.to_string_lossy(), kind) {
                    matches.push(Item::Media(i));
                }
            }
        }
        *cache = Some(CatalogSearch {
            query: query.clone(),
            project,
            content,
            matches,
        });
    }
    let matches = &cache.as_ref().unwrap().matches;
    let mut result = Vec::new();
    for &item in matches.iter().skip(start).take(limit) {
        let (name, kind) = match item {
            Item::Project(i) => (
                &e.project_catalog.as_ref().unwrap().assets[i].relative_path,
                "Project model",
            ),
            Item::Media(i) => {
                let asset = &e.content_catalog.as_ref().unwrap().assets[i];
                (
                    &asset.relative_path,
                    match asset.kind {
                        gana_assets::ContentKind::Texture => "Texture",
                        gana_assets::ContentKind::Audio => "Audio",
                        gana_assets::ContentKind::Model => unreachable!(),
                    },
                )
            }
            Item::Mesh(_) | Item::Paged(_) => unreachable!(),
        };
        result.push((item, name.to_string_lossy().into_owned(), kind));
    }
    let mut count = matches.len();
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
    fn catalog_search_pages_and_invalidates_after_edits() {
        let mut e = Editor::default();
        e.project_catalog = Some(gana_assets::ProjectCatalog {
            root: "content".into(),
            assets: ["tree.obj", "rock.obj", "tree2.obj"]
                .into_iter()
                .map(|path| gana_assets::ProjectAsset {
                    relative_path: path.into(),
                    bytes: 0,
                })
                .collect(),
        });
        e.browser.query = "TREE".into();
        let (items, count) = page(&e, 1, 1);
        assert_eq!(count, 2);
        assert_eq!(items[0].0, Item::Project(2));
        let pointer = e
            .browser
            .catalog_search
            .borrow()
            .as_ref()
            .unwrap()
            .matches
            .as_ptr();
        assert_eq!(page(&e, 0, 0).1, 2);
        assert_eq!(
            pointer,
            e.browser
                .catalog_search
                .borrow()
                .as_ref()
                .unwrap()
                .matches
                .as_ptr()
        );
        e.project_catalog.as_mut().unwrap().assets[1].relative_path = "tree3.obj".into();
        e.browser.invalidate_catalog_search();
        assert_eq!(page(&e, 0, 10).1, 3);
        e.browser.query = "project model".into();
        assert_eq!(page(&e, 0, 10).1, 3);
        e.browser.query = "missing".into();
        assert_eq!(page(&e, 0, 10).1, 0);
    }

    #[test]
    #[ignore = "Synthetic large catalog browser benchmark"]
    fn catalog_page_cache_benchmark() {
        use std::time::Instant;
        let mut e = Editor::default();
        e.project_catalog = Some(gana_assets::ProjectCatalog {
            root: "content".into(),
            assets: (0..50_000)
                .map(|i| gana_assets::ProjectAsset {
                    relative_path: format!("models/tree-{i}.obj").into(),
                    bytes: 0,
                })
                .collect(),
        });
        e.browser.query = "tree".into();
        let start = Instant::now();
        assert_eq!(page(&e, 0, 20).1, 50_000);
        let cold = start.elapsed();
        let start = Instant::now();
        for i in 0..100 {
            let (items, count) = page(&e, i * 20, 20);
            assert_eq!((items.len(), count), (20, 50_000));
        }
        let warm = start.elapsed();
        let start = Instant::now();
        for _ in 0..100 {
            let count = e
                .project_catalog
                .as_ref()
                .unwrap()
                .assets
                .iter()
                .filter(|a| {
                    a.relative_path
                        .to_string_lossy()
                        .to_lowercase()
                        .contains("tree")
                })
                .count();
            assert_eq!(std::hint::black_box(count), 50_000);
        }
        eprintln!(
            "50,000 catalog entries: cold {cold:?}, 100 warm pages {warm:?}, 100 full scans {:?}",
            start.elapsed()
        );
    }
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
    fn virtual_texture_build_actions_are_available_for_png_sources() {
        let mut e = Editor::default();
        e.content_catalog = Some(gana_assets::ContentCatalog {
            root: std::path::PathBuf::from("content"),
            assets: ["albedo.PNG", "photo.jpg"]
                .into_iter()
                .map(|path| gana_assets::ContentAsset {
                    relative_path: path.into(),
                    bytes: 10,
                    kind: gana_assets::ContentKind::Texture,
                })
                .collect(),
        });
        e.content_focus = Some(0);
        let rows = crate::details::rows(&e);
        for usage in [
            gana_core::TextureUsage::Color,
            gana_core::TextureUsage::Normal,
            gana_core::TextureUsage::Data,
        ] {
            assert!(rows.iter().any(|row| matches!(row, crate::details::Row::Action(_, crate::details::Action::BuildContentVirtualTexture(u)) if *u == usage)));
        }
        e.content_focus = Some(1);
        assert!(!crate::details::rows(&e).iter().any(|row| matches!(
            row,
            crate::details::Row::Action(_, crate::details::Action::BuildContentVirtualTexture(_))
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
