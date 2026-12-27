//! Cancellable source catalog discovery outside the editor window thread.
use gana_assets::{ContentCatalog, ContentFolderScan, ProjectCatalog};
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{self, Receiver, TryRecvError},
    Arc,
};

pub struct CatalogScanJob {
    cancel: Arc<AtomicBool>,
    entries: Arc<AtomicUsize>,
    result: Receiver<Result<(ContentCatalog, ProjectCatalog), String>>,
}

impl CatalogScanJob {
    pub fn start(root: &Path) -> Result<Self, String> {
        let mut scan = ContentFolderScan::new(root)?;
        let cancel = Arc::new(AtomicBool::new(false));
        let entries = Arc::new(AtomicUsize::new(0));
        let worker_cancel = Arc::clone(&cancel);
        let worker_entries = Arc::clone(&entries);
        let (sender, result) = mpsc::channel();
        std::thread::Builder::new()
            .name("gana-catalog-scan".into())
            .spawn(move || {
                let result = (|| {
                    let mut assets = Vec::new();
                    loop {
                        if worker_cancel.load(Ordering::Acquire) {
                            return Err("Catalog scan cancelled".into());
                        }
                        let batch = scan.next_batch(512)?;
                        worker_entries.store(scan.entries_scanned(), Ordering::Release);
                        match batch {
                            Some(batch) => assets.extend(batch),
                            None => break,
                        }
                    }
                    assets.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
                    let content = ContentCatalog {
                        root: scan.root().to_owned(),
                        assets,
                    };
                    let (models, media) = content.split_models();
                    Ok((media, models))
                })();
                let _ = sender.send(result);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            cancel,
            entries,
            result,
        })
    }

    pub fn entries(&self) -> usize {
        self.entries.load(Ordering::Acquire)
    }

    pub fn poll(&self) -> Option<Result<(ContentCatalog, ProjectCatalog), String>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("Catalog scan worker stopped".into())),
        }
    }
}

impl Drop for CatalogScanJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    #[test]
    fn scan_publishes_sorted_catalogs_and_rejects_missing_roots() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-catalog-job-{nonce}"));
        std::fs::create_dir_all(root.join("models")).unwrap();
        std::fs::write(root.join("models/tree.obj"), b"model").unwrap();
        std::fs::write(root.join("rock.png"), b"texture").unwrap();
        let job = CatalogScanJob::start(&root).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let (content, models) = loop {
            if let Some(result) = job.poll() {
                break result.unwrap();
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(content.assets.len(), 1);
        assert_eq!(models.assets.len(), 1);
        assert_eq!(content.assets[0].relative_path, Path::new("rock.png"));
        assert_eq!(models.assets[0].relative_path, Path::new("models/tree.obj"));
        assert_eq!(content.root, models.root);
        assert_eq!(job.entries(), 3);
        let mut editor = crate::editor::Editor::default();
        editor.project_catalog = Some(models);
        editor.content_catalog = Some(content);
        let (items, total) = crate::browser::page(&editor, 0, 10);
        assert_eq!(total, 2);
        assert_eq!(items[0].0, crate::browser::Item::Project(0));
        assert_eq!(items[1].0, crate::browser::Item::Media(0));
        drop(job);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(CatalogScanJob::start(&root).is_err());
    }
}
