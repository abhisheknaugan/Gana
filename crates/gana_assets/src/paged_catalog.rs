//! Disk-backed source metadata with bounded page reads.
use crate::{ContentAsset, ContentFolderScan, ContentKind};
use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

const HEADER: &[u8] = b"GANA-CATALOG-1\n";
const FOOTER: &[u8; 8] = b"GANACAT1";
const PAGE_RECORDS: usize = 256;
const MAX_PATH_BYTES: usize = 16 * 1024;
const CACHE_PAGES: usize = 8;
const MAX_PAGE_BYTES: usize = 4 + PAGE_RECORDS * (13 + MAX_PATH_BYTES);

fn portable_path(path: &Path) -> Result<String, String> {
    let mut parts = Vec::new();
    for part in path.components() {
        let Component::Normal(part) = part else {
            return Err("Expected relative catalog path".into());
        };
        let part = part.to_str().ok_or("Catalog paths must be UTF-8")?;
        if part.contains(['/', '\\', ':']) || part.chars().any(char::is_control) {
            return Err("Invalid catalog path".into());
        }
        parts.push(part);
    }
    let path = parts.join("/");
    if path.is_empty() || path.len() > MAX_PATH_BYTES {
        return Err("Invalid catalog path length".into());
    }
    Ok(path)
}

