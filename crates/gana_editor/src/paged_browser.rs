//! Editor view of a disk-backed source catalog.
use gana_assets::{ContentAsset, ContentKind, PagedContentCatalog};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};

struct Search {
    query: String,
    active: Arc<AtomicBool>,
    receiver: Option<mpsc::Receiver<Result<Option<Vec<u64>>, String>>>,
    result: Option<Result<Vec<u64>, String>>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Relaxed);
    }
}

pub struct PagedBrowser {
    pub root: PathBuf,
    index: PathBuf,
    catalog: RefCell<PagedContentCatalog>,
    search: RefCell<Option<Search>>,
    pub selected: Cell<Option<u64>>,
    error: RefCell<Option<String>>,
}

impl PagedBrowser {
    pub fn open(index: &Path, root: &Path) -> Result<Self, String> {
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        if !root.is_dir() {
            return Err("Source root is not a directory".into());
        }
        Ok(Self {
            root,
            index: index.canonicalize().map_err(|e| e.to_string())?,
            catalog: RefCell::new(PagedContentCatalog::open(index)?),
            search: RefCell::new(None),
            selected: Cell::new(None),
            error: RefCell::new(None),
        })
    }

    pub fn asset(&self, index: u64) -> Result<Option<ContentAsset>, String> {
        self.catalog.borrow_mut().asset(index)
    }

    pub fn index_source(&self) -> (&Path, u64) {
        (&self.index, self.catalog.borrow().len())
    }

    pub fn error(&self) -> Option<String> {
        self.error.borrow().clone()
    }

    pub fn searching(&self) -> bool {
        self.search
            .borrow()
            .as_ref()
            .is_some_and(|s| s.receiver.is_some())
    }

    /// Collect completed work without waiting for disk I/O.
    pub fn poll_search(&self) -> bool {
        let mut search = self.search.borrow_mut();
        let Some(search) = search.as_mut() else {
            return false;
        };
        let Some(receiver) = search.receiver.as_ref() else {
            return false;
        };
        let result = match receiver.try_recv() {
            Ok(Ok(Some(indices))) => Ok(indices),
            Ok(Ok(None)) => Err("Search cancelled".into()),
            Ok(Err(error)) => Err(error),
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err("Catalog search stopped".into()),
        };
        search.receiver = None;
        search.result = Some(result);
        true
    }

    fn start_search(&self, query: &str) -> Result<Search, String> {
        let active = Arc::new(AtomicBool::new(true));
        let worker_active = Arc::clone(&active);
        let index = self.index.clone();
        let worker_query = query.to_owned();
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("gana-catalog-search".into())
            .spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(100));
                if !worker_active.load(Ordering::Relaxed) {
                    return;
                }
                let result = PagedContentCatalog::open(&index).and_then(|mut catalog| {
                    catalog.matching_indices_while(&worker_query, || {
                        worker_active.load(Ordering::Relaxed)
                    })
                });
                let _ = sender.send(result);
            })
            .map_err(|e| e.to_string())?;
        Ok(Search {
            query: query.to_owned(),
            active,
            receiver: Some(receiver),
            result: None,
        })
    }

    /// Install only the selected record in the existing inspector and import paths.
    pub fn select(
        &self,
        editor: &mut crate::editor::Editor,
        index: u64,
    ) -> Result<crate::browser::Item, String> {
        let asset = self.asset(index)?.ok_or("Unknown catalog asset")?;
        let root = self.root.clone();
        let item = if asset.kind == ContentKind::Model {
            crate::browser::Item::Project(0)
        } else {
            crate::browser::Item::Media(0)
        };
        let models = if asset.kind == ContentKind::Model {
            vec![gana_assets::ProjectAsset {
                relative_path: asset.relative_path.clone(),
                bytes: asset.bytes,
            }]
        } else {
            Vec::new()
        };
        let media = if asset.kind == ContentKind::Model {
            Vec::new()
        } else {
            vec![asset]
        };
        editor.project_catalog = Some(gana_assets::ProjectCatalog {
            root: root.clone(),
            assets: models,
        });
        editor.content_catalog = Some(gana_assets::ContentCatalog {
            root,
            assets: media,
        });
        self.selected.set(Some(index));
        Ok(item)
    }

    pub fn page(
        &self,
        query: &str,
        start: usize,
        limit: usize,
    ) -> Result<(Vec<(u64, ContentAsset)>, usize), String> {
        self.poll_search();
        let mut search = self.search.borrow_mut();
        if query.is_empty() {
            *search = None;
        } else if search.as_ref().is_none_or(|s| s.query != query) {
            *search = None;
            *search = Some(self.start_search(query)?);
        }
        let indices = if query.is_empty() {
            None
        } else {
            match search.as_ref().and_then(|s| s.result.as_ref()) {
                Some(Ok(indices)) => Some(indices),
                Some(Err(error)) => return Err(error.clone()),
                None => return Ok((Vec::new(), 0)),
            }
        };
        let mut catalog = self.catalog.borrow_mut();
        let total = if query.is_empty() {
            usize::try_from(catalog.len()).map_err(|_| "Catalog too large")?
        } else {
            indices.unwrap().len()
        };
        let mut items = Vec::new();
        for position in start..total.min(start.saturating_add(limit)) {
            let index = if query.is_empty() {
                position as u64
            } else {
                indices.unwrap()[position]
            };
            let asset = catalog.asset(index)?.ok_or("Missing catalog record")?;
            items.push((index, asset));
        }
        Ok((items, total))
    }

    pub fn page_or_error(
        &self,
        query: &str,
        start: usize,
        limit: usize,
    ) -> (Vec<(u64, ContentAsset)>, usize) {
        match self.page(query, start, limit) {
            Ok(page) => {
                *self.error.borrow_mut() = None;
                page
            }
            Err(error) => {
                *self.error.borrow_mut() = Some(error);
                (Vec::new(), 0)
            }
        }
    }
}

