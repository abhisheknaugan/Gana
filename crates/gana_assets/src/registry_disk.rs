//! Read-only dependency snapshots with an on-disk ID table and adjacency lists.
use super::{path_key, AssetId, AssetRegistry, MAX_DEPENDENCIES};
use std::collections::{BTreeSet, VecDeque};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

const MAGIC: &[u8; 8] = b"GANADP01";
const HEADER: u64 = 32;
const ROW: u64 = 56;
const ROWS_PER_PAGE: u64 = 64;
const CACHED_ROW_PAGES: usize = 32;

fn add(a: u64, b: u64) -> Result<u64, String> {
    a.checked_add(b)
        .ok_or_else(|| "Dependency index size overflow".into())
}

fn mul(a: u64, b: u64) -> Result<u64, String> {
    a.checked_mul(b)
        .ok_or_else(|| "Dependency index size overflow".into())
}

fn write_word(out: &mut impl Write, value: u64) -> Result<(), String> {
    out.write_all(&value.to_le_bytes())
        .map_err(|e| e.to_string())
}

fn read_word(input: &mut impl Read) -> Result<u64, String> {
    let mut bytes = [0; 8];
    input.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    Ok(u64::from_le_bytes(bytes))
}

#[derive(Clone, Copy)]
struct Row {
    id: AssetId,
    path: u64,
    path_len: u64,
    forward: u64,
    forward_len: u64,
    reverse: u64,
    reverse_len: u64,
}

impl Row {
    fn read(input: &mut impl Read) -> Result<Self, String> {
        Ok(Self {
            id: AssetId::from_value(read_word(input)?)?,
            path: read_word(input)?,
            path_len: read_word(input)?,
            forward: read_word(input)?,
            forward_len: read_word(input)?,
            reverse: read_word(input)?,
            reverse_len: read_word(input)?,
        })
    }
}