fn write_page(file: &mut impl Write, assets: &[ContentAsset]) -> Result<(), String> {
    file.write_all(&(assets.len() as u32).to_le_bytes())
        .map_err(|e| e.to_string())?;
    for asset in assets {
        let path = portable_path(&asset.relative_path)?;
        let kind = match asset.kind {
            ContentKind::Model => 0,
            ContentKind::Texture => 1,
            ContentKind::Audio => 2,
        };
        file.write_all(&[kind])
            .and_then(|()| file.write_all(&asset.bytes.to_le_bytes()))
            .and_then(|()| file.write_all(&(path.len() as u32).to_le_bytes()))
            .and_then(|()| file.write_all(path.as_bytes()))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Read-only catalog. Page contents are retained in a small LRU cache.
pub struct PagedContentCatalog {
    file: std::fs::File,
    offsets: Vec<u64>,
    index_start: u64,
    count: u64,
    cache: VecDeque<(usize, Arc<[ContentAsset]>)>,
}

impl PagedContentCatalog {
    /// Discover a folder and atomically publish a catalog. Record order follows
    /// filesystem traversal and remains stable for the lifetime of this file.
    pub fn build(root: &Path, destination: &Path) -> Result<(), String> {
        let mut scan = ContentFolderScan::new(root)?;
        let name = destination
            .file_name()
            .ok_or("Catalog path has no file name")?;
        for attempt in 0..100 {
            let mut temp_name = name.to_os_string();
            temp_name.push(format!(".{}.{}.tmp", std::process::id(), attempt));
            let temp = destination.with_file_name(temp_name);
            let file = match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)
            {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            };
            let result = (|| {
                let mut writer = std::io::BufWriter::new(file);
                writer.write_all(HEADER).map_err(|e| e.to_string())?;
                let mut offsets = Vec::new();
                let mut page = Vec::with_capacity(PAGE_RECORDS);
                let mut count = 0u64;
                while let Some(batch) = scan.next_batch(512)? {
                    for asset in batch {
                        page.push(asset);
                        count = count.checked_add(1).ok_or("Catalog count overflow")?;
                        if page.len() == PAGE_RECORDS {
                            offsets.push(writer.stream_position().map_err(|e| e.to_string())?);
                            write_page(&mut writer, &page)?;
                            page.clear();
                        }
                    }
                }
                if !page.is_empty() {
                    offsets.push(writer.stream_position().map_err(|e| e.to_string())?);
                    write_page(&mut writer, &page)?;
                }
                let index_start = writer.stream_position().map_err(|e| e.to_string())?;
                for offset in offsets {
                    writer
                        .write_all(&offset.to_le_bytes())
                        .map_err(|e| e.to_string())?;
                }
                writer
                    .write_all(&index_start.to_le_bytes())
                    .and_then(|()| writer.write_all(&count.to_le_bytes()))
                    .and_then(|()| writer.write_all(FOOTER))
                    .map_err(|e| e.to_string())?;
                writer.flush().map_err(|e| e.to_string())?;
                writer.get_ref().sync_all().map_err(|e| e.to_string())?;
                drop(writer);
                std::fs::rename(&temp, destination).map_err(|e| e.to_string())
            })();
            if result.is_err() {
                let _ = std::fs::remove_file(&temp);
            }
            return result;
        }
        Err("Could not create a temporary catalog file".into())
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let size = file.metadata().map_err(|e| e.to_string())?.len();
        if size < HEADER.len() as u64 + 24 {
            return Err("Truncated catalog".into());
        }
        let mut header = vec![0; HEADER.len()];
        file.read_exact(&mut header).map_err(|e| e.to_string())?;
        if header != HEADER {
            return Err("Unsupported catalog format".into());
        }
        file.seek(SeekFrom::End(-24)).map_err(|e| e.to_string())?;
        let mut tail = [0; 24];
        file.read_exact(&mut tail).map_err(|e| e.to_string())?;
        if &tail[16..] != FOOTER {
            return Err("Invalid catalog footer".into());
        }
        let index_start = u64::from_le_bytes(tail[..8].try_into().unwrap());
        let count = u64::from_le_bytes(tail[8..16].try_into().unwrap());
        let index_bytes = (size - 24)
            .checked_sub(index_start)
            .ok_or("Invalid catalog index")?;
        if index_start < HEADER.len() as u64
            || index_bytes % 8 != 0
            || index_bytes / 8 != count.div_ceil(PAGE_RECORDS as u64)
        {
            return Err("Invalid catalog index".into());
        }
        file.seek(SeekFrom::Start(index_start))
            .map_err(|e| e.to_string())?;
        let mut offsets = Vec::new();
        for _ in 0..index_bytes / 8 {
            let mut bytes = [0; 8];
            file.read_exact(&mut bytes).map_err(|e| e.to_string())?;
            let offset = u64::from_le_bytes(bytes);
            if offset < HEADER.len() as u64
                || offset >= index_start
                || offsets.last().is_some_and(|&last| offset <= last)
            {
                return Err("Invalid catalog page offset".into());
            }
            offsets.push(offset);
        }
        if offsets
            .first()
            .is_some_and(|&first| first != HEADER.len() as u64)
            || (count == 0 && index_start != HEADER.len() as u64)
        {
            return Err("Invalid catalog data range".into());
        }
        Ok(Self {
            file,
            offsets,
            index_start,
            count,
            cache: VecDeque::new(),
        })
    }

    pub fn len(&self) -> u64 {
        self.count
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn page(&mut self, index: usize) -> Result<Option<Arc<[ContentAsset]>>, String> {
        let Some(&start) = self.offsets.get(index) else {
            return Ok(None);
        };
        if let Some(position) = self.cache.iter().position(|(i, _)| *i == index) {
            let entry = self.cache.remove(position).unwrap();
            let page = Arc::clone(&entry.1);
            self.cache.push_back(entry);
            return Ok(Some(page));
        }
        let end = self
            .offsets
            .get(index + 1)
            .copied()
            .unwrap_or(self.index_start);
        let length = usize::try_from(end - start).map_err(|_| "Catalog page too large")?;
        if length > MAX_PAGE_BYTES {
            return Err("Catalog page too large".into());
        }
        self.file
            .seek(SeekFrom::Start(start))
            .map_err(|e| e.to_string())?;
        let mut bytes = vec![0; length];
        self.file
            .read_exact(&mut bytes)
            .map_err(|e| e.to_string())?;
        let mut input = std::io::Cursor::new(bytes);
        let mut word = [0; 4];
        input.read_exact(&mut word).map_err(|e| e.to_string())?;
        let count = u32::from_le_bytes(word) as usize;
        let expected =
            (self.count - index as u64 * PAGE_RECORDS as u64).min(PAGE_RECORDS as u64) as usize;
        if count != expected {
            return Err("Invalid catalog page count".into());
        }
        let mut assets = Vec::with_capacity(count);
        for _ in 0..count {
            let mut kind = [0];
            let mut size = [0; 8];
            input
                .read_exact(&mut kind)
                .and_then(|()| input.read_exact(&mut size))
                .and_then(|()| input.read_exact(&mut word))
                .map_err(|e| e.to_string())?;
            let kind = match kind[0] {
                0 => ContentKind::Model,
                1 => ContentKind::Texture,
                2 => ContentKind::Audio,
                _ => return Err("Invalid catalog kind".into()),
            };
            let len = u32::from_le_bytes(word) as usize;
            if len == 0 || len > MAX_PATH_BYTES {
                return Err("Invalid catalog path length".into());
            }
            let mut path = vec![0; len];
            input.read_exact(&mut path).map_err(|e| e.to_string())?;
            let path = String::from_utf8(path).map_err(|_| "Invalid catalog path encoding")?;
            if path.split('/').any(|part| {
                part.is_empty()
                    || part == "."
                    || part == ".."
                    || part.contains(['\\', ':'])
                    || part.chars().any(char::is_control)
            }) {
                return Err("Invalid catalog path".into());
            }
            let relative_path: PathBuf = path.split('/').collect();
            assets.push(ContentAsset {
                relative_path,
                bytes: u64::from_le_bytes(size),
                kind,
            });
        }
        if input.position() != input.get_ref().len() as u64 {
            return Err("Trailing catalog page data".into());
        }
        let page: Arc<[ContentAsset]> = assets.into();
        if self.cache.len() == CACHE_PAGES {
            self.cache.pop_front();
        }
        self.cache.push_back((index, Arc::clone(&page)));
        Ok(Some(page))
    }

    pub fn page_count(&self) -> usize {
        self.offsets.len()
    }

    /// Read a single record by its stable position in this catalog file.
    pub fn asset(&mut self, index: u64) -> Result<Option<ContentAsset>, String> {
        if index >= self.count {
            return Ok(None);
        }
        let page_index =
            usize::try_from(index / PAGE_RECORDS as u64).map_err(|_| "Catalog index too large")?;
        let page = self.page(page_index)?.ok_or("Missing catalog page")?;
        Ok(page.get((index % PAGE_RECORDS as u64) as usize).cloned())
    }

    /// Return matching record positions without retaining their paths.
    pub fn matching_indices(&mut self, query: &str) -> Result<Vec<u64>, String> {
        Ok(self
            .matching_indices_while(query, || true)?
            .unwrap_or_default())
    }

    /// Search with a cancellation check between pages. Cancellation returns no partial results.
    pub fn matching_indices_while(
        &mut self,
        query: &str,
        mut active: impl FnMut() -> bool,
    ) -> Result<Option<Vec<u64>>, String> {
        let query = query.to_lowercase();
        let mut matches = Vec::new();
        for index in 0..self.page_count() {
            if !active() {
                return Ok(None);
            }
            let page = self.page(index)?.ok_or("Missing catalog page")?;
            for (slot, asset) in page.iter().enumerate() {
                let kind = match asset.kind {
                    ContentKind::Model => "project model",
                    ContentKind::Texture => "texture",
                    ContentKind::Audio => "audio",
                };
                if query.is_empty()
                    || kind.contains(&query)
                    || asset
                        .relative_path
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&query)
                {
                    matches.push(index as u64 * PAGE_RECORDS as u64 + slot as u64);
                }
            }
        }
        Ok(Some(matches))
    }

    /// Search in stored order, stopping once the requested result page is full.
    pub fn search(
        &mut self,
        query: &str,
        kind: Option<ContentKind>,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<ContentAsset>, String> {
        let query = query.to_lowercase();
        let mut results = Vec::new();
        let mut skipped = 0;
        if limit == 0 {
            return Ok(results);
        }
        for index in 0..self.page_count() {
            let page = self.page(index)?.ok_or("Missing catalog page")?;
            for asset in page.iter() {
                if kind.is_some_and(|k| k != asset.kind)
                    || (!query.is_empty()
                        && !asset
                            .relative_path
                            .to_string_lossy()
                            .to_lowercase()
                            .contains(&query))
                {
                    continue;
                }
                if skipped < offset {
                    skipped += 1;
                    continue;
                }
                results.push(asset.clone());
                if results.len() == limit {
                    return Ok(results);
                }
            }
        }
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn builds_reads_and_searches_multiple_pages() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-paged-catalog-{nonce}"));
        std::fs::create_dir(&root).unwrap();
        for i in 0..2300 {
            std::fs::write(root.join(format!("tree-{i}.obj")), b"abc").unwrap();
        }
        std::fs::write(root.join("wind.ogg"), b"audio").unwrap();
        let path = root.join("catalog.gana-catalog");
        PagedContentCatalog::build(&root, &path).unwrap();
        let mut catalog = PagedContentCatalog::open(&path).unwrap();
        assert_eq!(catalog.len(), 2301);
        assert_eq!(catalog.page_count(), 9);
        let first = catalog.page(0).unwrap().unwrap();
        assert!(Arc::ptr_eq(&first, &catalog.page(0).unwrap().unwrap()));
        for i in 1..9 {
            catalog.page(i).unwrap().unwrap();
        }
        assert!(!Arc::ptr_eq(&first, &catalog.page(0).unwrap().unwrap()));
        assert_eq!(catalog.page(8).unwrap().unwrap().len(), 253);
        assert!(catalog.page(9).unwrap().is_none());
        let models = catalog
            .search("TREE", Some(ContentKind::Model), 250, 20)
            .unwrap();
        assert_eq!(models.len(), 20);
        assert!(models.iter().all(|a| a.bytes == 3));
        assert_eq!(
            catalog
                .search("wind", Some(ContentKind::Audio), 0, 5)
                .unwrap()
                .len(),
            1
        );
        assert!(catalog.search("", None, 2301, 1).unwrap().is_empty());
        drop(catalog);
        let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.seek(SeekFrom::Start(HEADER.len() as u64 + 4)).unwrap();
        file.write_all(&[255]).unwrap();
        drop(file);
        let mut corrupt = PagedContentCatalog::open(&path).unwrap();
        assert!(corrupt.page(0).is_err());
        drop(corrupt);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_corrupt_catalogs_and_handles_empty_folders() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-paged-empty-{nonce}"));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("catalog.gana-catalog");
        PagedContentCatalog::build(&root, &path).unwrap();
        let catalog = PagedContentCatalog::open(&path).unwrap();
        assert!(catalog.is_empty());
        drop(catalog);
        let mut bytes = std::fs::read(&path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::write(&path, bytes).unwrap();
        assert!(PagedContentCatalog::open(&path).is_err());
        assert!(portable_path(Path::new("../escape.obj")).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