pub fn kind_label(kind: ContentKind) -> &'static str {
    match kind {
        ContentKind::Model => "Project model",
        ContentKind::Texture => "Texture",
        ContentKind::Audio => "Audio",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for_search(
        paged: &PagedBrowser,
        query: &str,
        start: usize,
        limit: usize,
    ) -> (Vec<(u64, ContentAsset)>, usize) {
        for _ in 0..500 {
            let page = paged.page(query, start, limit).unwrap();
            if !paged.searching() {
                return page;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("Catalog search timed out");
    }

    #[test]
    fn paged_selection_uses_source_identity_for_models_and_media() {
        let dir = std::env::temp_dir().join(format!("gana-paged-browser-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let root = dir.join("sources");
        std::fs::create_dir_all(&root).unwrap();
        for i in 0..300 {
            std::fs::write(root.join(format!("tree-{i}.obj")), b"").unwrap();
        }
        std::fs::write(root.join("wind.wav"), b"").unwrap();
        let index = dir.join("content.gana-catalog");
        PagedContentCatalog::build(&root, &index).unwrap();
        let paged = PagedBrowser::open(&index, &root).unwrap();
        let mut editor = crate::editor::Editor::default();
        let (models, count) = wait_for_search(&paged, "tree", 270, 5);
        assert_eq!(count, 300);
        assert_eq!(models.len(), 5);
        let (index, asset) = &models[0];
        assert_eq!(
            paged.select(&mut editor, *index).unwrap(),
            crate::browser::Item::Project(0)
        );
        assert_eq!(
            editor.project_catalog.as_ref().unwrap().assets[0].relative_path,
            asset.relative_path
        );
        editor
            .project_registry
            .focus(editor.project_catalog.as_ref().unwrap(), 0)
            .unwrap();
        let (media, count) = wait_for_search(&paged, "audio", 0, 10);
        assert_eq!(count, 1);
        assert_eq!(
            paged.select(&mut editor, media[0].0).unwrap(),
            crate::browser::Item::Media(0)
        );
        assert_eq!(
            editor.content_catalog.as_ref().unwrap().assets[0].relative_path,
            PathBuf::from("wind.wav")
        );
        editor.paged_catalog = Some(paged);
        editor.browser.query = "audio".into();
        assert_eq!(crate::browser::page(&editor, 0, 10).1, 1);
        drop(editor);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