fn write_snapshot(registry: &AssetRegistry, out: &mut impl Write) -> Result<(), String> {
    let count = registry.assets.len() as u64;
    let mut paths = 0;
    let mut edges = 0;
    for asset in registry.assets.values() {
        paths = add(paths, asset.source.len() as u64)?;
        edges = add(edges, asset.dependencies.len() as u64)?;
    }
    out.write_all(MAGIC).map_err(|e| e.to_string())?;
    for value in [count, paths, edges] {
        write_word(out, value)?;
    }
    let (mut path, mut forward, mut reverse) = (0, 0, 0);
    for (&id, asset) in &registry.assets {
        let reverse_len = registry.dependents.get(&id).map_or(0, |d| d.len() as u64);
        for value in [
            id.0,
            path,
            asset.source.len() as u64,
            forward,
            asset.dependencies.len() as u64,
            reverse,
            reverse_len,
        ] {
            write_word(out, value)?;
        }
        path = add(path, asset.source.len() as u64)?;
        forward = add(forward, asset.dependencies.len() as u64)?;
        reverse = add(reverse, reverse_len)?;
    }
    if forward != edges || reverse != edges {
        return Err("Inconsistent dependency graph".into());
    }
    for asset in registry.assets.values() {
        out.write_all(asset.source.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    for asset in registry.assets.values() {
        for id in asset.dependencies.iter() {
            write_word(out, id.0)?;
        }
    }
    for id in registry.assets.keys() {
        if let Some(dependents) = registry.dependents.get(id) {
            for dependent in dependents.iter() {
                write_word(out, dependent.0)?;
            }
        }
    }
    // The registry already maintains a case-folded path ordering.
    for id in registry.paths.values() {
        write_word(out, id.0)?;
    }
    Ok(())
}

pub(super) fn save(registry: &AssetRegistry, path: &Path) -> Result<(), String> {
    let name = path.file_name().ok_or("Index path has no file name")?;
    for attempt in 0..100 {
        let mut temp_name = name.to_os_string();
        temp_name.push(format!(".{}.{}.tmp", std::process::id(), attempt));
        let temp = path.with_file_name(temp_name);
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
            let mut out = BufWriter::new(file);
            write_snapshot(registry, &mut out)?;
            out.flush().map_err(|e| e.to_string())?;
            out.get_ref().sync_all().map_err(|e| e.to_string())?;
            drop(out);
            std::fs::rename(&temp, path).map_err(|e| e.to_string())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        return result;
    }
    Err("Could not create temporary dependency index".into())
}

/// Read-only snapshot. The ID table, paths and edges stay on disk.
pub struct DiskDependencyIndex {
    file: std::fs::File,
    count: u64,
    paths: u64,
    edges: u64,
    paths_start: u64,
    forward_start: u64,
    reverse_start: u64,
    lookup_start: u64,
    row_cache: VecDeque<(u64, Vec<Row>)>,
}

impl DiskDependencyIndex {
    /// Validate the table and file ranges without retaining the graph in memory.
    pub fn open(path: &Path) -> Result<Self, String> {
        let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let size = file.metadata().map_err(|e| e.to_string())?.len();
        let mut magic = [0; 8];
        file.read_exact(&mut magic).map_err(|e| e.to_string())?;
        if &magic != MAGIC {
            return Err("Unsupported dependency index".into());
        }
        let count = read_word(&mut file)?;
        let paths = read_word(&mut file)?;
        let edges = read_word(&mut file)?;
        let paths_start = add(HEADER, mul(count, ROW)?)?;
        let forward_start = add(paths_start, paths)?;
        let reverse_start = add(forward_start, mul(edges, 8)?)?;
        let lookup_start = add(reverse_start, mul(edges, 8)?)?;
        if add(lookup_start, mul(count, 8)?)? != size {
            return Err("Invalid dependency index size".into());
        }
        let mut input = BufReader::new(&mut file);
        let (mut path_pos, mut forward, mut reverse, mut previous) = (0, 0, 0, 0);
        for _ in 0..count {
            let row = Row::read(&mut input)?;
            if row.id.0 <= previous
                || row.path != path_pos
                || row.forward != forward
                || row.reverse != reverse
                || row.path_len == 0
                || row.path_len > 1024
                || row.forward_len > MAX_DEPENDENCIES as u64
                || row.reverse_len > count
            {
                return Err("Invalid dependency index table".into());
            }
            previous = row.id.0;
            path_pos = add(path_pos, row.path_len)?;
            forward = add(forward, row.forward_len)?;
            reverse = add(reverse, row.reverse_len)?;
        }
        if path_pos != paths || forward != edges || reverse != edges {
            return Err("Invalid dependency index ranges".into());
        }
        drop(input);
        Ok(Self {
            file,
            count,
            paths,
            edges,
            paths_start,
            forward_start,
            reverse_start,
            lookup_start,
            row_cache: VecDeque::new(),
        })
    }

    fn row_at(&mut self, index: u64) -> Result<Row, String> {
        let page = index / ROWS_PER_PAGE;
        let slot = (index % ROWS_PER_PAGE) as usize;
        if let Some(position) = self.row_cache.iter().position(|(p, _)| *p == page) {
            let cached = self.row_cache.remove(position).unwrap();
            let row = *cached.1.get(slot).ok_or("Invalid dependency index row")?;
            self.row_cache.push_back(cached);
            return Ok(row);
        }
        let first = mul(page, ROWS_PER_PAGE)?;
        let count = (self.count - first).min(ROWS_PER_PAGE);
        self.file
            .seek(SeekFrom::Start(add(HEADER, mul(first, ROW)?)?))
            .map_err(|e| e.to_string())?;
        let mut bytes = vec![0; mul(count, ROW)? as usize];
        self.file
            .read_exact(&mut bytes)
            .map_err(|e| e.to_string())?;
        let mut input = std::io::Cursor::new(bytes);
        let mut rows = Vec::with_capacity(count as usize);
        for _ in 0..count {
            rows.push(Row::read(&mut input)?);
        }
        let row = *rows.get(slot).ok_or("Invalid dependency index row")?;
        if self.row_cache.len() == CACHED_ROW_PAGES {
            self.row_cache.pop_front();
        }
        self.row_cache.push_back((page, rows));
        Ok(row)
    }

    fn row(&mut self, id: AssetId) -> Result<Row, String> {
        let (mut lo, mut hi) = (0, self.count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let row = self.row_at(mid)?;
            match row.id.cmp(&id) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => {
                    if row.path_len == 0
                        || row.path_len > 1024
                        || add(row.path, row.path_len)? > self.paths
                        || row.forward_len > MAX_DEPENDENCIES as u64
                        || add(row.forward, row.forward_len)? > self.edges
                        || add(row.reverse, row.reverse_len)? > self.edges
                    {
                        return Err("Invalid dependency index row".into());
                    }
                    return Ok(row);
                }
            }
        }
        Err("Unknown asset ID".into())
    }

    pub fn source(&mut self, id: AssetId) -> Result<String, String> {
        let row = self.row(id)?;
        self.file
            .seek(SeekFrom::Start(add(self.paths_start, row.path)?))
            .map_err(|e| e.to_string())?;
        let mut bytes = vec![0; row.path_len as usize];
        self.file
            .read_exact(&mut bytes)
            .map_err(|e| e.to_string())?;
        let source = String::from_utf8(bytes).map_err(|_| "Invalid dependency index path")?;
        path_key(&source)?;
        Ok(source)
    }

    /// Find a project-relative path using the on-disk case-folded path index.
    pub fn find(&mut self, source: &str) -> Result<Option<AssetId>, String> {
        let key = path_key(source)?;
        let (mut lo, mut hi) = (0, self.count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            self.file
                .seek(SeekFrom::Start(add(self.lookup_start, mul(mid, 8)?)?))
                .map_err(|e| e.to_string())?;
            let id = AssetId::from_value(read_word(&mut self.file)?)?;
            let candidate = path_key(&self.source(id)?)?;
            match candidate.cmp(&key) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Ok(Some(id)),
            }
        }
        Ok(None)
    }

    fn visit_edges(
        &mut self,
        row: Row,
        reverse: bool,
        mut visit: impl FnMut(AssetId),
    ) -> Result<(), String> {
        let (base, offset, count) = if reverse {
            (self.reverse_start, row.reverse, row.reverse_len)
        } else {
            (self.forward_start, row.forward, row.forward_len)
        };
        if count == 0 {
            return Ok(());
        }
        self.file
            .seek(SeekFrom::Start(add(base, mul(offset, 8)?)?))
            .map_err(|e| e.to_string())?;
        let mut input = BufReader::new(&mut self.file);
        let mut previous = 0;
        for _ in 0..count {
            let id = AssetId::from_value(read_word(&mut input)?)?;
            if id.0 <= previous {
                return Err("Invalid dependency index edge order".into());
            }
            previous = id.0;
            visit(id);
        }
        Ok(())
    }

    pub fn dependencies(&mut self, id: AssetId) -> Result<Vec<AssetId>, String> {
        let row = self.row(id)?;
        let mut dependencies = Vec::new();
        self.visit_edges(row, false, |dep| dependencies.push(dep))?;
        for &dep in &dependencies {
            self.row(dep)?;
        }
        Ok(dependencies)
    }

    /// Traverse reverse edges without loading unrelated assets or edges.
    pub fn affected_by_many(
        &mut self,
        changed: impl IntoIterator<Item = AssetId>,
    ) -> Result<BTreeSet<AssetId>, String> {
        let mut found = BTreeSet::new();
        let mut pending = Vec::new();
        for id in changed {
            if found.insert(id) {
                pending.push(id);
            }
        }
        while let Some(id) = pending.pop() {
            let row = self.row(id)?;
            self.visit_edges(row, true, |dependent| {
                if found.insert(dependent) {
                    pending.push(dependent);
                }
            })?;
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Large synthetic dependency graph, run in release mode"]
    fn large_dependency_graph_scale_benchmark() {
        let path = std::env::temp_dir().join(format!("gana-graph-scale-{}", std::process::id()));
        let start = std::time::Instant::now();
        let mut registry = AssetRegistry::default();
        let textures: Vec<_> = (0..1024)
            .map(|i| registry.register(&format!("textures/{i}.png")).unwrap())
            .collect();
        let mut materials = Vec::new();
        for i in 0..8192 {
            let id = registry.register(&format!("materials/{i}.mat")).unwrap();
            registry
                .set_dependencies(id, &[textures[i % 1024], textures[(i * 17 + 1) % 1024]])
                .unwrap();
            materials.push(id);
        }
        let mut models = Vec::new();
        for i in 0..240_784 {
            let id = registry.register(&format!("models/{i}.glb")).unwrap();
            let deps = [0, 1, 2, 3].map(|n| materials[(i * 31 + n * 997) % materials.len()]);
            registry.set_dependencies(id, &deps).unwrap();
            models.push(id);
        }
        let build = start.elapsed();
        let start = std::time::Instant::now();
        let mut staged = registry.clone();
        let snapshot = start.elapsed();
        let start = std::time::Instant::now();
        for &model in models.iter().take(128) {
            staged.set_dependencies(model, &[]).unwrap();
        }
        let edits = start.elapsed();
        let start = std::time::Instant::now();
        registry.save_dependency_index(&path).unwrap();
        let save = start.elapsed();
        let start = std::time::Instant::now();
        let mut disk = DiskDependencyIndex::open(&path).unwrap();
        let open = start.elapsed();
        let start = std::time::Instant::now();
        let affected = disk.affected_by_many([textures[0]]).unwrap();
        let query = start.elapsed();
        assert_eq!(affected, registry.affected_by(textures[0]).unwrap());
        assert_ne!(staged.affected_by(textures[0]).unwrap(), affected);
        eprintln!("250,000 assets, layered textures/materials/models: build {build:?}, snapshot {snapshot:?}, 128 edits {edits:?}, export {save:?}, open {open:?}, {} affected in {query:?}, {} bytes", affected.len(), std::fs::metadata(&path).unwrap().len());
        drop(disk);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[ignore = "Synthetic dependency snapshot benchmark, run in release mode"]
    fn disk_dependency_query_benchmark() {
        let path =
            std::env::temp_dir().join(format!("gana-disk-graph-bench-{}", std::process::id()));
        let mut registry = AssetRegistry::default();
        let ids: Vec<_> = (0..50_000)
            .map(|i| registry.register(&format!("assets/{i}.dat")).unwrap())
            .collect();
        for i in 0..ids.len() {
            if i % 10 != 0 {
                registry
                    .set_dependencies(ids[i], &[ids[i - i % 10]])
                    .unwrap();
            }
        }
        let start = std::time::Instant::now();
        registry.save_dependency_index(&path).unwrap();
        let write = start.elapsed();
        let start = std::time::Instant::now();
        let mut disk = DiskDependencyIndex::open(&path).unwrap();
        let open = start.elapsed();
        let start = std::time::Instant::now();
        for i in 0..100 {
            assert_eq!(disk.affected_by_many([ids[i * 10]]).unwrap().len(), 10);
        }
        let disk_queries = start.elapsed();
        let start = std::time::Instant::now();
        for i in 0..100 {
            assert_eq!(registry.affected_by(ids[i * 10]).unwrap().len(), 10);
        }
        let memory_queries = start.elapsed();
        eprintln!("50,000 assets, 45,000 edges, {} bytes, write {write:?}, open {open:?}, 100 disk queries {disk_queries:?}, memory {memory_queries:?}", std::fs::metadata(&path).unwrap().len());
        drop(disk);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn disk_queries_match_registry_and_reject_invalid_files() {
        let dir =
            std::env::temp_dir().join(format!("gana-dependency-index-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("graph.gana-dependencies");
        let mut registry = AssetRegistry::default();
        let ids: Vec<_> = (0..1500)
            .map(|i| registry.register(&format!("assets/{i}.dat")).unwrap())
            .collect();
        for i in 2..ids.len() {
            registry
                .set_dependencies(ids[i], &[ids[i / 2], ids[i / 3]])
                .unwrap();
        }
        registry.save_dependency_index(&path).unwrap();
        let mut disk = DiskDependencyIndex::open(&path).unwrap();
        for &id in &[ids[0], ids[1], ids[18], ids[400], ids[1499]] {
            assert_eq!(disk.source(id).unwrap(), registry.assets()[&id].source());
            assert_eq!(
                disk.find(&registry.assets()[&id].source().to_uppercase())
                    .unwrap(),
                Some(id)
            );
            assert_eq!(
                disk.dependencies(id)
                    .unwrap()
                    .into_iter()
                    .collect::<BTreeSet<_>>(),
                *registry.assets()[&id].dependencies()
            );
            assert_eq!(
                disk.affected_by_many([id, ids[1499]]).unwrap(),
                registry.affected_by_many([id, ids[1499]]).unwrap()
            );
        }
        assert_eq!(disk.find("assets/missing.dat").unwrap(), None);
        assert!(disk.find("../escape").is_err());
        assert!(disk
            .affected_by_many([AssetId::from_value(99999).unwrap()])
            .is_err());
        drop(disk);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.truncate(bytes.len() - 1);
        std::fs::write(&path, bytes).unwrap();
        assert!(DiskDependencyIndex::open(&path).is_err());
        registry.save_dependency_index(&path).unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[HEADER as usize..HEADER as usize + 8].fill(0);
        std::fs::write(&path, bytes).unwrap();
        assert!(DiskDependencyIndex::open(&path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
