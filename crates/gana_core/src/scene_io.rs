//! Versioned scene text format. Object names are UTF-8 encoded as hex so each
//! object occupies one unambiguous line.

use crate::{mesh_io, AssetSource, Scene, SceneLighting, SceneObject, ShadowQuality, Transform};
use std::fmt::Write;
use std::io::{Read, Write as IoWrite};
use std::path::Path;

const HEADER: &str = "gana-scene 53";
pub const MAX_SCENE_LOCALIZATION_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_SCENE_CINEMATIC_BYTES: usize = 1024 * 1024;
const MAX_VISUAL_GRAPH_BYTES: usize = 64 * 1024;
pub const MAX_VISUAL_UI_BYTES: usize = 4 * 1024 * 1024;
/// Historical inline scene threshold, retained for comparison in diagnostics.
pub const LEGACY_INLINE_SCENE_BYTES: usize = 32 * 1024 * 1024;

const MAX_BUNDLE_MESH_DOCUMENT_BYTES: usize = 256 * 1024 * 1024;
const MESH_ZLIB_MAGIC: &[u8; 8] = b"GANAMSH1";

fn mesh_payload(document: &str) -> Vec<u8> {
    if document.len() < 4096 {
        return document.as_bytes().to_vec();
    }
    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(document.as_bytes(), 1);
    if compressed.len().saturating_add(16) >= document.len() {
        return document.as_bytes().to_vec();
    }
    let mut payload = Vec::with_capacity(16 + compressed.len());
    payload.extend_from_slice(MESH_ZLIB_MAGIC);
    payload.extend_from_slice(&(document.len() as u64).to_le_bytes());
    payload.extend_from_slice(&compressed);
    payload
}

fn read_mesh_document(path: &Path) -> Result<String, String> {
    read_mesh_document_cancellable(path, &|| false)
}

fn read_mesh_document_cancellable(
    path: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, String> {
    let metadata = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !metadata.file_type().is_file() || metadata.len() > MAX_BUNDLE_MESH_DOCUMENT_BYTES as u64 {
        return Err("Invalid external mesh file".into());
    }
    let mut payload = Vec::new();
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut chunk = [0u8; 64 * 1024];
    loop {
        if cancelled() {
            return Err("Bundle mesh loading cancelled".into());
        }
        let count = file.read(&mut chunk).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        if count > MAX_BUNDLE_MESH_DOCUMENT_BYTES - payload.len() {
            return Err("External mesh file exceeds its size limit".into());
        }
        payload.extend_from_slice(&chunk[..count]);
    }
    if payload.len() > MAX_BUNDLE_MESH_DOCUMENT_BYTES {
        return Err("External mesh file exceeds its size limit".into());
    }
    let document = if payload.starts_with(MESH_ZLIB_MAGIC) {
        let length = payload.get(8..16).ok_or("Truncated mesh payload header")?;
        let length = u64::from_le_bytes(length.try_into().unwrap());
        if length == 0 || length > MAX_BUNDLE_MESH_DOCUMENT_BYTES as u64 {
            return Err("Invalid decoded mesh document size".into());
        }
        let decoded = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(
            &payload[16..],
            length as usize,
        )
        .map_err(|_| "Invalid compressed mesh document")?;
        if decoded.len() != length as usize {
            return Err("Decoded mesh document size mismatch".into());
        }
        decoded
    } else {
        payload
    };
    String::from_utf8(document).map_err(|e| e.to_string())
}

fn mesh_document_name(id: u64, fingerprint: u64) -> String {
    format!("mesh-{id}-{fingerprint}.gana-mesh")
}

fn external_mesh_reference(line: &str) -> Result<(u64, u64), String> {
    let fields: Vec<_> = line.split_whitespace().collect();
    let ["mesh-external", id, fingerprint] = fields.as_slice() else {
        return Err("Invalid external mesh reference".into());
    };
    Ok((
        id.parse().map_err(|_| "Invalid external mesh identity")?,
        fingerprint
            .parse()
            .map_err(|_| "Invalid external mesh fingerprint")?,
    ))
}

fn mesh_document(asset: &crate::MeshAsset) -> Result<String, String> {
    let mut document = String::new();
    mesh_io::encode(asset, &mut document)?;
    if document.len() > MAX_BUNDLE_MESH_DOCUMENT_BYTES {
        return Err(format!(
            "Mesh {} exceeds the bundle document limit",
            asset.id
        ));
    }
    Ok(document)
}

fn read_external_mesh(
    directory: &Path,
    id: u64,
    fingerprint: u64,
) -> Result<crate::MeshAsset, String> {
    read_external_mesh_cancellable(directory, id, fingerprint, &|| false)
}

fn read_external_mesh_cancellable(
    directory: &Path,
    id: u64,
    fingerprint: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<crate::MeshAsset, String> {
    let path = directory.join(mesh_document_name(id, fingerprint));
    let document = read_mesh_document_cancellable(&path, cancelled)?;
    if cancelled() {
        return Err("Bundle mesh loading cancelled".into());
    }
    if terrain_document_fingerprint(&document) != fingerprint {
        return Err("External mesh document fingerprint mismatch".into());
    }
    let mut lines = document.lines();
    let header = lines.next().ok_or("Empty external mesh document")?;
    let asset = mesh_io::decode(header, &mut lines, 60)?;
    if asset.id != id || lines.next().is_some() {
        return Err("External mesh identity or document length mismatch".into());
    }
    Ok(asset)
}

fn write_external_mesh(
    directory: &Path,
    asset: &crate::MeshAsset,
    fingerprint: u64,
) -> Result<(), String> {
    let document = mesh_document(asset)?;
    if terrain_document_fingerprint(&document) != fingerprint {
        return Err("Mesh changed while preparing bundle".into());
    }
    let path = directory.join(mesh_document_name(asset.id, fingerprint));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(mut file) => {
            let payload = mesh_payload(&document);
            let result = file.write_all(&payload).and_then(|()| file.sync_all());
            drop(file);
            if let Err(error) = result {
                let _ = std::fs::remove_file(path);
                return Err(error.to_string());
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let existing = read_mesh_document(&path)?;
            if existing != document {
                return Err("Mesh document name conflict".into());
            }
        }
        Err(error) => return Err(error.to_string()),
    }
    Ok(())
}

/// The exact text bytes contributed by one mesh record or terrain mesh reference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbeddedMeshSize {
    pub id: u64,
    pub name: String,
    pub bytes: usize,
    /// Embedded mesh texture records are included in `bytes`. Terrain textures
    /// are counted in the terrain record instead.
    pub texture_bytes: usize,
}

/// Exact serialized bytes for a terrain record, separate from its generated mesh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbeddedTerrainSize {
    pub mesh: u64,
    pub width: usize,
    pub depth: usize,
    pub bytes: usize,
    /// Encoded height values and any run tag, excluding the record header.
    pub height_bytes: usize,
    /// Paint tag and encoded weights.
    pub paint_bytes: usize,
    /// Layer tags, tiling and encoded texture data.
    pub layer_bytes: usize,
}

/// Store the identity and name of a mesh derived exactly from a terrain field.
fn encode_terrain_mesh_reference(asset: &crate::MeshAsset, out: &mut String) -> Result<(), String> {
    write!(out, "terrain-mesh {} ", asset.id).map_err(|e| e.to_string())?;
    for byte in asset.name.bytes() {
        write!(out, "{byte:02x}").map_err(|e| e.to_string())?;
    }
    out.push('\n');
    Ok(())
}

/// Measure terrain records even when the complete scene exceeds the save cap.
/// The associated generated meshes are reported by `embedded_mesh_sizes`.
pub fn embedded_terrain_sizes(scene: &Scene) -> Result<Vec<EmbeddedTerrainSize>, String> {
    let mut scratch = String::new();
    let mut sizes = Vec::with_capacity(scene.terrains.len());
    for terrain in &scene.terrains {
        scratch.clear();
        let [height_bytes, paint_bytes, layer_bytes] = terrain.encode_measured(&mut scratch)?;
        let (width, depth, _) = terrain.field.dimensions();
        sizes.push(EmbeddedTerrainSize {
            mesh: terrain.mesh,
            width,
            depth,
            bytes: scratch.len(),
            height_bytes,
            paint_bytes,
            layer_bytes,
        });
    }
    Ok(sizes)
}

/// This can be used even when the complete scene exceeds the save limit.
/// It allocates a temporary buffer as large as the largest encoded mesh.
pub fn embedded_mesh_sizes(scene: &Scene) -> Result<Vec<EmbeddedMeshSize>, String> {
    let mut scratch = String::new();
    let mut sizes = Vec::with_capacity(scene.assets.len());
    for asset in &scene.assets {
        scratch.clear();
        let texture_bytes = if scene.terrain(asset.id).is_some() {
            encode_terrain_mesh_reference(asset, &mut scratch)?;
            0
        } else {
            mesh_io::encode_with_texture_bytes(asset, &mut scratch)?
        };
        sizes.push(EmbeddedMeshSize {
            id: asset.id,
            name: asset.name.clone(),
            bytes: scratch.len(),
            texture_bytes,
        });
    }
    Ok(sizes)
}

fn validate_scene_localization(text: &str) -> Result<(), String> {
    if text.len() > MAX_SCENE_LOCALIZATION_BYTES
        || !text.is_ascii()
        || text.lines().next() != Some("gana-localization 1")
    {
        return Err("Invalid scene localization".into());
    }
    Ok(())
}

fn validate_scene_cinematic(text: &str) -> Result<(), String> {
    if text.len() > MAX_SCENE_CINEMATIC_BYTES
        || !text.is_ascii()
        || text.lines().next() != Some("gana-cinematic 1")
    {
        return Err("Invalid scene cinematic".into());
    }
    Ok(())
}

fn validate_visual_graph(text: &str) -> Result<(), String> {
    if text.len() > MAX_VISUAL_GRAPH_BYTES
        || !text.is_ascii()
        || text.lines().next() != Some("gana-graph 1")
    {
        return Err("Invalid scene visual graph".into());
    }
    Ok(())
}

fn validate_visual_ui(text: &str) -> Result<(), String> {
    if text.len() > MAX_VISUAL_UI_BYTES
        || !text.is_ascii()
        || !matches!(text.lines().next(), Some("gana-ui 1" | "gana-ui 2"))
    {
        return Err("Invalid scene UI document".into());
    }
    Ok(())
}

/// Read a scene file in chunks without a fixed aggregate byte ceiling.
/// The current scene decoder still materializes the document and scene in memory.
pub fn read_scene_text(path: &Path) -> Result<String, String> {
    read_scene_text_cancellable(path, &|| false)
}

/// Read a scene file with cooperative cancellation and fallible buffer growth.
pub fn read_scene_text_cancellable(
    path: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Scene path is not a regular file".into());
    }
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    loop {
        if cancelled() {
            return Err("Scene read cancelled".into());
        }
        let count = file.read(&mut chunk).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        bytes
            .try_reserve(count)
            .map_err(|_| "Insufficient memory for scene document")?;
        bytes.extend_from_slice(&chunk[..count]);
    }
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

/// Load either an inline scene file or a scene bundle directory.
pub fn load_scene(path: &Path) -> Result<Scene, String> {
    if path.is_dir() {
        load_bundle(path)
    } else {
        decode(&read_scene_text(path)?)
    }
}

/// Write beside the destination and replace it only after the new data is complete.
pub fn save(path: &Path, scene: &Scene) -> Result<(), String> {
    let data = encode(scene)?;
    save_text(path, &data)
}

fn terrain_document_fingerprint(document: &str) -> u64 {
    document.bytes().fold(0xcbf29ce484222325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    })
}

fn terrain_document_name(id: u64, fingerprint: u64) -> String {
    format!("terrain-{id}-{fingerprint}.gana-terrain")
}

fn external_terrain_reference(line: &str) -> Result<(u64, u64), String> {
    let fields: Vec<_> = line.split_whitespace().collect();
    let ["terrain-external", id, fingerprint] = fields.as_slice() else {
        return Err("Invalid external terrain reference".into());
    };
    Ok((
        id.parse()
            .map_err(|_| "Invalid external terrain reference")?,
        fingerprint
            .parse()
            .map_err(|_| "Invalid external terrain reference")?,
    ))
}

fn read_external_terrain(
    directory: &Path,
    id: u64,
    fingerprint: u64,
) -> Result<(crate::TerrainAsset, usize), String> {
    read_external_terrain_cancellable(directory, id, fingerprint, &|| false)
}

fn read_external_terrain_cancellable(
    directory: &Path,
    id: u64,
    fingerprint: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<(crate::TerrainAsset, usize), String> {
    let path = directory.join(terrain_document_name(id, fingerprint));
    let metadata = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    if !metadata.file_type().is_file()
        || metadata.len() > crate::TerrainAsset::MAX_DOCUMENT_BYTES as u64
    {
        return Err("Invalid external terrain file".into());
    }
    let mut file = std::fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(crate::TerrainAsset::MAX_DOCUMENT_BYTES as u64 + 1);
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    loop {
        if cancelled() {
            return Err("Terrain document read cancelled".into());
        }
        let count = file.read(&mut chunk).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
    let document = String::from_utf8(bytes).map_err(|e| e.to_string())?;
    if document.len() > crate::TerrainAsset::MAX_DOCUMENT_BYTES
        || terrain_document_fingerprint(&document) != fingerprint
    {
        return Err("External terrain document fingerprint mismatch".into());
    }
    let terrain = crate::TerrainAsset::decode_document(&document)?;
    if terrain.mesh != id {
        return Err("External terrain mesh identity mismatch".into());
    }
    Ok((terrain, document.len()))
}

/// A snapshot of a bundle's terrain references. Documents are decoded individually.
/// Retain the bundle directory and its immutable revisions while readers are active.
#[derive(Clone)]
pub struct BundleTerrainReader {
    directory: std::path::PathBuf,
    references: std::collections::BTreeMap<u64, (u64, u64)>,
}

/// A terrain revision and its serialized size at snapshot time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BundleTerrainEntry {
    pub mesh: u64,
    pub fingerprint: u64,
    pub serialized_bytes: u64,
}

/// A terrain document verified against a bundle reference. Its contents cannot
/// be modified independently of the captured revision.
#[derive(Clone)]
pub struct VerifiedBundleTerrain {
    entry: BundleTerrainEntry,
    terrain: crate::TerrainAsset,
}

/// An immutable external mesh revision referenced by a bundle manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BundleMeshEntry {
    pub mesh: u64,
    pub fingerprint: u64,
    pub serialized_bytes: u64,
}

/// A decoded mesh whose identity and document fingerprint have been checked.
#[derive(Clone)]
pub struct VerifiedBundleMesh {
    entry: BundleMeshEntry,
    asset: crate::MeshAsset,
}

impl VerifiedBundleMesh {
    pub fn entry(&self) -> BundleMeshEntry {
        self.entry
    }
    pub fn asset(&self) -> &crate::MeshAsset {
        &self.asset
    }
}

/// Read individual mesh revisions from one captured bundle manifest.
#[derive(Clone)]
pub struct BundleMeshReader {
    directory: std::path::PathBuf,
    entries: std::collections::BTreeMap<u64, BundleMeshEntry>,
}

impl BundleMeshReader {
    pub fn open(directory: &Path) -> Result<Self, String> {
        let manifest = read_bundle_manifest(directory)?;
        Self::from_manifest(directory, &manifest)
    }

    fn from_manifest(directory: &Path, manifest: &str) -> Result<Self, String> {
        let directory = directory.canonicalize().map_err(|e| e.to_string())?;
        let sizes = bundle_mesh_reference_sizes(&directory, manifest)?;
        let mut entries = std::collections::BTreeMap::new();
        for line in manifest
            .lines()
            .filter(|line| line.starts_with("mesh-external "))
        {
            let (mesh, fingerprint) = external_mesh_reference(line)?;
            let serialized_bytes = *sizes
                .get(&mesh_document_name(mesh, fingerprint))
                .ok_or("Missing external mesh")?;
            entries.insert(
                mesh,
                BundleMeshEntry {
                    mesh,
                    fingerprint,
                    serialized_bytes,
                },
            );
        }
        Ok(Self { directory, entries })
    }

    pub fn entries(&self) -> impl ExactSizeIterator<Item = BundleMeshEntry> + '_ {
        self.entries.values().copied()
    }

    pub fn load_verified(&self, id: u64) -> Result<VerifiedBundleMesh, String> {
        self.load_verified_cancellable(id, &|| false)
    }

    pub fn load_verified_cancellable(
        &self,
        id: u64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<VerifiedBundleMesh, String> {
        let entry = *self.entries.get(&id).ok_or("Mesh not found in bundle")?;
        let path = self
            .directory
            .join(mesh_document_name(id, entry.fingerprint));
        let size = std::fs::symlink_metadata(&path)
            .map_err(|e| e.to_string())?
            .len();
        if size != entry.serialized_bytes {
            return Err("Mesh document changed size".into());
        }
        let asset =
            read_external_mesh_cancellable(&self.directory, id, entry.fingerprint, cancelled)?;
        if cancelled() {
            return Err("Bundle mesh loading cancelled".into());
        }
        if std::fs::symlink_metadata(&path)
            .map_err(|e| e.to_string())?
            .len()
            != size
        {
            return Err("Mesh document changed size".into());
        }
        Ok(VerifiedBundleMesh { entry, asset })
    }
}

impl VerifiedBundleTerrain {
    pub fn entry(&self) -> BundleTerrainEntry {
        self.entry
    }
    pub fn terrain(&self) -> &crate::TerrainAsset {
        &self.terrain
    }
}

impl BundleTerrainReader {
    pub fn open(directory: &Path) -> Result<Self, String> {
        Self::open_cancellable(directory, &|| false)
    }

    /// Open a snapshot with cancellation checks during manifest reads.
    pub fn open_cancellable(
        directory: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self, String> {
        let manifest = read_bundle_manifest_cancellable(directory, cancelled)?;
        let reader = Self::from_manifest(directory, &manifest)?;
        if cancelled() {
            return Err("Bundle terrain loading cancelled".into());
        }
        Ok(reader)
    }

    fn from_manifest(directory: &Path, manifest: &str) -> Result<Self, String> {
        let directory = directory.canonicalize().map_err(|e| e.to_string())?;
        let sizes = bundle_reference_sizes(&directory, manifest)?;
        let references = manifest
            .lines()
            .filter(|line| line.starts_with("terrain-external "))
            .map(|line| {
                let (id, fingerprint) = external_terrain_reference(line)?;
                let size = *sizes
                    .get(&terrain_document_name(id, fingerprint))
                    .ok_or("Missing external terrain file")?;
                Ok((id, (fingerprint, size)))
            })
            .collect::<Result<_, String>>()?;
        Ok(Self {
            directory,
            references,
        })
    }

    pub fn terrain_ids(&self) -> impl ExactSizeIterator<Item = u64> + '_ {
        self.references.keys().copied()
    }

    pub fn entries(&self) -> impl ExactSizeIterator<Item = BundleTerrainEntry> + '_ {
        self.references.iter().map(
            |(&mesh, &(fingerprint, serialized_bytes))| BundleTerrainEntry {
                mesh,
                fingerprint,
                serialized_bytes,
            },
        )
    }

    /// Read and validate only the requested document, using the captured revision.
    pub fn load(&self, id: u64) -> Result<crate::TerrainAsset, String> {
        self.load_with_size(id).map(|(terrain, _)| terrain)
    }

    /// Load a revision that can safely be reused by another matching snapshot.
    pub fn load_verified_cancellable(
        &self,
        id: u64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<VerifiedBundleTerrain, String> {
        let &(fingerprint, serialized_bytes) =
            self.references.get(&id).ok_or("Terrain mesh not found")?;
        let (terrain, actual) = self.load_with_size_cancellable(id, cancelled)?;
        if actual as u64 != serialized_bytes {
            return Err("Terrain document size changed".into());
        }
        Ok(VerifiedBundleTerrain {
            entry: BundleTerrainEntry {
                mesh: id,
                fingerprint,
                serialized_bytes,
            },
            terrain,
        })
    }

    /// Return actual bytes read so callers can reconcile a preflight budget.
    pub fn load_with_size(&self, id: u64) -> Result<(crate::TerrainAsset, usize), String> {
        self.load_with_size_cancellable(id, &|| false)
    }

    /// Cancellation is checked between bounded reads. Decoding is not interruptible.
    pub fn load_with_size_cancellable(
        &self,
        id: u64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(crate::TerrainAsset, usize), String> {
        let &(fingerprint, _) = self.references.get(&id).ok_or("Terrain mesh not found")?;
        read_external_terrain_cancellable(&self.directory, id, fingerprint, cancelled)
    }
}

/// Bounded, synchronous document staging for a single immutable manifest snapshot.
/// Call `step` from an IO worker when blocking reads must stay off the frame thread.
pub struct BundleSceneLoad {
    manifest: String,
    reader: BundleTerrainReader,
    pending: std::collections::VecDeque<BundleTerrainEntry>,
    loaded: std::collections::HashMap<u64, (crate::TerrainAsset, usize)>,
    pending_meshes: std::collections::VecDeque<(u64, u64, u64)>,
    loaded_meshes: std::collections::HashMap<u64, (crate::MeshAsset, u64)>,
    mesh_reader: BundleMeshReader,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BundleLoadStep {
    pub documents_read: usize,
    pub bytes_read: u64,
    pub remaining: usize,
    /// Size of the next document when the byte budget prevented further progress.
    pub next_required_bytes: Option<u64>,
}

impl BundleSceneLoad {
    pub fn open(directory: &Path) -> Result<Self, String> {
        Self::open_cancellable(directory, &|| false)
    }

    /// Check cancellation while reading the manifest. Document reads happen in `step`.
    pub fn open_cancellable(
        directory: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self, String> {
        let manifest = read_bundle_manifest_cancellable(directory, cancelled)?;
        if cancelled() {
            return Err("Bundle terrain loading cancelled".into());
        }
        let reader = BundleTerrainReader::from_manifest(directory, &manifest)?;
        let mesh_reader = BundleMeshReader::from_manifest(directory, &manifest)?;
        let pending = reader.entries().collect();
        let mesh_entries: std::collections::HashMap<_, _> =
            mesh_reader.entries().map(|e| (e.mesh, e)).collect();
        let pending_meshes = manifest
            .lines()
            .filter(|line| line.starts_with("mesh-external "))
            .map(|line| {
                let (id, fingerprint) = external_mesh_reference(line)?;
                let entry = mesh_entries.get(&id).ok_or("Missing external mesh")?;
                Ok((id, fingerprint, entry.serialized_bytes))
            })
            .collect::<Result<_, String>>()?;
        Ok(Self {
            manifest,
            reader,
            pending,
            loaded: std::collections::HashMap::new(),
            pending_meshes,
            loaded_meshes: std::collections::HashMap::new(),
            mesh_reader,
        })
    }

    /// Reader for the exact manifest captured by this staging session.
    pub fn mesh_reader(&self) -> &BundleMeshReader {
        &self.mesh_reader
    }

    /// Pending external mesh revisions in staging order.
    pub fn pending_mesh_entries(&self) -> impl ExactSizeIterator<Item = BundleMeshEntry> + '_ {
        self.pending_meshes
            .iter()
            .map(|&(mesh, fingerprint, serialized_bytes)| BundleMeshEntry {
                mesh,
                fingerprint,
                serialized_bytes,
            })
    }

    /// Stage verified revisions from this manifest atomically. No files are read.
    pub fn stage_verified_meshes(
        &mut self,
        documents: &[&VerifiedBundleMesh],
    ) -> Result<(), String> {
        let pending: std::collections::HashMap<_, _> = self
            .pending_mesh_entries()
            .map(|entry| (entry.mesh, entry))
            .collect();
        let mut seen = std::collections::HashSet::new();
        for document in documents {
            let entry = document.entry();
            if !seen.insert(entry.mesh) || pending.get(&entry.mesh) != Some(&entry) {
                return Err("Verified mesh does not match a pending revision".into());
            }
        }
        for document in documents {
            let entry = document.entry();
            self.loaded_meshes.insert(
                entry.mesh,
                (document.asset().clone(), entry.serialized_bytes),
            );
        }
        self.pending_meshes.retain(|(id, _, _)| !seen.contains(id));
        Ok(())
    }

    /// Move pending documents to the front in the supplied order. Unlisted
    /// documents retain their relative order. Invalid requests change nothing.
    pub fn prioritize(&mut self, ids: &[u64]) -> Result<(), String> {
        let entries: std::collections::HashMap<_, _> =
            self.pending.iter().map(|e| (e.mesh, *e)).collect();
        let mut seen = std::collections::HashSet::new();
        let mut ordered = std::collections::VecDeque::new();
        for &id in ids {
            if !seen.insert(id) {
                return Err("Duplicate terrain priority".into());
            }
            ordered.push_back(*entries.get(&id).ok_or("Terrain is not pending")?);
        }
        ordered.extend(
            self.pending
                .iter()
                .filter(|entry| !seen.contains(&entry.mesh))
                .copied(),
        );
        self.pending = ordered;
        Ok(())
    }

    /// Reuse verified resident revisions without reading their files again.
    /// All entries must match this snapshot and still be pending. Failure leaves
    /// the staging state unchanged. Terrain backing storage is shared on clone.
    pub fn stage_verified(&mut self, documents: &[&VerifiedBundleTerrain]) -> Result<(), String> {
        let pending: std::collections::HashMap<_, _> =
            self.pending.iter().map(|e| (e.mesh, *e)).collect();
        let mut seen = std::collections::HashSet::new();
        for document in documents {
            let entry = document.entry();
            if !seen.insert(entry.mesh) || pending.get(&entry.mesh) != Some(&entry) {
                return Err("Verified terrain does not match a pending revision".into());
            }
        }
        for document in documents {
            let entry = document.entry();
            self.loaded.insert(
                entry.mesh,
                (document.terrain().clone(), entry.serialized_bytes as usize),
            );
        }
        self.pending.retain(|entry| !seen.contains(&entry.mesh));
        Ok(())
    }

    /// Read up to both limits. Failed steps leave the staging state unchanged.
    pub fn step(&mut self, max_documents: usize, max_bytes: u64) -> Result<BundleLoadStep, String> {
        self.step_cancellable(max_documents, max_bytes, &|| false)
    }

    /// A cancelled step discards all documents staged by that step.
    pub fn step_cancellable(
        &mut self,
        max_documents: usize,
        max_bytes: u64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<BundleLoadStep, String> {
        if max_documents == 0 || max_bytes == 0 {
            return Err("Invalid bundle load budget".into());
        }
        let mut staged = Vec::new();
        let mut staged_meshes = Vec::new();
        let mut bytes = 0u64;
        for entry in self.pending.iter().take(max_documents) {
            if cancelled() {
                return Err("Bundle terrain loading cancelled".into());
            }
            if entry.serialized_bytes > max_bytes - bytes {
                break;
            }
            let (terrain, actual) = self
                .reader
                .load_with_size_cancellable(entry.mesh, cancelled)?;
            let actual = actual as u64;
            if actual > max_bytes - bytes {
                return Err("Terrain document changed size during staging".into());
            }
            bytes += actual;
            staged.push((entry.mesh, terrain, actual as usize));
        }
        // Terrain has priority. Meshes use the remaining document and byte budget.
        if staged.len() == self.pending.len() {
            for &(id, fingerprint, size) in self
                .pending_meshes
                .iter()
                .take(max_documents - staged.len())
            {
                if cancelled() {
                    return Err("Bundle mesh loading cancelled".into());
                }
                if size > max_bytes - bytes {
                    break;
                }
                let path = self
                    .reader
                    .directory
                    .join(mesh_document_name(id, fingerprint));
                if std::fs::symlink_metadata(&path)
                    .map_err(|e| e.to_string())?
                    .len()
                    != size
                {
                    return Err("Mesh document changed size during staging".into());
                }
                let mesh = read_external_mesh_cancellable(
                    &self.reader.directory,
                    id,
                    fingerprint,
                    cancelled,
                )?;
                bytes += size;
                staged_meshes.push((id, mesh, size));
            }
        }
        if cancelled() {
            return Err("Bundle document loading cancelled".into());
        }
        let count = staged.len() + staged_meshes.len();
        for (id, terrain, actual) in staged {
            self.pending.pop_front();
            self.loaded.insert(id, (terrain, actual));
        }
        for (id, mesh, size) in staged_meshes {
            self.pending_meshes.pop_front();
            self.loaded_meshes.insert(id, (mesh, size));
        }
        let next_size = self
            .pending
            .front()
            .map(|entry| entry.serialized_bytes)
            .or_else(|| self.pending_meshes.front().map(|entry| entry.2));
        Ok(BundleLoadStep {
            documents_read: count,
            bytes_read: bytes,
            remaining: self.pending.len() + self.pending_meshes.len(),
            next_required_bytes: next_size.filter(|_| count < max_documents),
        })
    }

    /// Assemble and validate the scene once all terrain and mesh documents are staged.
    pub fn finish(self) -> Result<Scene, String> {
        self.finish_with_size().map(|(scene, _)| scene)
    }

    /// Include the captured manifest and actual verified document bytes.
    pub fn finish_with_size(mut self) -> Result<(Scene, u64), String> {
        if !self.pending.is_empty() || !self.pending_meshes.is_empty() {
            return Err("Bundle document loading is incomplete".into());
        }
        let mesh_bytes = self.loaded_meshes.values().try_fold(0u64, |n, (_, size)| {
            n.checked_add(*size).ok_or("Mesh bundle size overflow")
        })?;
        let size = self
            .loaded
            .values()
            .try_fold(self.manifest.len() as u64, |total, (_, bytes)| {
                total
                    .checked_add(*bytes as u64)
                    .ok_or("Terrain bundle exceeds its budget")
            })?
            .checked_add(mesh_bytes)
            .ok_or("Bundle size overflow")?;
        decode_with_terrains(
            &self.manifest,
            Some(&self.reader.directory),
            Some(&mut self.loaded),
            Some(&mut self.loaded_meshes),
        )
        .map(|(scene, _)| (scene, size))
    }
}

fn account_bundle_terrain(
    totals: &mut (usize, usize),
    bytes: usize,
    terrain: &crate::TerrainAsset,
) -> Result<(), String> {
    let (width, depth, _) = terrain.field.dimensions();
    let next_bytes = totals
        .0
        .checked_add(bytes)
        .ok_or("Terrain bundle exceeds its budget")?;
    let next_samples = totals
        .1
        .checked_add(width * depth)
        .ok_or("Terrain bundle exceeds its budget")?;

    *totals = (next_bytes, next_samples);
    Ok(())
}

/// Save a new directory containing a scene manifest and external terrain documents.
/// The destination must not exist. The manifest is written after its dependencies.
pub fn save_bundle(directory: &Path, scene: &Scene) -> Result<(), String> {
    let PreparedBundle {
        manifest,
        references,
        meshes,
        ..
    } = prepare_bundle(scene, false)?;
    std::fs::create_dir(directory).map_err(|e| e.to_string())?;
    let mut written = Vec::new();
    let result = (|| {
        for asset in &scene.assets {
            if let Some(&fingerprint) = meshes.get(&asset.id) {
                write_external_mesh(directory, asset, fingerprint)?;
                written.push(directory.join(mesh_document_name(asset.id, fingerprint)));
            }
        }
        for terrain in &scene.terrains {
            let path = directory.join(terrain_document_name(
                terrain.mesh,
                references[&terrain.mesh],
            ));
            let document = terrain.encode_document()?;
            save_text(&path, &document)?;
            written.push(path);
        }
        let path = directory.join("scene.gana-scene");
        save_text(&path, &manifest)?;
        written.push(path);
        Ok(())
    })();
    if result.is_err() {
        for path in written {
            let _ = std::fs::remove_file(path);
        }
        let _ = std::fs::remove_dir(directory);
    }
    result
}

/// Exact bytes written for a new bundle, excluding filesystem overhead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BundleEncodedSize {
    pub manifest_bytes: usize,
    pub terrain_bytes: usize,
    pub mesh_bytes: usize,
}

/// Validate and measure a bundle without writing files.
pub fn bundle_encoded_size(scene: &Scene) -> Result<BundleEncodedSize, String> {
    let PreparedBundle {
        manifest,
        sizes: (terrain_bytes, mesh_bytes),
        ..
    } = prepare_bundle(scene, true)?;
    Ok(BundleEncodedSize {
        manifest_bytes: manifest.len(),
        terrain_bytes,
        mesh_bytes,
    })
}

struct PreparedBundle {
    manifest: String,
    references: std::collections::HashMap<u64, u64>,
    meshes: std::collections::HashMap<u64, u64>,
    sizes: (usize, usize),
}

fn prepare_bundle(scene: &Scene, measure_mesh_bytes: bool) -> Result<PreparedBundle, String> {
    let mut references = std::collections::HashMap::new();
    let mut totals = (0, 0);
    for terrain in &scene.terrains {
        let document = terrain.encode_document()?;
        account_bundle_terrain(&mut totals, document.len(), terrain)?;
        if references
            .insert(terrain.mesh, terrain_document_fingerprint(&document))
            .is_some()
        {
            return Err("Duplicate terrain asset".into());
        }
    }
    let mut meshes = std::collections::HashMap::new();
    let mut mesh_bytes = 0usize;
    let terrain_meshes: std::collections::HashSet<_> =
        scene.terrains.iter().map(|t| t.mesh).collect();
    for asset in &scene.assets {
        if terrain_meshes.contains(&asset.id) {
            continue;
        }
        let document = mesh_document(asset)?;
        if measure_mesh_bytes {
            mesh_bytes = mesh_bytes
                .checked_add(mesh_payload(&document).len())
                .ok_or("Mesh bundle size overflow")?;
        }
        if meshes
            .insert(asset.id, terrain_document_fingerprint(&document))
            .is_some()
        {
            return Err("Duplicate external mesh".into());
        }
    }
    Ok(PreparedBundle {
        manifest: encode_with_terrain_refs(scene, Some(&references), Some(&meshes))?,
        references,
        meshes,
        sizes: (totals.0, mesh_bytes),
    })
}

/// Update an existing bundle. Terrain files are immutable and the manifest is
/// replaced last. Old documents remain available to readers of the old manifest.
/// Callers must serialize writers to the same directory.
pub fn update_bundle(directory: &Path, scene: &Scene) -> Result<(), String> {
    let metadata = std::fs::symlink_metadata(directory).map_err(|e| e.to_string())?;
    if !metadata.file_type().is_dir() {
        return Err("Invalid scene bundle directory".into());
    }
    // Reject an incomplete or unrelated destination before changing it.
    load_bundle(directory)?;
    let PreparedBundle {
        manifest,
        references,
        meshes,
        ..
    } = prepare_bundle(scene, false)?;
    for asset in &scene.assets {
        if let Some(&fingerprint) = meshes.get(&asset.id) {
            write_external_mesh(directory, asset, fingerprint)?;
        }
    }
    for terrain in &scene.terrains {
        let path = directory.join(terrain_document_name(
            terrain.mesh,
            references[&terrain.mesh],
        ));
        let document = terrain.encode_document()?;
        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let metadata = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
                if !metadata.file_type().is_file() || metadata.len() != document.len() as u64 {
                    return Err("Terrain document name conflicts with existing file".into());
                }
                let mut existing = String::new();
                std::fs::File::open(&path)
                    .map_err(|e| e.to_string())?
                    .take(crate::TerrainAsset::MAX_DOCUMENT_BYTES as u64 + 1)
                    .read_to_string(&mut existing)
                    .map_err(|e| e.to_string())?;
                if existing != document {
                    return Err("Terrain document name conflicts with existing file".into());
                }
                continue;
            }
            Err(error) => return Err(error.to_string()),
        };
        let result = file
            .write_all(document.as_bytes())
            .and_then(|()| file.sync_all());
        drop(file);
        if let Err(error) = result {
            let _ = std::fs::remove_file(&path);
            return Err(error.to_string());
        }
    }
    save_text(&directory.join("scene.gana-scene"), &manifest)
}

/// Load a bundle using only the terrain filenames derived from its manifest.
pub fn load_bundle(directory: &Path) -> Result<Scene, String> {
    load_bundle_with_size(directory).map(|(scene, _)| scene)
}

/// Return the actual manifest and referenced terrain bytes read from the bundle.
pub fn load_bundle_with_size(directory: &Path) -> Result<(Scene, u64), String> {
    let text = read_bundle_manifest(directory)?;
    let (scene, terrain_bytes) = decode_with_bundle(&text, Some(directory))?;
    let mesh_bytes = bundle_mesh_reference_sizes(directory, &text)?
        .values()
        .try_fold(0u64, |n, size| {
            n.checked_add(*size).ok_or("Mesh bundle size overflow")
        })?;
    let size = (text.len() as u64)
        .checked_add(terrain_bytes as u64)
        .and_then(|n| n.checked_add(mesh_bytes))
        .ok_or("Bundle size overflow")?;
    Ok((scene, size))
}

fn read_bundle_manifest(directory: &Path) -> Result<String, String> {
    read_bundle_manifest_cancellable(directory, &|| false)
}

fn read_bundle_manifest_cancellable(
    directory: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, String> {
    let path = directory.join("scene.gana-scene");
    let metadata = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    if !metadata.file_type().is_file() {
        return Err("Invalid scene bundle manifest".into());
    }
    let text = read_scene_text_cancellable(&path, cancelled)?;
    if !matches!(
        text.lines().next(),
        Some(
            "gana-scene 54"
                | "gana-scene 56"
                | "gana-scene 58"
                | "gana-scene 60"
                | "gana-scene 61"
                | "gana-scene 62"
                | "gana-scene 63"
                | "gana-scene 64"
                | "gana-scene 65"
                | "gana-scene 66"
                | "gana-scene 67"
                | "gana-scene 68"
                | "gana-scene 69"
                | "gana-scene 70"
        )
    ) {
        return Err("Unsupported scene bundle".into());
    }

    Ok(text)
}

/// Estimate serialized bytes using only documents referenced by the manifest.
/// Loading verifies actual bytes and fingerprints separately.
pub fn bundle_serialized_size(directory: &Path) -> Result<u64, String> {
    let manifest = read_bundle_manifest(directory)?;
    bundle_reference_sizes(directory, &manifest)?
        .values()
        .try_fold(manifest.len() as u64, |total, bytes| {
            total
                .checked_add(*bytes)
                .ok_or_else(|| "Terrain bundle exceeds its budget".into())
        })
}

fn bundle_reference_sizes(
    directory: &Path,
    manifest: &str,
) -> Result<std::collections::HashMap<String, u64>, String> {
    let mut ids = std::collections::HashSet::new();
    let mut sizes = std::collections::HashMap::new();
    for line in manifest
        .lines()
        .filter(|line| line.starts_with("terrain-external "))
    {
        let (id, fingerprint) = external_terrain_reference(line)?;
        if !ids.insert(id) {
            return Err("Duplicate external terrain".into());
        }
        let name = terrain_document_name(id, fingerprint);
        let metadata =
            std::fs::symlink_metadata(directory.join(&name)).map_err(|e| e.to_string())?;
        if !metadata.file_type().is_file()
            || metadata.len() > crate::TerrainAsset::MAX_DOCUMENT_BYTES as u64
        {
            return Err("Invalid external terrain file".into());
        }

        sizes.insert(name, metadata.len());
    }
    sizes.extend(bundle_mesh_reference_sizes(directory, manifest)?);
    Ok(sizes)
}

fn bundle_mesh_reference_sizes(
    directory: &Path,
    manifest: &str,
) -> Result<std::collections::HashMap<String, u64>, String> {
    let mut sizes = std::collections::HashMap::new();
    let mut ids = std::collections::HashSet::new();
    for line in manifest
        .lines()
        .filter(|line| line.starts_with("mesh-external "))
    {
        let (id, fingerprint) = external_mesh_reference(line)?;
        if !ids.insert(id) {
            return Err("Duplicate external mesh".into());
        }
        let name = mesh_document_name(id, fingerprint);
        let metadata =
            std::fs::symlink_metadata(directory.join(&name)).map_err(|e| e.to_string())?;
        if !metadata.file_type().is_file() || metadata.len() > MAX_BUNDLE_MESH_DOCUMENT_BYTES as u64
        {
            return Err("Invalid external mesh file".into());
        }
        sizes.insert(name, metadata.len());
    }
    Ok(sizes)
}

/// Disk usage of the current bundle and retained terrain revisions.
/// Unrelated entries are never opened or removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BundleInventory {
    pub manifest_bytes: u64,
    pub referenced_documents: usize,
    pub referenced_bytes: u64,
    pub retained_documents: usize,
    pub retained_bytes: u64,
    pub other_entries: usize,
}

/// Inspect directory entries against the current manifest without modifying them.
/// This is a size report, not a substitute for `load_bundle` validation.
pub fn bundle_inventory(directory: &Path) -> Result<BundleInventory, String> {
    let manifest = read_bundle_manifest(directory)?;
    let references = bundle_reference_sizes(directory, &manifest)?;
    let mut inventory = BundleInventory {
        manifest_bytes: manifest.len() as u64,
        ..BundleInventory::default()
    };
    for entry in std::fs::read_dir(directory).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            inventory.other_entries += 1;
            continue;
        };
        if name == "scene.gana-scene" {
            continue;
        }
        let metadata = std::fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
        let terrain_name = name
            .strip_prefix("terrain-")
            .and_then(|s| s.strip_suffix(".gana-terrain"))
            .and_then(|s| s.split_once('-'))
            .and_then(|(id, fingerprint)| {
                Some((id.parse::<u64>().ok()?, fingerprint.parse::<u64>().ok()?))
            })
            .is_some_and(|(id, fingerprint)| terrain_document_name(id, fingerprint) == name);
        let mesh_name = name
            .strip_prefix("mesh-")
            .and_then(|s| s.strip_suffix(".gana-mesh"))
            .and_then(|s| s.split_once('-'))
            .and_then(|(id, fingerprint)| {
                Some((id.parse::<u64>().ok()?, fingerprint.parse::<u64>().ok()?))
            })
            .is_some_and(|(id, fingerprint)| mesh_document_name(id, fingerprint) == name);
        let canonical = terrain_name || mesh_name;
        if !metadata.file_type().is_file() || !canonical {
            inventory.other_entries += 1;
        } else if references.contains_key(name) {
            inventory.referenced_documents += 1;
            inventory.referenced_bytes = inventory
                .referenced_bytes
                .checked_add(metadata.len())
                .ok_or("Bundle inventory exceeds its budget")?;
        } else {
            inventory.retained_documents += 1;
            inventory.retained_bytes = inventory
                .retained_bytes
                .checked_add(metadata.len())
                .ok_or("Bundle inventory exceeds its budget")?;
        }
    }
    if inventory.referenced_documents != references.len() {
        return Err("Missing external terrain file".into());
    }
    Ok(inventory)
}

pub fn save_text(path: &Path, data: &str) -> Result<(), String> {
    save_with(path, |file| file.write_all(data.as_bytes()))
}

/// Atomically replace a file after the writer succeeds and its data is synced.
pub fn save_with(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> Result<(), String> {
    let name = path.file_name().ok_or("Scene path has no file name")?;
    for attempt in 0..100 {
        let mut temp_name = name.to_os_string();
        temp_name.push(format!(".{}.{}.tmp", std::process::id(), attempt));
        let temp = path.with_file_name(temp_name);
        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
        {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        };
        let result = write(&mut file).and_then(|()| file.sync_all());
        drop(file);
        let result = result.and_then(|()| std::fs::rename(&temp, path));
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        return result.map_err(|e| e.to_string());
    }
    Err("Could not create a temporary file".into())
}

pub fn encode(scene: &Scene) -> Result<String, String> {
    encode_with_terrain_refs(scene, None, None)
}

fn encode_with_terrain_refs(
    scene: &Scene,
    terrain_refs: Option<&std::collections::HashMap<u64, u64>>,
    mesh_refs: Option<&std::collections::HashMap<u64, u64>>,
) -> Result<String, String> {
    scene.world_transforms()?;
    scene.organization.validate(scene)?;
    scene.validate_vegetation_bindings()?;
    scene.validate_assets()?;
    scene.validate_virtual_texture_bindings()?;
    scene.validate_terrains()?;
    scene.validate_box_colliders()?;
    scene.validate_box_distance_limits()?;
    scene.validate_box_collision_filters()?;
    scene.validate_mesh_ray_colliders()?;
    scene.validate_audio()?;
    scene.validate_particles()?;
    scene.validate_prefab_links()?;
    scene.lighting.validate()?;
    scene.post_processing.validate()?;
    if scene.point_lights.len() > crate::MAX_POINT_LIGHTS {
        return Err("Too many point lights".into());
    }
    for light in &scene.point_lights {
        light.validate()?;
    }
    if scene.spot_lights.len() > crate::MAX_SPOT_LIGHTS {
        return Err("Too many spot lights".into());
    }
    for light in &scene.spot_lights {
        light.validate()?;
    }
    let mut out = if !scene.organization.is_empty() {
        String::from("gana-scene 64\n")
    } else if !scene.virtual_texture_bindings.is_empty() {
        String::from("gana-scene 63\n")
    } else if scene.asset_sources.iter().any(|s| s.section.is_some()) {
        String::from("gana-scene 62\n")
    } else if mesh_refs.is_some() {
        String::from("gana-scene 61\n")
    } else if scene.vegetation_density.is_some() && terrain_refs.is_some() {
        String::from("gana-scene 60\n")
    } else if scene.vegetation_density.is_some() {
        String::from("gana-scene 59\n")
    } else if !scene.box_collision_filters.is_empty() && terrain_refs.is_some() {
        String::from("gana-scene 58\n")
    } else if !scene.box_collision_filters.is_empty() {
        String::from("gana-scene 57\n")
    } else if !scene.box_distance_limits.is_empty() && terrain_refs.is_some() {
        String::from("gana-scene 56\n")
    } else if !scene.box_distance_limits.is_empty() {
        String::from("gana-scene 55\n")
    } else if terrain_refs.is_some() {
        String::from("gana-scene 54\n")
    } else {
        format!("{HEADER}\n")
    };
    if scene.lighting.fog != crate::FogSettings::default() {
        let end = out.find('\n').ok_or("Invalid scene header")?;
        out.replace_range(..end, "gana-scene 65");
    }
    if scene.lighting.cloud_coverage != 0.5 {
        let end = out.find('\n').ok_or("Invalid scene header")?;
        out.replace_range(..end, "gana-scene 66");
        writeln!(&mut out, "scene-clouds {}", scene.lighting.cloud_coverage)
            .map_err(|e| e.to_string())?;
    }
    if let Some(weather) = &scene.weather {
        let end = out.find('\n').ok_or("Invalid scene header")?;
        out.replace_range(..end, "gana-scene 67");
        for key in weather.keys() {
            let w = key.weather;
            writeln!(
                &mut out,
                "weather-key {} {} {} {} {} {} {} {} {}",
                key.hour,
                w.wind[0],
                w.wind[1],
                w.wind[2],
                w.cloud,
                w.rain,
                w.snow,
                w.wetness,
                w.visibility
            )
            .map_err(|e| e.to_string())?;
        }
    }
    if let Some(probe) = scene.reflection_probe {
        probe.validate()?;
        let end = out.find('\n').ok_or("Invalid scene header")?;
        out.replace_range(..end, "gana-scene 68");
        out.push_str("scene-reflection-probe");
        for value in probe.values() {
            write!(&mut out, " {value}").map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    crate::scene_organization::encode(&scene.organization, &mut out);
    if scene.continuous_box_collisions {
        out.push_str("scene-continuous-boxes 1\n");
    }
    if scene.water_waves != crate::WaterWaves::default() {
        write!(&mut out, "water-waves {}", scene.water_waves.waves().len())
            .map_err(|e| e.to_string())?;
        for wave in scene.water_waves.waves() {
            write!(
                &mut out,
                " {} {} {} {} {} {}",
                wave.direction[0],
                wave.direction[1],
                wave.amplitude,
                wave.wavelength,
                wave.speed,
                wave.phase
            )
            .map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    if scene
        .audio_clips
        .iter()
        .any(|clip| clip.clip.stream_reference().is_some())
    {
        let end = out.find('\n').ok_or("Invalid scene header")?;
        let hashed = scene
            .audio_clips
            .iter()
            .filter_map(|clip| clip.clip.stream_reference())
            .any(|stream| stream.fingerprint.is_some());
        out.replace_range(
            ..end,
            if hashed {
                "gana-scene 70"
            } else {
                "gana-scene 69"
            },
        );
    }
    crate::scene_audio_io::encode(scene, &mut out)?;
    crate::scene_particle_io::encode(scene, &mut out)?;
    if scene.player_hud != crate::PlayerHud::default() {
        writeln!(
            &mut out,
            "player-hud {} {}",
            u8::from(scene.player_hud.crosshair),
            u8::from(scene.player_hud.interaction_prompt)
        )
        .map_err(|e| e.to_string())?;
    }
    if let Some(start) = scene.player_start {
        start.validate()?;
        let [x, y, z] = start.position;
        writeln!(
            &mut out,
            "player-start {x} {y} {z} {} {}",
            start.yaw, start.pitch
        )
        .map_err(|e| e.to_string())?;
    }
    if let Some(camera) = scene.scene_camera {
        camera.validate()?;
        let [x, y, z] = camera.position;
        writeln!(
            &mut out,
            "scene-camera {x} {y} {z} {} {}",
            camera.yaw, camera.pitch
        )
        .map_err(|e| e.to_string())?;
    }
    for binding in &scene.vegetation_mesh_bindings {
        writeln!(
            &mut out,
            "vegetation-mesh {} {}",
            binding.species, binding.mesh
        )
        .map_err(|e| e.to_string())?;
    }
    if let Some(profile) = &scene.vegetation_profile {
        let text = profile.encode()?;
        out.push_str("scene-vegetation ");
        for byte in text.bytes() {
            write!(&mut out, "{byte:02x}").map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    if let Some(density) = &scene.vegetation_density {
        out.push_str("scene-vegetation-density ");
        for byte in density.encode()?.bytes() {
            write!(&mut out, "{byte:02x}").map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    if let Some(catalog) = &scene.localization_catalog {
        validate_scene_localization(catalog)?;
        out.push_str("scene-localization ");
        for byte in catalog.bytes() {
            write!(&mut out, "{byte:02x}").map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    if let Some(timeline) = &scene.cinematic_timeline {
        validate_scene_cinematic(timeline)?;
        out.push_str("scene-cinematic ");
        for byte in timeline.bytes() {
            write!(&mut out, "{byte:02x}").map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    if let Some(graph) = &scene.visual_graph {
        validate_visual_graph(graph)?;
        out.push_str("visual-graph ");
        for byte in graph.bytes() {
            write!(&mut out, "{byte:02x}").map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    if let Some(ui) = &scene.visual_ui {
        validate_visual_ui(ui)?;
        out.push_str("visual-ui ");
        for byte in ui.bytes() {
            write!(&mut out, "{byte:02x}").map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    let [x, y, z, intensity, ambient] = scene.lighting.values();
    let quality = match scene.lighting.shadow_quality {
        ShadowQuality::Low => "low",
        ShadowQuality::Medium => "medium",
        ShadowQuality::High => "high",
    };
    writeln!(
        &mut out,
        "lighting {x} {y} {z} {intensity} {ambient} {} {quality} {}",
        u8::from(scene.lighting.shadows),
        scene.lighting.exposure
    )
    .map_err(|e| e.to_string())?;
    let [sr, sg, sb, gr, gg, gb, reflection] = scene.lighting.environment.values();
    writeln!(
        &mut out,
        "environment-light {sr} {sg} {sb} {gr} {gg} {gb} {reflection} {}",
        u8::from(scene.lighting.environment.background)
    )
    .map_err(|e| e.to_string())?;
    if scene.lighting.fog != crate::FogSettings::default() {
        let fog = scene.lighting.fog;
        writeln!(
            &mut out,
            "scene-fog {} {} {} {} {} {}",
            fog.color[0], fog.color[1], fog.color[2], fog.density, fog.base_height, fog.falloff
        )
        .map_err(|e| e.to_string())?;
    }
    let post = scene.post_processing;
    writeln!(
        &mut out,
        "post-processing {} {} {} {} {}",
        u8::from(post.bloom),
        post.threshold,
        post.strength,
        post.antialiasing.name(),
        post.render_scale
    )
    .map_err(|e| e.to_string())?;
    for light in &scene.point_lights {
        let [x, y, z, r, g, b, intensity, radius] = light.values();
        writeln!(
            &mut out,
            "point-light {x} {y} {z} {r} {g} {b} {intensity} {radius}"
        )
        .map_err(|e| e.to_string())?;
    }
    for light in &scene.spot_lights {
        out.push_str("spot-light");
        for value in light.values() {
            write!(&mut out, " {value}").map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    for terrain in &scene.terrains {
        if let Some(refs) = terrain_refs {
            let fingerprint = refs.get(&terrain.mesh).ok_or("Missing terrain document")?;
            writeln!(&mut out, "terrain-external {} {fingerprint}", terrain.mesh)
                .map_err(|e| e.to_string())?;
        } else {
            terrain.encode(&mut out)?;
        }
    }
    for id in &scene.mesh_ray_colliders {
        writeln!(&mut out, "mesh-ray-collider {id}").map_err(|e| e.to_string())?;
    }
    for collider in &scene.box_colliders {
        let [x, y, z] = collider.half_extents;
        writeln!(
            &mut out,
            "box-collider {} {x} {y} {z} {}",
            collider.object,
            u8::from(collider.trigger)
        )
        .map_err(|e| e.to_string())?;
        if let Some(body) = collider.body {
            writeln!(
                &mut out,
                "box-body {} {} {} {}",
                collider.object, body.mass, body.restitution, body.friction
            )
            .map_err(|e| e.to_string())?;
            if let Some(water) = body.buoyancy {
                writeln!(
                    &mut out,
                    "box-buoyancy {} {} {}",
                    collider.object, water.density_ratio, water.drag
                )
                .map_err(|e| e.to_string())?;
            }
        }
    }
    for filter in &scene.box_collision_filters {
        writeln!(
            &mut out,
            "box-collision-filter {} {} {}",
            filter.object, filter.membership, filter.mask
        )
        .map_err(|e| e.to_string())?;
    }
    for limit in &scene.box_distance_limits {
        writeln!(
            &mut out,
            "box-distance-limit {} {} {} {}",
            limit.a, limit.b, limit.min_distance, limit.max_distance
        )
        .map_err(|e| e.to_string())?;
    }
    let terrain_meshes: std::collections::HashSet<_> =
        scene.terrains.iter().map(|t| t.mesh).collect();
    for asset in &scene.assets {
        if terrain_meshes.contains(&asset.id) {
            encode_terrain_mesh_reference(asset, &mut out)?;
        } else if let Some(refs) = mesh_refs {
            let fingerprint = refs
                .get(&asset.id)
                .ok_or("Missing external mesh reference")?;
            writeln!(&mut out, "mesh-external {} {fingerprint}", asset.id)
                .map_err(|e| e.to_string())?;
        } else {
            mesh_io::encode(asset, &mut out)?;
        }
    }
    for source in &scene.asset_sources {
        if let Some(section) = source.section {
            write!(
                &mut out,
                "source-section {} {} {} {} ",
                source.id, source.mesh, section.index, section.count
            )
            .map_err(|e| e.to_string())?;
        } else {
            write!(&mut out, "source {} {} ", source.id, source.mesh).map_err(|e| e.to_string())?;
        }
        for byte in source.path.as_bytes() {
            write!(&mut out, "{byte:02x}").map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    for binding in &scene.virtual_texture_bindings {
        write!(
            &mut out,
            "virtual-texture {} {} {} ",
            binding.mesh,
            binding.material,
            binding.channel.index()
        )
        .map_err(|e| e.to_string())?;
        for byte in binding.manifest.as_bytes() {
            write!(&mut out, "{byte:02x}").map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    for chain in &scene.lod_chains {
        for level in &chain.levels {
            writeln!(
                &mut out,
                "lod-level {} {} {}",
                chain.base, level.mesh, level.min_distance
            )
            .map_err(|e| e.to_string())?;
        }
    }
    for link in &scene.prefab_links {
        write!(&mut out, "prefab-link {} ", link.root).map_err(|e| e.to_string())?;
        for byte in link.path.as_bytes() {
            write!(&mut out, "{byte:02x}").map_err(|e| e.to_string())?;
        }
        out.push('\n');
        for member in &link.members {
            let [name, transform, mesh, material, collider, particle, audio, zone, ray] =
                member.baseline;
            writeln!(
                &mut out,
                "prefab-member {} {} {} {} {name} {transform} {mesh} {material} {collider} {particle} {audio} {zone} {ray}",
                link.root,
                member.template,
                member.object,
                member.parent.unwrap_or(0)
            )
            .map_err(|e| e.to_string())?;
        }
    }
    for object in &scene.objects {
        if object.name.is_empty() || object.name.len() > 1024 {
            return Err("Object name must contain 1 to 1024 bytes".into());
        }
        validate_transform(&object.transform)?;
        write!(
            &mut out,
            "object {} {} {} ",
            object.id,
            object.parent.unwrap_or(0),
            object.mesh.unwrap_or(0)
        )
        .map_err(|e| e.to_string())?;
        for byte in object.name.as_bytes() {
            write!(&mut out, "{byte:02x}").map_err(|e| e.to_string())?;
        }
        for value in object
            .transform
            .position
            .iter()
            .chain(&object.transform.rotation)
            .chain(&object.transform.scale)
        {
            write!(&mut out, " {value}").map_err(|e| e.to_string())?;
        }
        if let Some(material) = object.material {
            material.validate()?;
            out.push_str(" mat");
            mesh_io::write_material(&mut out, material)?;
        }
        out.push('\n');
    }

    Ok(out)
}

pub fn decode(text: &str) -> Result<Scene, String> {
    decode_with_bundle(text, None).map(|(scene, _)| scene)
}

fn decode_with_bundle(text: &str, bundle: Option<&Path>) -> Result<(Scene, usize), String> {
    decode_with_terrains(text, bundle, None, None)
}

fn decode_with_terrains(
    text: &str,
    bundle: Option<&Path>,
    mut staged: Option<&mut std::collections::HashMap<u64, (crate::TerrainAsset, usize)>>,
    mut staged_meshes: Option<&mut std::collections::HashMap<u64, (crate::MeshAsset, u64)>>,
) -> Result<(Scene, usize), String> {
    let mut lines = text.lines();
    let mut terrain_ids = std::collections::HashMap::new();
    let version = match lines.next() {
        Some("gana-scene 70") => 70,
        Some("gana-scene 69") => 69,
        Some("gana-scene 68") => 68,
        Some("gana-scene 67") => 67,
        Some("gana-scene 66") => 66,
        Some("gana-scene 65") => 65,
        Some("gana-scene 64") => 64,
        Some("gana-scene 63") => 63,
        Some("gana-scene 62") => 62,
        Some("gana-scene 61") => 61,
        Some("gana-scene 60") => 60,
        Some("gana-scene 59") => 59,
        Some("gana-scene 58") => 58,
        Some("gana-scene 57") => 57,
        Some("gana-scene 56") => 56,
        Some("gana-scene 55") => 55,
        Some("gana-scene 54") => 54,
        Some(HEADER) => 53,
        Some("gana-scene 52") => 52,
        Some("gana-scene 51") => 51,
        Some("gana-scene 50") => 50,
        Some("gana-scene 49") => 49,
        Some("gana-scene 48") => 48,
        Some("gana-scene 47") => 47,
        Some("gana-scene 46") => 46,
        Some("gana-scene 45") => 45,
        Some("gana-scene 44") => 44,
        Some("gana-scene 43") => 43,
        Some("gana-scene 42") => 42,
        Some("gana-scene 41") => 41,
        Some("gana-scene 40") => 40,
        Some("gana-scene 39") => 39,
        Some("gana-scene 38") => 38,
        Some("gana-scene 37") => 37,
        Some("gana-scene 36") => 36,
        Some("gana-scene 35") => 35,
        Some("gana-scene 34") => 34,
        Some("gana-scene 33") => 33,
        Some("gana-scene 32") => 32,
        Some("gana-scene 31") => 31,
        Some("gana-scene 30") => 30,
        Some("gana-scene 29") => 29,
        Some("gana-scene 28") => 28,
        Some("gana-scene 27") => 27,
        Some("gana-scene 26") => 26,
        Some("gana-scene 25") => 25,
        Some("gana-scene 24") => 24,
        Some("gana-scene 23") => 23,
        Some("gana-scene 22") => 22,
        Some("gana-scene 21") => 21,
        Some("gana-scene 20") => 20,
        Some("gana-scene 19") => 19,
        Some("gana-scene 18") => 18,
        Some("gana-scene 17") => 17,
        Some("gana-scene 16") => 16,
        Some("gana-scene 15") => 15,
        Some("gana-scene 14") => 14,
        Some("gana-scene 13") => 13,
        Some("gana-scene 12") => 12,
        Some("gana-scene 11") => 11,
        Some("gana-scene 10") => 10,
        Some("gana-scene 9") => 9,
        Some("gana-scene 8") => 8,
        Some("gana-scene 7") => 7,
        Some("gana-scene 6") => 6,
        Some("gana-scene 5") => 5,
        Some("gana-scene 4") => 4,
        Some("gana-scene 3") => 3,
        Some("gana-scene 2") => 2,
        Some("gana-scene 1") => 1,
        _ => return Err("Unsupported scene format".into()),
    };
    let mut scene = Scene::default();
    let mut validated_terrain_meshes = std::collections::HashSet::new();
    let mut bundle_terrain_totals = (0, 0);
    let mut has_water_waves = false;
    let mut has_continuous_boxes = false;
    let mut has_lighting = false;
    let mut has_environment = false;
    let mut has_fog = false;
    let mut has_clouds = false;
    let mut weather_keys = Vec::new();
    let mut has_post_processing = false;
    let mut has_hud = false;
    let mut particle_textures = std::collections::HashMap::new();
    while let Some(line) = lines.next() {
        if line.trim().is_empty() {
            continue;
        }
        if version >= 68 && line.starts_with("scene-reflection-probe ") {
            if scene.reflection_probe.is_some() {
                return Err("Duplicate scene reflection probe".into());
            }
            let parts: Vec<_> = line.split_whitespace().skip(1).collect();
            if parts.len() != 9 {
                return Err("Invalid scene reflection probe".into());
            }
            let mut values = [0.; 9];
            for (value, part) in values.iter_mut().zip(parts) {
                *value = part.parse().map_err(|_| "Invalid scene reflection probe")?;
            }
            scene.reflection_probe = Some(crate::SceneReflectionProbe::from_values(values)?);
            continue;
        }
        if version >= 64
            && (line.starts_with("scene-folder ")
                || line.starts_with("scene-folder-item ")
                || line.starts_with("scene-folder-point ")
                || line.starts_with("scene-folder-spot "))
        {
            crate::scene_organization::decode_line(&mut scene.organization, line)?;
            continue;
        }
        if version >= 49 && line.starts_with("scene-continuous-boxes ") {
            if has_continuous_boxes {
                return Err("Duplicate continuous box setting".into());
            }
            scene.continuous_box_collisions = match line {
                "scene-continuous-boxes 0" => false,
                "scene-continuous-boxes 1" => true,
                _ => return Err("Invalid continuous box setting".into()),
            };
            has_continuous_boxes = true;
            continue;
        }
        if version >= 42 && line.starts_with("water-waves ") {
            if has_water_waves {
                return Err("Duplicate water waves".into());
            }
            let parts: Vec<_> = line.split_whitespace().skip(1).collect();
            let count: usize = parts
                .first()
                .ok_or("Invalid water waves")?
                .parse()
                .map_err(|_| "Invalid water waves")?;
            if count > 16 || parts.len() != 1 + count * 6 {
                return Err("Invalid water waves".into());
            }
            let mut waves = Vec::with_capacity(count);
            for fields in parts[1..].as_chunks::<6>().0 {
                let values: Vec<f32> = fields
                    .iter()
                    .map(|v| v.parse().map_err(|_| "Invalid water waves".to_string()))
                    .collect::<Result<_, _>>()?;
                waves.push(crate::WaterWave {
                    direction: [values[0], values[1]],
                    amplitude: values[2],
                    wavelength: values[3],
                    speed: values[4],
                    phase: values[5],
                });
            }
            scene.water_waves = crate::WaterWaves::new(waves)?;
            has_water_waves = true;
            continue;
        }
        if version >= 34 && line.starts_with("particle-emitter ") {
            crate::scene_particle_io::decode_line(
                line,
                &mut scene,
                version,
                &mut particle_textures,
            )?;
            continue;
        }
        if (version >= 26
            && (line.starts_with("audio-clip ") || line.starts_with("audio-emitter ")))
            || (version >= 28 && line.starts_with("audio-zone "))
            || (version >= 69 && line.starts_with("audio-stream "))
        {
            if version == 69
                && line.starts_with("audio-stream ")
                && line.split_whitespace().count() != 6
            {
                return Err("Invalid audio stream record for scene version 69".into());
            }
            crate::scene_audio_io::decode_line(line, &mut scene)?;
            continue;
        }
        if version >= 25 && line.starts_with("player-hud ") {
            let parts: Vec<_> = line.split_whitespace().collect();
            if has_hud
                || parts.len() != 3
                || !matches!(parts[1], "0" | "1")
                || !matches!(parts[2], "0" | "1")
            {
                return Err("Invalid or duplicate player HUD".into());
            }
            scene.player_hud = crate::PlayerHud {
                crosshair: parts[1] == "1",
                interaction_prompt: parts[2] == "1",
            };
            has_hud = true;
            continue;
        }
        if version >= 24 && line.starts_with("mesh-ray-collider ") {
            if scene.mesh_ray_colliders.len() >= 4096 {
                return Err("Too many mesh ray colliders".into());
            }
            let id = line["mesh-ray-collider ".len()..]
                .parse()
                .map_err(|_| "Invalid mesh ray collider")?;
            scene.mesh_ray_colliders.push(id);
            continue;
        }
        if version >= 43 && line.starts_with("scene-camera ") {
            let values: Vec<_> = line.split_whitespace().skip(1).collect();
            if scene.scene_camera.is_some() || values.len() != 5 {
                return Err("Invalid or duplicate scene camera".into());
            }
            let mut numbers = [0.; 5];
            for (number, value) in numbers.iter_mut().zip(values) {
                *number = value.parse().map_err(|_| "Invalid scene camera")?;
            }
            let camera = crate::SceneCamera {
                position: [numbers[0], numbers[1], numbers[2]],
                yaw: numbers[3],
                pitch: numbers[4],
            };
            camera.validate()?;
            scene.scene_camera = Some(camera);
            continue;
        }
        if version >= 23 && line.starts_with("player-start ") {
            let values: Vec<_> = line.split_whitespace().skip(1).collect();
            if scene.player_start.is_some() || values.len() != 5 {
                return Err("Invalid or duplicate player start".into());
            }
            let mut numbers = [0.; 5];
            for (number, value) in numbers.iter_mut().zip(values) {
                *number = value.parse().map_err(|_| "Invalid player start")?;
            }
            let start = crate::PlayerStart {
                position: [numbers[0], numbers[1], numbers[2]],
                yaw: numbers[3],
                pitch: numbers[4],
            };
            start.validate()?;
            scene.player_start = Some(start);
            continue;
        }
        if version >= 47 && line.starts_with("vegetation-mesh ") {
            let parts: Vec<_> = line.split_whitespace().collect();
            let ["vegetation-mesh", species, mesh] = parts.as_slice() else {
                return Err("Invalid vegetation mesh binding".into());
            };
            if scene.vegetation_mesh_bindings.len() >= 64 {
                return Err("Too many vegetation mesh bindings".into());
            }
            scene
                .vegetation_mesh_bindings
                .push(crate::VegetationMeshBinding {
                    species: species.parse().map_err(|_| "Invalid vegetation species")?,
                    mesh: mesh.parse().map_err(|_| "Invalid vegetation mesh")?,
                });
            continue;
        }
        if version >= 59 && line.starts_with("scene-vegetation-density ") {
            if scene.vegetation_density.is_some() {
                return Err("Duplicate vegetation density map".into());
            }
            let hex = &line["scene-vegetation-density ".len()..];
            if hex.len() > (4_194_304 * 2 + 256) * 2
                || !hex.len().is_multiple_of(2)
                || !hex.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("Invalid vegetation density map".into());
            }
            let bytes = hex
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| ())?, 16)
                        .map_err(|_| ())
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| "Invalid vegetation density map")?;
            let text = String::from_utf8(bytes).map_err(|_| "Invalid vegetation density map")?;
            scene.vegetation_density = Some(std::sync::Arc::new(
                crate::VegetationDensityMap::decode(&text)?,
            ));
            continue;
        }
        if version >= 46 && line.starts_with("scene-vegetation ") {
            if scene.vegetation_profile.is_some() {
                return Err("Duplicate scene vegetation".into());
            }
            let hex = &line["scene-vegetation ".len()..];
            if hex.len() > 128 * 1024
                || !hex.len().is_multiple_of(2)
                || !hex.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("Invalid scene vegetation".into());
            }
            let bytes = hex
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| ())?, 16)
                        .map_err(|_| ())
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| "Invalid scene vegetation")?;
            let text = String::from_utf8(bytes).map_err(|_| "Invalid scene vegetation")?;
            scene.vegetation_profile = Some(crate::VegetationProfile::decode(&text)?);
            continue;
        }
        if version >= 45 && line.starts_with("scene-localization ") {
            if scene.localization_catalog.is_some() {
                return Err("Duplicate scene localization".into());
            }
            let hex = &line["scene-localization ".len()..];
            if hex.len() > MAX_SCENE_LOCALIZATION_BYTES * 2
                || !hex.len().is_multiple_of(2)
                || !hex.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("Invalid scene localization".into());
            }
            let bytes = hex
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| ())?, 16)
                        .map_err(|_| ())
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| "Invalid scene localization")?;
            let catalog = String::from_utf8(bytes).map_err(|_| "Invalid scene localization")?;
            validate_scene_localization(&catalog)?;
            scene.localization_catalog = Some(catalog);
            continue;
        }
        if version >= 44 && line.starts_with("scene-cinematic ") {
            if scene.cinematic_timeline.is_some() {
                return Err("Duplicate scene cinematic".into());
            }
            let hex = &line["scene-cinematic ".len()..];
            if hex.len() > MAX_SCENE_CINEMATIC_BYTES * 2
                || hex.len() % 2 != 0
                || !hex.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("Invalid scene cinematic".into());
            }
            let bytes = hex
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| ())?, 16)
                        .map_err(|_| ())
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| "Invalid scene cinematic")?;
            let timeline = String::from_utf8(bytes).map_err(|_| "Invalid scene cinematic")?;
            validate_scene_cinematic(&timeline)?;
            scene.cinematic_timeline = Some(timeline);
            continue;
        }
        if version >= 27 && line.starts_with("visual-ui ") {
            if scene.visual_ui.is_some() {
                return Err("Duplicate scene UI document".into());
            }
            let hex = &line["visual-ui ".len()..];
            if hex.len() > MAX_VISUAL_UI_BYTES * 2
                || hex.len() % 2 != 0
                || !hex.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("Invalid scene UI document".into());
            }
            let bytes: Result<Vec<_>, _> = hex
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| ())?, 16)
                        .map_err(|_| ())
                })
                .collect();
            let ui = String::from_utf8(bytes.map_err(|_| "Invalid scene UI document")?)
                .map_err(|_| "Invalid scene UI document")?;
            validate_visual_ui(&ui)?;
            scene.visual_ui = Some(ui);
            continue;
        }
        if version >= 22 && line.starts_with("visual-graph ") {
            if scene.visual_graph.is_some() {
                return Err("Duplicate scene visual graph".into());
            }
            let hex = &line["visual-graph ".len()..];
            if hex.len() > MAX_VISUAL_GRAPH_BYTES * 2 || hex.len() % 2 != 0 || !hex.is_ascii() {
                return Err("Invalid scene visual graph".into());
            }
            let bytes: Result<Vec<_>, _> = hex
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| ())?, 16)
                        .map_err(|_| ())
                })
                .collect();
            let graph = String::from_utf8(bytes.map_err(|_| "Invalid scene visual graph")?)
                .map_err(|_| "Invalid scene visual graph")?;
            validate_visual_graph(&graph)?;
            scene.visual_graph = Some(graph);
            continue;
        }
        if version >= 8 && line.starts_with("lighting ") {
            if has_lighting {
                return Err("Duplicate scene lighting".into());
            }
            let parts: Vec<_> = line.split_whitespace().skip(1).collect();
            let mut values = [0.; 5];
            if parts.len()
                != values.len() + 2 * usize::from(version >= 9) + usize::from(version >= 14)
            {
                return Err("Invalid scene lighting".into());
            }
            for (value, part) in values.iter_mut().zip(&parts) {
                *value = part.parse().map_err(|_| "Invalid scene lighting")?;
            }
            let environment = scene.lighting.environment;
            let cloud_coverage = scene.lighting.cloud_coverage;
            scene.lighting = SceneLighting::from_values(values)?;
            scene.lighting.environment = environment;
            scene.lighting.cloud_coverage = cloud_coverage;
            if version >= 9 {
                scene.lighting.shadows = match parts[5] {
                    "0" => false,
                    "1" => true,
                    _ => return Err("Invalid scene shadow setting".into()),
                };
                scene.lighting.shadow_quality = match parts[6] {
                    "low" => ShadowQuality::Low,
                    "medium" => ShadowQuality::Medium,
                    "high" => ShadowQuality::High,
                    _ => return Err("Invalid scene shadow quality".into()),
                };
            }
            if version >= 14 {
                scene.lighting.exposure = parts[7].parse().map_err(|_| "Invalid scene exposure")?;
                scene.lighting.validate()?;
            }
            has_lighting = true;
            continue;
        }
        if version >= 32 && line.starts_with("post-processing ") {
            if has_post_processing {
                return Err("Duplicate post-processing".into());
            }
            let parts: Vec<_> = line.split_whitespace().skip(1).collect();
            if parts.len() != if version >= 33 { 5 } else { 3 } {
                return Err("Invalid post-processing".into());
            }
            scene.post_processing.bloom = match parts[0] {
                "0" => false,
                "1" => true,
                _ => return Err("Invalid bloom toggle".into()),
            };
            scene.post_processing.threshold =
                parts[1].parse().map_err(|_| "Invalid bloom threshold")?;
            scene.post_processing.strength =
                parts[2].parse().map_err(|_| "Invalid bloom strength")?;
            if version >= 33 {
                scene.post_processing.antialiasing = crate::Antialiasing::from_name(parts[3])?;
                scene.post_processing.render_scale =
                    parts[4].parse().map_err(|_| "Invalid render scale")?;
            }
            scene.post_processing.validate()?;
            has_post_processing = true;
            continue;
        }
        if version >= 67 && line.starts_with("weather-key ") {
            if weather_keys.len() >= 1024 {
                return Err("Too many weather keys".into());
            }
            let mut values = [0f32; 9];
            let parts: Vec<_> = line.split_whitespace().skip(1).collect();
            if parts.len() != values.len() {
                return Err("Invalid weather key".into());
            }
            for (value, part) in values.iter_mut().zip(parts) {
                *value = part.parse().map_err(|_| "Invalid weather key")?;
            }
            weather_keys.push(crate::WeatherKey {
                hour: values[0],
                weather: crate::Weather {
                    wind: [values[1], values[2], values[3]],
                    cloud: values[4],
                    rain: values[5],
                    snow: values[6],
                    wetness: values[7],
                    visibility: values[8],
                },
            });
            continue;
        }
        if version >= 66 && line.starts_with("scene-clouds ") {
            if has_clouds {
                return Err("Duplicate scene clouds".into());
            }
            let value: f32 = line[13..].parse().map_err(|_| "Invalid cloud coverage")?;
            if !(0.0..=1.0).contains(&value) {
                return Err("Invalid cloud coverage".into());
            }
            scene.lighting.cloud_coverage = value;
            has_clouds = true;
            continue;
        }
        if version >= 65 && line.starts_with("scene-fog ") {
            if has_fog {
                return Err("Duplicate scene fog".into());
            }
            let parts: Vec<_> = line.split_whitespace().skip(1).collect();
            if parts.len() != 6 {
                return Err("Invalid scene fog".into());
            }
            let mut v = [0.; 6];
            for (value, part) in v.iter_mut().zip(parts) {
                *value = part.parse().map_err(|_| "Invalid scene fog")?;
            }
            let fog = crate::FogSettings {
                color: [v[0], v[1], v[2]],
                density: v[3],
                base_height: v[4],
                falloff: v[5],
            };
            fog.validate()?;
            scene.lighting.fog = fog;
            has_fog = true;
            continue;
        }
        if version >= 31 && line.starts_with("environment-light ") {
            if has_environment {
                return Err("Duplicate environment lighting".into());
            }
            let parts: Vec<_> = line.split_whitespace().skip(1).collect();
            if parts.len() != 8 {
                return Err("Invalid environment lighting".into());
            }
            let mut values = [0.; 7];
            for (value, part) in values.iter_mut().zip(&parts[..7]) {
                *value = part.parse().map_err(|_| "Invalid environment lighting")?;
            }
            scene.lighting.environment = crate::EnvironmentLighting::from_values(values)?;
            scene.lighting.environment.background = match parts[7] {
                "0" => false,
                "1" => true,
                _ => return Err("Invalid environment background".into()),
            };
            has_environment = true;
            continue;
        }
        if version >= 15 && line.starts_with("point-light ") {
            if scene.point_lights.len() >= crate::MAX_POINT_LIGHTS {
                return Err("Too many point lights".into());
            }
            let parts: Vec<_> = line.split_whitespace().skip(1).collect();
            if parts.len() != 8 {
                return Err("Invalid point light".into());
            }
            let mut values = [0.; 8];
            for (value, part) in values.iter_mut().zip(parts) {
                *value = part.parse().map_err(|_| "Invalid point light")?;
            }
            scene
                .point_lights
                .push(crate::PointLight::from_values(values)?);
            continue;
        }
        if version >= 16 && line.starts_with("spot-light ") {
            if scene.spot_lights.len() >= crate::MAX_SPOT_LIGHTS {
                return Err("Too many spot lights".into());
            }
            let parts: Vec<_> = line.split_whitespace().skip(1).collect();
            if parts.len() != 13 {
                return Err("Invalid spot light".into());
            }
            let mut values = [0.; 13];
            for (value, part) in values.iter_mut().zip(parts) {
                *value = part.parse().map_err(|_| "Invalid spot light")?;
            }
            scene
                .spot_lights
                .push(crate::SpotLight::from_values(values)?);
            continue;
        }
        if version >= 57 && line.starts_with("box-collision-filter ") {
            let parts: Vec<_> = line.split_whitespace().skip(1).collect();
            if parts.len() != 3 || scene.box_collision_filters.len() >= 4096 {
                return Err("Invalid box collision filter".into());
            }
            scene.box_collision_filters.push(crate::BoxCollisionFilter {
                object: parts[0]
                    .parse()
                    .map_err(|_| "Invalid box collision filter")?,
                membership: parts[1]
                    .parse()
                    .map_err(|_| "Invalid box collision filter")?,
                mask: parts[2]
                    .parse()
                    .map_err(|_| "Invalid box collision filter")?,
            });
            continue;
        }
        if version >= 55 && line.starts_with("box-distance-limit ") {
            let parts: Vec<_> = line.split_whitespace().skip(1).collect();
            if parts.len() != 4 || scene.box_distance_limits.len() >= 1024 {
                return Err("Invalid box distance limit".into());
            }
            scene.box_distance_limits.push(crate::BoxDistanceLimit {
                a: parts[0].parse().map_err(|_| "Invalid box distance limit")?,
                b: parts[1].parse().map_err(|_| "Invalid box distance limit")?,
                min_distance: parts[2].parse().map_err(|_| "Invalid box distance limit")?,
                max_distance: parts[3].parse().map_err(|_| "Invalid box distance limit")?,
            });
            continue;
        }
        if version >= 20 && line.starts_with("box-collider ") {
            let parts: Vec<_> = line.split_whitespace().skip(1).collect();
            if parts.len() != 5 || scene.box_colliders.len() >= 4096 {
                return Err("Invalid box collider".into());
            }
            let mut half_extents = [0.; 3];
            for (value, part) in half_extents.iter_mut().zip(&parts[1..4]) {
                *value = part.parse().map_err(|_| "Invalid box collider")?;
            }
            let collider = crate::BoxCollider {
                object: parts[0].parse().map_err(|_| "Invalid box collider")?,
                half_extents,
                trigger: match parts[4] {
                    "0" => false,
                    "1" => true,
                    _ => return Err("Invalid box collider".into()),
                },
                body: None,
            };
            collider.validate()?;
            scene.box_colliders.push(collider);
            continue;
        }
        if version >= 21 && line.starts_with("box-body ") {
            let parts: Vec<_> = line.split_whitespace().skip(1).collect();
            if parts.len() != 4 {
                return Err("Invalid box body".into());
            }
            let id: u64 = parts[0].parse().map_err(|_| "Invalid box body")?;
            let collider = scene
                .box_colliders
                .iter_mut()
                .find(|c| c.object == id)
                .ok_or("Box body requires a preceding collider")?;
            if collider.body.is_some() {
                return Err("Duplicate box body".into());
            }
            collider.body = Some(crate::BoxBody {
                mass: parts[1].parse().map_err(|_| "Invalid box body")?,
                restitution: parts[2].parse().map_err(|_| "Invalid box body")?,
                friction: parts[3].parse().map_err(|_| "Invalid box body")?,
                buoyancy: None,
            });
            collider.validate()?;
            continue;
        }
        if version >= 41 && line.starts_with("box-buoyancy ") {
            let parts: Vec<_> = line.split_whitespace().skip(1).collect();
            if parts.len() != 3 {
                return Err("Invalid box buoyancy".into());
            }
            let id: u64 = parts[0].parse().map_err(|_| "Invalid box buoyancy")?;
            let body = scene
                .box_colliders
                .iter_mut()
                .find(|c| c.object == id)
                .and_then(|c| c.body.as_mut())
                .ok_or("Buoyancy requires a preceding box body")?;
            if body.buoyancy.is_some() {
                return Err("Duplicate box buoyancy".into());
            }
            let water = crate::Buoyancy {
                density_ratio: parts[1].parse().map_err(|_| "Invalid box buoyancy")?,
                drag: parts[2].parse().map_err(|_| "Invalid box buoyancy")?,
            };
            water.validate()?;
            body.buoyancy = Some(water);
            continue;
        }
        if version >= 54 && line.starts_with("terrain-external ") {
            let (id, fingerprint) = external_terrain_reference(line)?;
            if terrain_ids.insert(id, scene.terrains.len()).is_some() {
                return Err("Duplicate external terrain".into());
            }
            let (terrain, bytes) = if let Some(staged) = staged.as_mut() {
                staged
                    .remove(&id)
                    .ok_or("Missing staged terrain document")?
            } else {
                let root = bundle.ok_or("External terrain requires loading the scene bundle")?;
                read_external_terrain(root, id, fingerprint)?
            };
            account_bundle_terrain(&mut bundle_terrain_totals, bytes, &terrain)?;
            scene.terrains.push(terrain);
            continue;
        }
        if version >= 17 && line.starts_with("terrain ") {
            let terrain = crate::TerrainAsset::decode(line)?;
            if terrain_ids
                .insert(terrain.mesh, scene.terrains.len())
                .is_some()
            {
                return Err("Duplicate terrain asset".into());
            }
            scene.terrains.push(terrain);
            continue;
        }
        if version >= 52 && line.starts_with("terrain-mesh ") {
            let invalid = || "Invalid terrain mesh reference".to_string();
            let fields: Vec<_> = line.split_whitespace().collect();
            let [_, id, hex] = fields.as_slice() else {
                return Err(invalid());
            };
            let id: u64 = id.parse().map_err(|_| invalid())?;
            if hex.len() > 2048 || hex.len() % 2 != 0 || !hex.is_ascii() {
                return Err(invalid());
            }
            let bytes = hex
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| invalid())?, 16)
                        .map_err(|_| invalid())
                })
                .collect::<Result<Vec<_>, String>>()?;
            let name = String::from_utf8(bytes).map_err(|_| invalid())?;
            let index = *terrain_ids.get(&id).ok_or_else(invalid)?;
            let terrain = &scene.terrains[index];
            let asset = crate::MeshAsset::new(name, terrain.field.to_mesh()?)?;
            if asset.id != id {
                return Err("Terrain mesh reference does not match heightfield".into());
            }
            validated_terrain_meshes.insert(id);
            scene.assets.push(asset);
            continue;
        }
        if version >= 61 && line.starts_with("mesh-external ") {
            let (id, fingerprint) = external_mesh_reference(line)?;
            let asset = if let Some(staged) = staged_meshes.as_mut() {
                staged.remove(&id).ok_or("Missing staged mesh document")?.0
            } else {
                let root = bundle.ok_or("External mesh requires loading the scene bundle")?;
                read_external_mesh(root, id, fingerprint)?
            };
            scene.assets.push(asset);
            continue;
        }
        if version >= 3 && line.starts_with("mesh ") {
            scene
                .assets
                .push(mesh_io::decode(line, &mut lines, version)?);
            continue;
        }
        if version >= 63 && line.starts_with("virtual-texture ") {
            let parts: Vec<_> = line.split_whitespace().collect();
            if parts.len() != 5
                || parts[4].len() > 8192
                || parts[4].len() % 2 != 0
                || !parts[4].is_ascii()
            {
                return Err("Invalid virtual texture binding".into());
            }
            let bytes = parts[4]
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    let hex =
                        std::str::from_utf8(pair).map_err(|_| "Invalid virtual texture path")?;
                    u8::from_str_radix(hex, 16).map_err(|_| "Invalid virtual texture path")
                })
                .collect::<Result<Vec<_>, _>>()?;
            scene
                .virtual_texture_bindings
                .push(crate::VirtualTextureBinding {
                    mesh: parts[1]
                        .parse()
                        .map_err(|_| "Invalid virtual texture mesh")?,
                    material: parts[2]
                        .parse()
                        .map_err(|_| "Invalid virtual texture material")?,
                    channel: crate::MaterialTextureChannel::from_index(
                        parts[3]
                            .parse()
                            .map_err(|_| "Invalid virtual texture channel")?,
                    )
                    .ok_or("Invalid virtual texture channel")?,
                    manifest: String::from_utf8(bytes)
                        .map_err(|_| "Invalid virtual texture path")?,
                });
            continue;
        }
        if version >= 62 && line.starts_with("source-section ") {
            let parts: Vec<_> = line.split_whitespace().collect();
            if parts.len() != 6
                || parts[5].len() > 8192
                || parts[5].len() % 2 != 0
                || !parts[5].is_ascii()
            {
                return Err("Invalid section source".into());
            }
            let bytes = parts[5]
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    let hex = std::str::from_utf8(pair).map_err(|_| "Invalid section source")?;
                    u8::from_str_radix(hex, 16).map_err(|_| "Invalid section source")
                })
                .collect::<Result<Vec<_>, _>>()?;
            scene.asset_sources.push(AssetSource {
                id: parts[1].parse().map_err(|_| "Invalid section source")?,
                mesh: parts[2].parse().map_err(|_| "Invalid section source")?,
                section: Some(crate::SourceSection {
                    index: parts[3].parse().map_err(|_| "Invalid section source")?,
                    count: parts[4].parse().map_err(|_| "Invalid section source")?,
                }),
                path: String::from_utf8(bytes).map_err(|_| "Invalid section source")?,
            });
            continue;
        }
        if version >= 10 && line.starts_with("source ") {
            let parts: Vec<_> = line.split_whitespace().collect();
            if parts.len() != 4
                || parts[3].len() > 8192
                || parts[3].len() % 2 != 0
                || !parts[3].is_ascii()
            {
                return Err("Invalid asset source".into());
            }
            let bytes = parts[3]
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    let hex = std::str::from_utf8(pair).map_err(|_| "Invalid asset source")?;
                    u8::from_str_radix(hex, 16).map_err(|_| "Invalid asset source")
                })
                .collect::<Result<Vec<_>, _>>()?;
            scene.asset_sources.push(AssetSource {
                id: parts[1].parse().map_err(|_| "Invalid asset source")?,
                mesh: parts[2].parse().map_err(|_| "Invalid asset source")?,
                path: String::from_utf8(bytes).map_err(|_| "Invalid asset source")?,
                section: None,
            });
            continue;
        }
        if version >= 13 && line.starts_with("lod-level ") {
            let parts: Vec<_> = line.split_whitespace().collect();
            if parts.len() != 4 {
                return Err("Invalid LOD level".into());
            }
            let base = parts[1].parse().map_err(|_| "Invalid LOD base")?;
            let level = crate::LodLevel {
                mesh: parts[2].parse().map_err(|_| "Invalid LOD mesh")?,
                min_distance: parts[3].parse().map_err(|_| "Invalid LOD distance")?,
            };
            if let Some(chain) = scene.lod_chains.iter_mut().find(|c| c.base == base) {
                if chain.levels.len() >= 8 {
                    return Err("Too many LOD levels".into());
                }
                chain.levels.push(level);
            } else {
                scene.lod_chains.push(crate::LodChain {
                    base,
                    levels: vec![level],
                });
            }
            continue;
        }
        if version >= 12 && line.starts_with("prefab-link ") {
            let parts: Vec<_> = line.split_whitespace().collect();
            if parts.len() != 3
                || parts[2].len() > 8192
                || !parts[2].is_ascii()
                || parts[2].len() % 2 != 0
            {
                return Err("Invalid prefab link".into());
            }
            let bytes = parts[2]
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    u8::from_str_radix(
                        std::str::from_utf8(pair).map_err(|_| "Invalid prefab path")?,
                        16,
                    )
                    .map_err(|_| "Invalid prefab path")
                })
                .collect::<Result<Vec<_>, _>>()?;
            scene.prefab_links.push(crate::prefab::PrefabLink {
                root: parts[1].parse().map_err(|_| "Invalid prefab root")?,
                path: String::from_utf8(bytes).map_err(|_| "Invalid prefab path")?,
                members: Vec::new(),
            });
            continue;
        }
        if version >= 12 && line.starts_with("prefab-member ") {
            let parts: Vec<_> = line.split_whitespace().collect();
            if parts.len()
                != if version >= 51 {
                    14
                } else if version >= 50 {
                    13
                } else if version >= 35 {
                    11
                } else if version >= 20 {
                    10
                } else {
                    9
                }
            {
                return Err("Invalid prefab member".into());
            }
            let number = |i: usize| {
                parts[i]
                    .parse::<u64>()
                    .map_err(|_| "Invalid prefab member".to_string())
            };
            let link = scene.prefab_links.last_mut().ok_or("Missing prefab link")?;
            if link.root != number(1)? {
                return Err("Invalid prefab member root".into());
            }
            let parent = number(4)?;
            link.members.push(crate::prefab::PrefabMember {
                template: number(2)?,
                object: number(3)?,
                parent: (parent != 0).then_some(parent),
                baseline: [
                    number(5)?,
                    number(6)?,
                    number(7)?,
                    number(8)?,
                    if version >= 20 {
                        number(9)?
                    } else {
                        crate::prefab::collider_hash(None)
                    },
                    if version >= 35 {
                        number(10)?
                    } else {
                        crate::prefab::particle_hash(None)
                    },
                    if version >= 50 {
                        number(11)?
                    } else {
                        crate::prefab::audio_emitter_hash(None)
                    },
                    if version >= 50 {
                        number(12)?
                    } else {
                        crate::prefab::audio_zone_hash(None)
                    },
                    if version >= 51 {
                        number(13)?
                    } else {
                        crate::prefab::mesh_ray_hash(false)
                    },
                ],
            });
            continue;
        }
        let fail = || "Invalid scene object data".to_string();
        let parts: Vec<_> = line.split_whitespace().collect();
        let name_index = match version {
            1 => 1,
            2 => 3,
            _ => 4,
        };
        let object_end = name_index + 10;
        let has_material = version >= 4
            && (parts.len() == object_end + 7 || (version >= 29 && parts.len() == object_end + 11))
            && parts[object_end] == "mat";
        if (parts.len() != object_end && !has_material)
            || parts[0] != "object"
            || parts[name_index].len() % 2 != 0
            || parts[name_index].len() > 2048
            || !parts[name_index].is_ascii()
        {
            return Err(fail());
        }
        let (id, parent) = if version == 1 {
            (scene.objects.len() as u64 + 1, None)
        } else {
            let id = parts[1].parse::<u64>().map_err(|_| fail())?;
            let parent = parts[2].parse::<u64>().map_err(|_| fail())?;
            (id, (parent != 0).then_some(parent))
        };
        let mesh = if version >= 3 {
            let id = parts[3].parse::<u64>().map_err(|_| fail())?;
            (id != 0).then_some(id)
        } else {
            None
        };
        let bytes = parts[name_index]
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                let hex = std::str::from_utf8(pair).map_err(|_| fail())?;
                u8::from_str_radix(hex, 16).map_err(|_| fail())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let name = String::from_utf8(bytes).map_err(|_| fail())?;
        if name.is_empty() {
            return Err(fail());
        }
        let mut values = [0.0; 9];
        for (value, part) in values.iter_mut().zip(&parts[name_index + 1..object_end]) {
            *value = part.parse().map_err(|_| fail())?;
        }
        let transform = Transform {
            position: values[0..3].try_into().map_err(|_| fail())?,
            rotation: values[3..6].try_into().map_err(|_| fail())?,
            scale: values[6..9].try_into().map_err(|_| fail())?,
        };
        validate_transform(&transform).map_err(|_| fail())?;
        scene.objects.push(SceneObject {
            id,
            parent,
            mesh,
            material: if has_material {
                Some(mesh_io::read_material(&parts[object_end + 1..])?)
            } else {
                None
            },
            name,
            transform,
        });
    }
    if version == 68 && scene.reflection_probe.is_none() {
        return Err("Missing scene reflection probe".into());
    }
    if version == 67 || (version >= 68 && !weather_keys.is_empty()) {
        scene.weather = Some(crate::WeatherTimeline::new(weather_keys)?);
    }
    if version >= 32 && !has_post_processing {
        return Err("Missing post-processing".into());
    }
    if version >= 31 && !has_environment {
        return Err("Missing environment lighting".into());
    }
    if version >= 8 && !has_lighting {
        return Err("Missing scene lighting".into());
    }
    if staged_meshes
        .as_ref()
        .is_some_and(|meshes| !meshes.is_empty())
    {
        return Err("Unused staged mesh documents".into());
    }
    scene.world_transforms()?;
    scene.organization.validate(&scene)?;
    scene.validate_vegetation_bindings()?;
    scene.validate_assets()?;
    scene.validate_virtual_texture_bindings()?;
    // A terrain-mesh record already generated and checked its heightfield.
    // Preserve the full validation path for duplicate or unreferenced fields.
    let mut unique_terrains = std::collections::HashSet::new();
    if scene.terrains.iter().any(|terrain| {
        !unique_terrains.insert(terrain.mesh) || !validated_terrain_meshes.contains(&terrain.mesh)
    }) {
        scene.validate_terrains()?;
    }
    scene.validate_box_colliders()?;
    scene.validate_box_distance_limits()?;
    scene.validate_box_collision_filters()?;
    scene.validate_mesh_ray_colliders()?;
    scene.validate_audio()?;
    scene.validate_particles()?;
    scene.validate_prefab_links()?;
    Ok((scene, bundle_terrain_totals.0))
}

fn validate_transform(transform: &Transform) -> Result<(), String> {
    if !transform
        .position
        .iter()
        .chain(&transform.rotation)
        .chain(&transform.scale)
        .all(|v| v.is_finite())
        || transform.scale.iter().any(|v| *v < 0.001 || *v > 10_000.0)
    {
        return Err("Transforms must be finite and scale must be between 0.001 and 10000".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_read_cancels_before_allocating() {
        let path =
            std::env::temp_dir().join(format!("gana-cancel-scene-{}.gana", std::process::id()));
        std::fs::write(&path, "gana-scene 53\n").unwrap();
        assert!(read_scene_text_cancellable(&path, &|| true)
            .unwrap_err()
            .contains("cancelled"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn terrain_scene_exceeds_previous_asset_count() {
        let mut scene = Scene::default();
        for height in 0..257 {
            let field = crate::HeightField::flat(2, 2, 1., height as f32).unwrap();
            let mesh = field.to_mesh().unwrap().content_id();
            scene
                .add_terrain_asset("Terrain".into(), crate::TerrainAsset { mesh, field })
                .unwrap();
        }
        assert_eq!(scene.terrains.len(), 257);
        assert_eq!(decode(&encode(&scene).unwrap()).unwrap(), scene);
    }

    #[test]
    fn weather_bundle_loads_all_current_scene_versions() {
        let scene = Scene {
            weather: Some(
                crate::WeatherTimeline::new(vec![crate::WeatherKey {
                    hour: 12.,
                    weather: crate::Weather::default(),
                }])
                .unwrap(),
            ),
            ..Default::default()
        };
        let path = std::env::temp_dir().join(format!("gana-weather-bundle-{}", std::process::id()));
        save_bundle(&path, &scene).unwrap();
        assert_eq!(load_bundle(&path).unwrap(), scene);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    #[ignore = "large scene round trip stress test"]
    fn scene_exceeds_legacy_byte_and_object_thresholds() {
        let mut scene = Scene::default();
        let name = "Landscape object ".repeat(12);
        scene.objects = (1..=100_001)
            .map(|id| SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: name.clone(),
                transform: Transform::default(),
            })
            .collect();
        let text = encode(&scene).unwrap();
        assert!(text.len() > LEGACY_INLINE_SCENE_BYTES);
        let path =
            std::env::temp_dir().join(format!("gana-large-scene-{}.gana", std::process::id()));
        save_text(&path, &text).unwrap();
        drop(text);
        assert_eq!(load_scene(&path).unwrap(), scene);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn mesh_reader_stages_only_matching_verified_revisions() {
        let dir = std::env::temp_dir().join(format!("gana-mesh-reader-{}", std::process::id()));
        let mesh = crate::Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let mut scene = Scene::default();
        let id = scene
            .add_asset(crate::MeshAsset::new("Original".into(), mesh).unwrap())
            .unwrap();
        save_bundle(&dir, &scene).unwrap();
        let reader = BundleMeshReader::open(&dir).unwrap();
        assert_eq!(reader.entries().len(), 1);
        assert!(reader.load_verified_cancellable(id, &|| true).is_err());
        let original = reader.load_verified(id).unwrap();
        let mut load = BundleSceneLoad::open(&dir).unwrap();
        assert!(load.stage_verified_meshes(&[&original, &original]).is_err());
        assert_eq!(load.pending_mesh_entries().len(), 1);
        scene.assets[0].name = "Renamed".into();
        update_bundle(&dir, &scene).unwrap();
        let mut updated = BundleSceneLoad::open(&dir).unwrap();
        assert!(updated.stage_verified_meshes(&[&original]).is_err());
        assert_eq!(updated.pending_mesh_entries().len(), 1);
        load.stage_verified_meshes(&[&original]).unwrap();
        assert_eq!(load.finish().unwrap().assets[0].name, "Original");
        let entry = original.entry();
        let file = dir.join(mesh_document_name(entry.mesh, entry.fingerprint));
        let mut bytes = std::fs::read(&file).unwrap();
        bytes[0] ^= 1;
        std::fs::write(file, bytes).unwrap();
        assert!(reader.load_verified(id).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mesh_payload_reads_legacy_and_rejects_invalid_compression() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("gana-mesh-payload-{}-{nonce}", std::process::id()));
        let document = "mesh data\n".repeat(4096);
        let payload = mesh_payload(&document);
        assert!(payload.starts_with(MESH_ZLIB_MAGIC));
        assert!(payload.len() < document.len());
        std::fs::write(&path, &payload).unwrap();
        assert_eq!(read_mesh_document(&path).unwrap(), document);
        std::fs::write(&path, document.as_bytes()).unwrap();
        assert_eq!(read_mesh_document(&path).unwrap(), document);
        let mut invalid = payload.clone();
        invalid[8..16].copy_from_slice(&u64::MAX.to_le_bytes());
        std::fs::write(&path, invalid).unwrap();
        assert!(read_mesh_document(&path).is_err());
        std::fs::write(&path, &payload[..payload.len() / 2]).unwrap();
        assert!(read_mesh_document(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[ignore = "large asset bundle stress test"]
    fn mesh_bundle_exceeds_legacy_scene_limit() {
        let mut scene = Scene::default();
        for color in 0..5u8 {
            let mut pixels = vec![255; 1024 * 1024 * 4];
            pixels[0] = color;
            let mesh = crate::Mesh::new(
                vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
                vec![[0, 1, 2]],
            )
            .unwrap()
            .with_materials(vec![crate::Material::default()], vec![0])
            .unwrap()
            .with_textures(
                vec![[0., 0.], [1., 0.], [0., 1.]],
                vec![crate::Texture::new(1024, 1024, pixels).unwrap()],
                vec![Some(0)],
            )
            .unwrap();
            scene
                .add_asset(crate::MeshAsset::new(format!("Texture {color}"), mesh).unwrap())
                .unwrap();
        }
        assert!(encode(&scene).unwrap().len() > LEGACY_INLINE_SCENE_BYTES);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "gana-large-mesh-bundle-{}-{nonce}",
            std::process::id()
        ));
        save_bundle(&directory, &scene).unwrap();
        assert!(bundle_serialized_size(&directory).unwrap() < LEGACY_INLINE_SCENE_BYTES as u64);
        assert!(
            std::fs::metadata(directory.join("scene.gana-scene"))
                .unwrap()
                .len()
                < 4096
        );
        assert_eq!(load_bundle(&directory).unwrap(), scene);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn mesh_bundle_preserves_revisions_sizes_and_rejects_corruption() {
        let mesh = crate::Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let mut scene = Scene::default();
        scene
            .add_asset(crate::MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("gana-mesh-bundle-{}-{nonce}", std::process::id()));
        let expected = bundle_encoded_size(&scene).unwrap();
        assert!(expected.mesh_bytes > 0);
        save_bundle(&directory, &scene).unwrap();
        let manifest = std::fs::read_to_string(directory.join("scene.gana-scene")).unwrap();
        assert!(manifest.contains("mesh-external "));
        assert!(!manifest.lines().any(|line| line.starts_with("mesh ")));
        assert!(decode(&manifest).is_err());
        assert_eq!(load_bundle(&directory).unwrap(), scene);
        assert_eq!(
            bundle_serialized_size(&directory).unwrap(),
            (expected.manifest_bytes + expected.mesh_bytes) as u64
        );
        let mut snapshot = BundleSceneLoad::open(&directory).unwrap();
        let blocked = snapshot.step(1, 1).unwrap();
        assert_eq!(blocked.documents_read, 0);
        assert_eq!(blocked.remaining, 1);
        assert!(blocked.next_required_bytes.unwrap() > 1);
        let step = snapshot.step(1, u64::MAX).unwrap();
        assert_eq!(step.documents_read, 1);
        assert_eq!(step.remaining, 0);
        let original = scene.clone();
        scene.assets[0].name = "Renamed".into();
        update_bundle(&directory, &scene).unwrap();
        assert_eq!(snapshot.finish().unwrap(), original);
        assert_eq!(load_bundle(&directory).unwrap(), scene);
        let inventory = bundle_inventory(&directory).unwrap();
        assert_eq!(inventory.referenced_documents, 1);
        assert_eq!(inventory.retained_documents, 1);
        let (id, fingerprint) = external_mesh_reference(
            std::fs::read_to_string(directory.join("scene.gana-scene"))
                .unwrap()
                .lines()
                .find(|line| line.starts_with("mesh-external "))
                .unwrap(),
        )
        .unwrap();
        std::fs::write(
            directory.join(mesh_document_name(id, fingerprint)),
            "corrupt",
        )
        .unwrap();
        assert!(load_bundle(&directory).unwrap_err().contains("fingerprint"));
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn mesh_bundle_steps_cancel_without_installing_partial_documents() {
        let mut scene = Scene::default();
        for height in [1., 2.] {
            let mesh = crate::Mesh::new(
                vec![[0., 0., 0.], [1., 0., 0.], [0., height, 0.]],
                vec![[0, 1, 2]],
            )
            .unwrap();
            scene
                .add_asset(crate::MeshAsset::new("Triangle".into(), mesh).unwrap())
                .unwrap();
        }
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("gana-mesh-cancel-{}-{nonce}", std::process::id()));
        save_bundle(&directory, &scene).unwrap();
        assert!(BundleSceneLoad::open(&directory).unwrap().finish().is_err());
        let mut load = BundleSceneLoad::open(&directory).unwrap();
        let checks = std::cell::Cell::new(0);
        let result = load.step_cancellable(2, u64::MAX, &|| {
            checks.set(checks.get() + 1);
            // The first small document has been read and decoded at this point.
            checks.get() == 5
        });
        assert!(result.is_err());
        let step = load.step(2, u64::MAX).unwrap();
        assert_eq!(step.documents_read, 2);
        assert_eq!(step.remaining, 0);
        assert_eq!(load.finish().unwrap(), scene);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn terrain_bundles_round_trip_and_reject_missing_or_changed_documents() {
        let mut scene = Scene::default();
        for height in [1., 2.] {
            let field = crate::HeightField::flat(17, 17, 1., height).unwrap();
            let mesh = field.to_mesh().unwrap().content_id();
            scene
                .add_terrain_asset("Ground".into(), crate::TerrainAsset { mesh, field })
                .unwrap();
        }
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("gana-bundle-{}-{nonce}", std::process::id()));
        save_bundle(&directory, &scene).unwrap();
        let manifest = std::fs::read_to_string(directory.join("scene.gana-scene")).unwrap();
        assert!(manifest.contains("terrain-external "));
        assert!(!manifest.lines().any(|line| line.starts_with("terrain ")));
        assert!(decode(&manifest).is_err());
        assert_eq!(load_bundle(&directory).unwrap(), scene);
        assert!(save_bundle(&directory, &scene).is_err());
        let document = std::fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.extension().is_some_and(|ext| ext == "gana-terrain"))
            .unwrap();
        let original = std::fs::read_to_string(&document).unwrap();
        std::fs::write(&document, format!("{original}\n")).unwrap();
        assert!(load_bundle(&directory).unwrap_err().contains("fingerprint"));
        std::fs::remove_file(&document).unwrap();
        assert!(load_bundle(&directory).is_err());
        std::fs::write(document, original).unwrap();
        assert_eq!(load_bundle(&directory).unwrap(), scene);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn terrain_bundle_accounting_rejects_overflow_without_changing_totals() {
        let field = crate::HeightField::flat(2, 2, 1., 0.).unwrap();
        let terrain = crate::TerrainAsset { mesh: 1, field };
        let mut totals = (512 * 1024 * 1024, 4 * 1024 * 1024);
        account_bundle_terrain(&mut totals, 10, &terrain).unwrap();
        let previous = totals;
        assert!(account_bundle_terrain(&mut totals, usize::MAX, &terrain).is_err());
        assert_eq!(totals, previous);
    }

    #[test]
    fn budgeted_bundle_load_stages_atomically_and_preserves_snapshot() {
        let mut scene = Scene::default();
        for height in [1., 2.] {
            let field = crate::HeightField::flat(9, 9, 1., height).unwrap();
            let mesh = field.to_mesh().unwrap().content_id();
            scene
                .add_terrain_asset(
                    format!("Ground {height}"),
                    crate::TerrainAsset { mesh, field },
                )
                .unwrap();
        }
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("gana-staged-bundle-{}-{nonce}", std::process::id()));
        save_bundle(&directory, &scene).unwrap();
        let manifest_checks = std::cell::Cell::new(0);
        assert!(BundleSceneLoad::open_cancellable(&directory, &|| {
            manifest_checks.set(manifest_checks.get() + 1);
            manifest_checks.get() >= 2
        })
        .is_err());
        let reader = BundleTerrainReader::open(&directory).unwrap();
        let entries: Vec<_> = reader.entries().collect();
        let mut load = BundleSceneLoad::open(&directory).unwrap();
        assert!(load.step(0, 1).is_err());
        let checks = std::cell::Cell::new(0);
        assert!(load
            .step_cancellable(2, u64::MAX, &|| {
                checks.set(checks.get() + 1);
                checks.get() >= 3
            })
            .is_err());
        assert_eq!(checks.get(), 3);
        let blocked = load.step(2, 1).unwrap();
        assert_eq!(blocked.documents_read, 0);
        assert_eq!(
            blocked.next_required_bytes,
            Some(entries[0].serialized_bytes)
        );
        let path = directory.join(terrain_document_name(
            entries[1].mesh,
            entries[1].fingerprint,
        ));
        let original = std::fs::read(&path).unwrap();
        std::fs::write(&path, "corrupt").unwrap();
        assert!(load.step(2, u64::MAX).is_err());
        std::fs::write(&path, original).unwrap();
        let first = load.step(1, u64::MAX).unwrap();
        assert_eq!(first.documents_read, 1);
        assert_eq!(first.remaining, 1);
        update_bundle(&directory, &Scene::default()).unwrap();
        assert_eq!(load.step(2, u64::MAX).unwrap().remaining, 0);
        assert_eq!(load.finish().unwrap(), scene);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn updating_bundle_preserves_old_readers_and_counts_only_current_documents() {
        let make_scene = |height| {
            let field = crate::HeightField::flat(9, 9, 1., height).unwrap();
            let mesh = field.to_mesh().unwrap().content_id();
            let mut scene = Scene::default();
            scene
                .add_terrain_asset("Ground".into(), crate::TerrainAsset { mesh, field })
                .unwrap();
            scene
        };
        let first = make_scene(1.);
        let second = make_scene(2.);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("gana-update-bundle-{}-{nonce}", std::process::id()));
        save_bundle(&directory, &first).unwrap();
        let reader = BundleTerrainReader::open(&directory).unwrap();
        let first_id = first.terrains[0].mesh;
        assert_eq!(reader.terrain_ids().collect::<Vec<_>>(), vec![first_id]);
        let (loaded, bytes) = reader.load_with_size(first_id).unwrap();
        assert_eq!(loaded, first.terrains[0]);
        assert_eq!(
            reader.entries().next().unwrap().serialized_bytes,
            bytes as u64
        );
        assert!(reader.load(0).is_err());
        let initial = bundle_inventory(&directory).unwrap();
        assert_eq!(initial.referenced_documents, 1);
        assert_eq!(initial.retained_documents, 0);
        let old_manifest = read_bundle_manifest(&directory).unwrap();
        update_bundle(&directory, &second).unwrap();
        assert_eq!(reader.load(first_id).unwrap(), first.terrains[0]);
        assert_eq!(
            BundleTerrainReader::open(&directory)
                .unwrap()
                .load(second.terrains[0].mesh)
                .unwrap(),
            second.terrains[0]
        );
        assert_eq!(load_bundle(&directory).unwrap(), second);
        assert_eq!(
            decode_with_bundle(&old_manifest, Some(&directory))
                .unwrap()
                .0,
            first
        );
        let (_, actual) = load_bundle_with_size(&directory).unwrap();
        assert_eq!(bundle_serialized_size(&directory).unwrap(), actual);
        std::fs::write(directory.join("notes.txt"), "notes").unwrap();
        let inventory = bundle_inventory(&directory).unwrap();
        assert_eq!(inventory.referenced_documents, 1);
        assert_eq!(inventory.retained_documents, 1);
        assert_eq!(inventory.retained_bytes, initial.referenced_bytes);
        assert_eq!(inventory.other_entries, 1);
        assert_eq!(
            inventory.manifest_bytes + inventory.referenced_bytes,
            actual
        );
        std::fs::remove_file(directory.join("notes.txt")).unwrap();
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 3);
        let manifest = read_bundle_manifest(&directory).unwrap();
        let mut invalid = second.clone();
        invalid.terrains[0].mesh = 0;
        assert!(update_bundle(&directory, &invalid).is_err());
        assert_eq!(read_bundle_manifest(&directory).unwrap(), manifest);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    #[ignore = "large terrain bundle stress test"]
    fn terrain_bundle_exceeds_inline_scene_cap() {
        let mut scene = Scene::default();
        for height in 0..17 {
            let mut field = crate::HeightField::flat(9, 9, 1., height as f32).unwrap();
            for layer in 0..4 {
                let pixels = [20 + layer as u8, 80, 30, 255].repeat(256 * 256);
                field
                    .set_layer_texture(layer, Some(crate::Texture::new(256, 256, pixels).unwrap()))
                    .unwrap();
            }
            let mesh = field.to_mesh().unwrap().content_id();
            scene
                .add_terrain_asset("Ground".into(), crate::TerrainAsset { mesh, field })
                .unwrap();
        }
        assert!(encode(&scene).unwrap().len() > LEGACY_INLINE_SCENE_BYTES);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("gana-large-bundle-{}-{nonce}", std::process::id()));
        save_bundle(&directory, &scene).unwrap();
        let bytes: u64 = std::fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().metadata().unwrap().len())
            .sum();
        assert!(bytes > LEGACY_INLINE_SCENE_BYTES as u64);
        println!("Bundle bytes: {bytes}");
        assert_eq!(load_bundle(&directory).unwrap(), scene);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn terrain_mesh_references_preserve_assets_and_read_legacy_scenes() {
        let field = crate::HeightField::flat(33, 33, 1., 4.).unwrap();
        let asset = crate::MeshAsset::new("Terrain ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â°ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã‚Â¦ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¸ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã‚Â¦ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬ÃƒÂ¢Ã¢â‚¬Å¾Ã‚Â¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â±".into(), field.to_mesh().unwrap()).unwrap();
        let mut scene = Scene::default();
        let id = scene.add_asset(asset.clone()).unwrap();
        scene.terrains.push(crate::TerrainAsset { mesh: id, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(id),
            material: None,
            name: "Ground".into(),
            transform: Transform::default(),
        });
        let compact = encode(&scene).unwrap();
        let mut reference = String::new();
        encode_terrain_mesh_reference(&asset, &mut reference).unwrap();
        let mut full_mesh = String::new();
        mesh_io::encode(&asset, &mut full_mesh).unwrap();
        assert!(compact.contains(&reference));
        assert!(full_mesh.len() > reference.len() * 100);
        assert_eq!(
            embedded_mesh_sizes(&scene).unwrap()[0].bytes,
            reference.len()
        );
        assert_eq!(decode(&compact).unwrap(), scene);
        let legacy = compact
            .replace(&reference, &full_mesh)
            .replace("gana-scene 53", "gana-scene 51");
        assert_eq!(decode(&legacy).unwrap(), scene);
        // Ordinary mesh records still use the full terrain validation path.
        let expanded = compact.replace(&reference, &full_mesh);
        assert_eq!(decode(&expanded).unwrap(), scene);
        let terrain_line = compact
            .lines()
            .find(|line| line.starts_with("terrain "))
            .unwrap();
        let duplicate = compact.replace(terrain_line, &format!("{terrain_line}\n{terrain_line}"));
        assert!(decode(&duplicate).is_err());
        let invalid = compact.replace(&format!("terrain-mesh {id} "), "terrain-mesh 0 ");
        assert!(decode(&invalid).is_err());
        assert!(decode(&compact.replace("gana-scene 53", "gana-scene 51")).is_err());
    }

    #[test]
    fn embedded_mesh_sizes_match_serialized_records() {
        let mut scene = Scene::default();
        assert!(embedded_mesh_sizes(&scene).unwrap().is_empty());
        for width in [1., 2.] {
            let mesh = crate::Mesh::new(
                vec![[0., 0., 0.], [width, 0., 0.], [0., 1., 0.]],
                vec![[0, 1, 2]],
            )
            .unwrap();
            scene
                .add_asset(crate::MeshAsset::new("Triangle".into(), mesh).unwrap())
                .unwrap();
        }
        let sizes = embedded_mesh_sizes(&scene).unwrap();
        let text = encode(&scene).unwrap();
        assert_eq!(sizes.len(), 2);
        for (size, asset) in sizes.iter().zip(&scene.assets) {
            let mut record = String::new();
            mesh_io::encode(asset, &mut record).unwrap();
            assert_eq!(size.id, asset.id);
            assert_eq!(size.bytes, record.len());
            assert!(text.contains(&record));
        }
    }

    #[test]
    fn terrain_size_reports_record_and_generated_mesh_separately() {
        let mut scene = Scene::default();
        assert!(embedded_terrain_sizes(&scene).unwrap().is_empty());
        let field = crate::HeightField::flat(4, 3, 2., 1.).unwrap();
        let mesh = field.to_mesh().unwrap();
        let id = scene
            .add_asset(crate::MeshAsset::new("Terrain".into(), mesh).unwrap())
            .unwrap();
        scene.terrains.push(crate::TerrainAsset { mesh: id, field });
        let sizes = embedded_terrain_sizes(&scene).unwrap();
        let mut record = String::new();
        scene.terrains[0].encode(&mut record).unwrap();
        assert_eq!(
            sizes,
            vec![EmbeddedTerrainSize {
                mesh: id,
                width: 4,
                depth: 3,
                bytes: record.len(),
                height_bytes: "rle ".len() + 16,
                paint_bytes: 0,
                layer_bytes: 0,
            }]
        );
        let text = encode(&scene).unwrap();
        assert!(text.contains(&record));
        let mesh_sizes = embedded_mesh_sizes(&scene).unwrap();
        assert_eq!(mesh_sizes[0].id, id);
        let mut reference = String::new();
        encode_terrain_mesh_reference(scene.asset(id).unwrap(), &mut reference).unwrap();
        assert_eq!(mesh_sizes[0].bytes, reference.len());
        assert_eq!(mesh_sizes[0].texture_bytes, 0);
        assert!(sizes[0].bytes > mesh_sizes[0].bytes);
    }

    #[test]
    fn terrain_size_breakdown_matches_encoded_components() {
        let mut field = crate::HeightField::flat(4, 3, 1., 0.).unwrap();
        field.paint([1., 1.], 2., 1., 1).unwrap();
        field
            .set_layer_texture(
                1,
                Some(crate::Texture::new(1, 1, vec![1, 2, 3, 255]).unwrap()),
            )
            .unwrap();
        field.set_layer_tiles(2).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(crate::MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(crate::TerrainAsset { mesh, field });
        let size = &embedded_terrain_sizes(&scene).unwrap()[0];
        let mut record = String::new();
        scene.terrains[0].encode(&mut record).unwrap();
        assert_eq!(size.bytes, record.len());
        assert_eq!(size.height_bytes, "rle ".len() + 16);
        assert_eq!(size.paint_bytes, " paint ".len() + 4 * 3 * 8);
        assert_eq!(size.layer_bytes, " tiling 2 layers 1 1 1 1 010203ff".len());
        assert!(size.height_bytes + size.paint_bytes + size.layer_bytes < size.bytes);
    }

    #[test]
    fn mesh_size_reports_exact_texture_record_bytes() {
        let mesh = crate::Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap()
        .with_materials(vec![crate::Material::default()], vec![0])
        .unwrap()
        .with_textures(
            vec![[0., 0.], [1., 0.], [0., 1.]],
            vec![crate::Texture::new(1, 1, vec![255, 0, 0, 255]).unwrap()],
            vec![Some(0)],
        )
        .unwrap();
        let mut scene = Scene::default();
        scene
            .add_asset(crate::MeshAsset::new("Textured".into(), mesh).unwrap())
            .unwrap();
        let sizes = embedded_mesh_sizes(&scene).unwrap();
        let texture_record = "x 1 1 ff0000ff\n";
        assert_eq!(sizes[0].texture_bytes, texture_record.len());
        assert!(encode(&scene).unwrap().contains(texture_record));
        assert!(sizes[0].bytes > sizes[0].texture_bytes);
    }

    #[test]
    fn continuous_box_setting_round_trips_and_validates_legacy_scenes() {
        let scene = Scene {
            continuous_box_collisions: true,
            ..Default::default()
        };
        let text = encode(&scene).unwrap();
        assert!(text.starts_with("gana-scene 53\n"));
        assert_eq!(decode(&text).unwrap(), scene);
        let record = "scene-continuous-boxes 1";
        assert!(decode(&text.replace(record, "scene-continuous-boxes 2")).is_err());
        assert!(decode(&text.replace(record, &format!("{record}\n{record}"))).is_err());
        let legacy = text
            .replace("gana-scene 53", "gana-scene 48")
            .replace(record, "");
        assert!(!decode(&legacy).unwrap().continuous_box_collisions);
    }

    #[test]
    fn emissive_overrides_round_trip_and_legacy_materials_default_to_zero() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: Some(crate::Material {
                emissive: [0.2, 0.4, 0.8],
                ..Default::default()
            }),
            name: "Light surface".into(),
            transform: Transform::default(),
        });
        let text = encode(&scene).unwrap();
        assert_eq!(decode(&text).unwrap(), scene);
        let legacy = text
            .lines()
            .filter(|line| {
                !line.starts_with("environment-light ") && !line.starts_with("post-processing ")
            })
            .map(|line| {
                if line == "gana-scene 53" {
                    "gana-scene 28"
                } else if line.starts_with("object ") {
                    line.split_once(" e ").map_or(line, |(prefix, _)| prefix)
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            decode(&legacy).unwrap().objects[0]
                .material
                .unwrap()
                .emissive,
            [0.; 3]
        );
        assert!(mesh_io::read_material(&[
            "00000000", "00000000", "00000000", "00000000", "00000000", "00000000", "e",
            "7fc00000", "00000000", "00000000"
        ])
        .is_err());
    }

    #[test]
    fn player_hud_round_trips_and_defaults_for_old_scenes() {
        let scene = Scene {
            player_hud: crate::PlayerHud {
                crosshair: false,
                interaction_prompt: true,
            },
            ..Default::default()
        };
        let text = encode(&scene).unwrap();
        assert_eq!(decode(&text).unwrap(), scene);
        assert!(decode(&text.replace("player-hud 0 1", "player-hud 2 1")).is_err());
        assert!(decode(&format!("{text}\nplayer-hud 1 1")).is_err());
        let legacy = text
            .lines()
            .filter(|l| !l.starts_with("player-hud "))
            .collect::<Vec<_>>()
            .join("\n")
            .replace("gana-scene 27", "gana-scene 24");
        assert_eq!(
            decode(&legacy).unwrap().player_hud,
            crate::PlayerHud::default()
        );
    }

    #[test]
    fn scene_localization_round_trips_and_rejects_invalid_records() {
        let scene = Scene {
            localization_catalog: Some("gana-localization 1\nfallback en\n".into()),
            ..Default::default()
        };
        let text = encode(&scene).unwrap();
        assert_eq!(decode(&text).unwrap(), scene);
        let record = text
            .lines()
            .find(|line| line.starts_with("scene-localization "))
            .unwrap();
        assert!(decode(&format!("{text}\n{record}\n")).is_err());
        assert!(decode(&text.replace(record, "scene-localization zz")).is_err());
        assert!(encode(&Scene {
            localization_catalog: Some("invalid".into()),
            ..Default::default()
        })
        .is_err());
        let legacy = encode(&Scene::default())
            .unwrap()
            .replace("gana-scene 53", "gana-scene 44");
        assert!(decode(&legacy).unwrap().localization_catalog.is_none());
    }

    #[test]
    fn scene_cinematic_round_trips_and_rejects_invalid_records() {
        let scene = Scene {
            cinematic_timeline: Some("gana-cinematic 1\nduration 2\n".into()),
            ..Default::default()
        };
        let encoded = encode(&scene).unwrap();
        assert_eq!(decode(&encoded).unwrap(), scene);
        let record = encoded
            .lines()
            .find(|l| l.starts_with("scene-cinematic "))
            .unwrap();
        assert!(decode(&format!("{encoded}\n{record}\n")).is_err());
        assert!(decode(&encoded.replace(record, "scene-cinematic zz")).is_err());
        assert!(decode(&encoded.replace(record, "scene-cinematic 0")).is_err());
        let invalid = Scene {
            cinematic_timeline: Some("invalid".into()),
            ..Default::default()
        };
        assert!(encode(&invalid).is_err());
        let oversized = Scene {
            cinematic_timeline: Some(format!(
                "gana-cinematic 1\n{}",
                "x".repeat(MAX_SCENE_CINEMATIC_BYTES)
            )),
            ..Default::default()
        };
        assert!(encode(&oversized).is_err());
        let legacy = encode(&Scene::default())
            .unwrap()
            .replace("gana-scene 53", "gana-scene 43");
        assert!(decode(&legacy).unwrap().cinematic_timeline.is_none());
    }

    #[test]
    fn scene_camera_round_trips_and_rejects_invalid_records() {
        let scene = Scene {
            scene_camera: Some(crate::SceneCamera {
                position: [2., 3., -4.],
                yaw: 0.75,
                pitch: -0.2,
            }),
            ..Default::default()
        };
        let encoded = encode(&scene).unwrap();
        assert_eq!(decode(&encoded).unwrap(), scene);
        let record = encoded
            .lines()
            .find(|line| line.starts_with("scene-camera "))
            .unwrap();
        assert!(decode(&format!("{encoded}\n{record}\n")).is_err());
        assert!(decode(&encoded.replace("scene-camera 2", "scene-camera NaN")).is_err());
        let legacy = encoded
            .lines()
            .filter(|line| !line.starts_with("scene-camera "))
            .collect::<Vec<_>>()
            .join("\n")
            .replace("gana-scene 53", "gana-scene 42");
        assert!(decode(&legacy).unwrap().scene_camera.is_none());
    }

    #[test]
    fn player_start_round_trips_and_rejects_invalid_data() {
        let scene = Scene {
            player_start: Some(crate::PlayerStart {
                position: [12., 3., -7.],
                yaw: 1.5,
                pitch: -0.25,
            }),
            ..Default::default()
        };
        let text = encode(&scene).unwrap();
        assert_eq!(decode(&text).unwrap(), scene);
        let record = text
            .lines()
            .find(|l| l.starts_with("player-start "))
            .unwrap();
        assert!(decode(&format!("{text}\n{record}\n")).is_err());
        assert!(decode(&text.replace("player-start 12", "player-start NaN")).is_err());
        let legacy = text
            .lines()
            .filter(|l| !l.starts_with("player-start "))
            .collect::<Vec<_>>()
            .join("\n")
            .replace("gana-scene 27", "gana-scene 22");
        assert!(decode(&legacy).unwrap().player_start.is_none());
        let mut invalid = scene;
        invalid.player_start.as_mut().unwrap().pitch = 2.;
        assert!(encode(&invalid).is_err());
    }

    #[test]
    fn scene_graph_round_trips_and_legacy_scenes_have_none() {
        let scene = Scene {
            visual_graph: Some("gana-graph 1\nnode 1 start\nposition 1 32 54\n".into()),
            ..Default::default()
        };
        let text = encode(&scene).unwrap();
        assert_eq!(decode(&text).unwrap(), scene);
        let record = text
            .lines()
            .find(|l| l.starts_with("visual-graph "))
            .unwrap();
        assert!(decode(&format!("{text}{record}\n")).is_err());
        assert!(decode(&text.replace(record, "visual-graph zz")).is_err());
        let legacy = encode(&Scene::default())
            .unwrap()
            .replace("gana-scene 27", "gana-scene 21");
        assert!(decode(&legacy).unwrap().visual_graph.is_none());
    }

    #[test]
    fn scene_ui_round_trips_and_rejects_invalid_records() {
        let scene = Scene {
            visual_ui: Some("gana-ui 1\n".into()),
            ..Default::default()
        };
        let text = encode(&scene).unwrap();
        assert_eq!(decode(&text).unwrap(), scene);
        let record = text
            .lines()
            .find(|line| line.starts_with("visual-ui "))
            .unwrap();
        assert!(decode(&format!("{text}{record}\n")).is_err());
        assert!(decode(&text.replace(record, "visual-ui zz")).is_err());
        let legacy = encode(&Scene::default())
            .unwrap()
            .replace("gana-scene 27", "gana-scene 26");
        assert!(decode(&legacy).unwrap().visual_ui.is_none());
        assert!(encode(&Scene {
            visual_ui: Some("invalid".into()),
            ..Default::default()
        })
        .is_err());
    }

    #[test]
    fn scenes_round_trip_more_than_the_preview_light_budget() {
        let mut scene = Scene {
            point_lights: vec![Default::default(); 12],
            spot_lights: vec![Default::default(); 12],
            ..Default::default()
        };
        scene.point_lights[8].position = [4., 5., 6.];
        scene.spot_lights[9].outer_angle = 45.;
        assert_eq!(decode(&encode(&scene).unwrap()).unwrap(), scene);
    }

    #[test]
    fn spot_lights_round_trip_and_validate() {
        let mut scene = Scene::default();
        scene.spot_lights.push(crate::SpotLight {
            direction: [0.2, -1., 0.1],
            inner_angle: 12.,
            outer_angle: 40.,
            ..Default::default()
        });
        let encoded = encode(&scene).unwrap();
        assert_eq!(decode(&encoded).unwrap(), scene);
        assert!(decode(&encoded.replace("spot-light ", "spot-light invalid ")).is_err());
        scene.spot_lights[0].inner_angle = 45.;
        assert!(encode(&scene).is_err());
        scene.spot_lights[0] = Default::default();
        scene.spot_lights[0].direction = [0.; 3];
        assert!(encode(&scene).is_err());
        scene
            .spot_lights
            .resize(crate::MAX_SPOT_LIGHTS + 1, Default::default());
        assert!(encode(&scene).is_err());
        assert!(decode(
            &encode(&Scene::default())
                .unwrap()
                .replace("gana-scene 27", "gana-scene 15")
        )
        .unwrap()
        .spot_lights
        .is_empty());
    }

    #[test]
    fn point_lights_round_trip_and_validate() {
        let mut scene = Scene::default();
        scene.point_lights.push(crate::PointLight {
            color: [1., 0.5, 0.2],
            ..Default::default()
        });
        assert_eq!(decode(&encode(&scene).unwrap()).unwrap(), scene);
        assert!(decode(
            "gana-scene 15\nlighting 0 1 0 1 0.2 1 medium 0\npoint-light 0 0 0 1 1 1 NaN 4\n"
        )
        .is_err());
        scene
            .point_lights
            .resize(crate::MAX_POINT_LIGHTS + 1, Default::default());
        assert!(encode(&scene).is_err());
    }

    #[test]
    fn post_processing_round_trips_and_validates() {
        let mut scene = Scene {
            post_processing: crate::PostProcessing {
                bloom: false,
                threshold: 2.5,
                strength: 1.2,
                antialiasing: crate::Antialiasing::FxaaHigh,
                render_scale: 0.75,
            },
            ..Scene::default()
        };
        let encoded = encode(&scene).unwrap();
        assert_eq!(decode(&encoded).unwrap(), scene);
        let line = encoded
            .lines()
            .find(|line| line.starts_with("post-processing "))
            .unwrap();
        assert!(decode(&encoded.replace(line, "post-processing 1 NaN 0.5 fxaa-low 1")).is_err());
        assert!(decode(&encoded.replace(line, "post-processing 1 0.8 0.6 unknown 1")).is_err());
        assert!(decode(&encoded.replace(line, "post-processing 1 0.8 0.6 fxaa-high NaN")).is_err());
        let v32 = encoded
            .replace("gana-scene 53", "gana-scene 32")
            .replace(line, "post-processing 0 2.5 1.2");
        let legacy_post = decode(&v32).unwrap().post_processing;
        assert!(!legacy_post.bloom);
        assert_eq!(legacy_post.antialiasing, crate::Antialiasing::Off);
        assert_eq!(legacy_post.render_scale, 1.);
        assert!(decode(&encoded.replace(line, "post-processing 2 1 1")).is_err());
        assert!(decode(&encoded.replace(line, "")).is_err());
        assert!(decode(&format!("{encoded}\n{line}\n")).is_err());
        let legacy = encoded
            .replace("gana-scene 53", "gana-scene 31")
            .replace(line, "");
        assert_eq!(decode(&legacy).unwrap().post_processing, Default::default());
        scene.post_processing.strength = -1.;
        assert!(encode(&scene).is_err());
    }

    #[test]
    fn height_fog_round_trips_and_rejects_invalid_values() {
        let mut scene = Scene::default();
        scene.lighting.fog =
            crate::FogSettings::from_values([0.2, 0.4, 0.6, 0.015, 120., 0.03]).unwrap();
        let encoded = encode(&scene).unwrap();
        assert!(encoded.starts_with("gana-scene 65\n"));
        assert_eq!(decode(&encoded).unwrap(), scene);
        let fog = encoded
            .lines()
            .find(|line| line.starts_with("scene-fog "))
            .unwrap();
        assert!(decode(&encoded.replace(fog, "scene-fog 0 0 0 NaN 0 0")).is_err());
        assert!(decode(&format!("{encoded}\n{fog}\n")).is_err());
        assert_eq!(
            decode(&encode(&Scene::default()).unwrap())
                .unwrap()
                .lighting
                .fog,
            Default::default()
        );
        scene.lighting.fog.falloff = f32::INFINITY;
        assert!(encode(&scene).is_err());
    }

    #[test]
    fn environment_lighting_round_trips_and_validates() {
        let mut scene = Scene::default();
        scene.lighting.environment = crate::EnvironmentLighting::sunset();
        scene.lighting.environment.reflection = 2.5;
        scene.lighting.environment.background = true;
        let encoded = encode(&scene).unwrap();
        assert_eq!(decode(&encoded).unwrap(), scene);
        let env = encoded
            .lines()
            .find(|line| line.starts_with("environment-light "))
            .unwrap();
        assert!(decode(&encoded.replace(env, "environment-light 0 0 0 0 0 0 NaN")).is_err());
        assert!(decode(&encoded.replace(env, "")).is_err());
        assert!(decode(&format!("{encoded}\n{env}\n")).is_err());
        let legacy = encoded
            .replace("gana-scene 53", "gana-scene 30")
            .replace(env, "")
            .lines()
            .filter(|line| !line.starts_with("post-processing "))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            decode(&legacy).unwrap().lighting.environment,
            Default::default()
        );
        scene.lighting.environment.sky[0] = f32::INFINITY;
        assert!(encode(&scene).is_err());
    }

    #[test]
    fn lighting_round_trips_and_legacy_scenes_use_defaults() {
        let mut lighting = SceneLighting::from_values([1., -0.5, 0.25, 3., 0.4]).unwrap();
        lighting.exposure = 2.5;
        lighting.shadows = false;
        lighting.shadow_quality = ShadowQuality::High;
        let scene = Scene {
            lighting,
            ..Scene::default()
        };
        assert_eq!(decode(&encode(&scene).unwrap()).unwrap(), scene);
        assert_eq!(
            decode("gana-scene 7\n").unwrap().lighting,
            SceneLighting::default()
        );
        assert!(
            decode("gana-scene 8\nlighting 1 0 0 1 0.2\n")
                .unwrap()
                .lighting
                .shadows
        );
        assert!(decode("gana-scene 9\nlighting 1 0 0 1 0.2 2\n").is_err());
        assert!(decode("gana-scene 9\nlighting 1 0 0 1 0.2 1 ultra\n").is_err());
        assert_eq!(
            decode("gana-scene 13\nlighting 1 0 0 1 0.2 1 medium\n")
                .unwrap()
                .lighting
                .exposure,
            0.
        );
        assert!(decode("gana-scene 14\nlighting 1 0 0 1 0.2 1 medium NaN\n").is_err());
        assert!(decode("gana-scene 14\nlighting 1 0 0 1 0.2 1 medium 9\n").is_err());
        assert!(decode("gana-scene 9\nlighting 1 0 0 1 0.2\n").is_err());
        assert!(decode("gana-scene 8\n").is_err());
        assert!(decode("gana-scene 8\nlighting 0 0 0 1 0.2\n").is_err());
        assert!(decode("gana-scene 8\nlighting 1 0 0 NaN 0.2\n").is_err());
        assert!(decode("gana-scene 8\nlighting 1 0 0 1 0.2\nlighting 1 0 0 1 0.2\n").is_err());
    }

    #[test]
    fn custom_water_waves_round_trip_and_validate() {
        let scene = Scene {
            water_waves: crate::WaterWaves::new(vec![crate::WaterWave {
                direction: [2., 3.],
                amplitude: 0.1,
                wavelength: 0.5,
                speed: 0.2,
                phase: 1.,
            }])
            .unwrap(),
            ..Default::default()
        };
        let encoded = encode(&scene).unwrap();
        assert_eq!(decode(&encoded).unwrap(), scene);
        let line = encoded
            .lines()
            .find(|l| l.starts_with("water-waves "))
            .unwrap();
        assert!(decode(&format!("{encoded}\n{line}\n")).is_err());
        assert!(decode(&encoded.replace(line, "water-waves 1 1 0 NaN 1 1 0")).is_err());
        assert!(decode(&encoded.replace(line, "water-waves 17")).is_err());
        let legacy = encoded
            .replace("gana-scene 53", "gana-scene 41")
            .replace(line, "");
        assert_eq!(
            decode(&legacy).unwrap().water_waves,
            crate::WaterWaves::default()
        );
    }

    #[test]
    fn saves_and_replaces_scene() {
        let dir = std::env::temp_dir().join(format!(
            "gana-scene-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("test.gana");
        let mut scene = Scene::default();
        save(&path, &scene).unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Cube".into(),
            transform: Transform::default(),
        });
        save(&path, &scene).unwrap();
        assert_eq!(
            decode(&std::fs::read_to_string(&path).unwrap()).unwrap(),
            scene
        );
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn scene_round_trip() {
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Cube ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã‚Â¦ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â½ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â±".into(),
                transform: Transform::default(),
            }],
            ..Scene::default()
        };
        assert_eq!(decode(&encode(&scene).unwrap()).unwrap(), scene);
    }

    #[test]
    fn rejects_invalid_data() {
        assert!(decode("gana-scene 9\n").is_err());
        assert!(decode("gana-scene 1\nobject 41 NaN 0 0 0 0 0 1 1 1\n").is_err());
        assert!(decode("gana-scene 1\nobject 41 0 0 0 0 0 0 0 1 1\n").is_err());
    }

    #[test]
    fn migrates_legacy_scenes_and_round_trips_parents() {
        let mut scene =
            decode("gana-scene 1\nobject 41 1 0 0 0 0 0 1 1 1\nobject 42 2 0 0 0 0 0 1 1 1\n")
                .unwrap();
        assert_eq!(scene.objects[1].id, 2);
        scene.reparent(2, Some(1)).unwrap();
        assert_eq!(decode(&encode(&scene).unwrap()).unwrap(), scene);
        assert!(decode("gana-scene 2\nobject 1 2 41 0 0 0 0 0 0 1 1 1\n").is_err());
    }
}

#[cfg(test)]
mod vegetation_scene_tests {
    use super::*;
    use crate::{VegetationLod, VegetationProfile, VegetationSettings, VegetationSpecies};

    #[test]
    fn scene_vegetation_density_round_trips_in_scenes_and_bundles() {
        let scene = Scene {
            vegetation_density: Some(std::sync::Arc::new(
                crate::VegetationDensityMap::new([-2., 3.], 0.5, 2, 2, vec![0, 64, 128, 255])
                    .unwrap(),
            )),
            ..Default::default()
        };
        let text = encode(&scene).unwrap();
        assert!(text.starts_with("gana-scene 59\n"));
        assert_eq!(decode(&text).unwrap(), scene);
        let record = text
            .lines()
            .find(|line| line.starts_with("scene-vegetation-density "))
            .unwrap();
        assert!(decode(&text.replace(record, &format!("{record}\n{record}"))).is_err());
        assert!(decode(&text.replace(record, "scene-vegetation-density zz")).is_err());
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "gana-density-bundle-{}-{nonce}",
            std::process::id()
        ));
        save_bundle(&dir, &scene).unwrap();
        assert!(std::fs::read_to_string(dir.join("scene.gana-scene"))
            .unwrap()
            .starts_with("gana-scene 61\n"));
        assert_eq!(load_bundle(&dir).unwrap(), scene);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn vegetation_mesh_bindings_round_trip_and_validate_references() {
        let mut scene = Scene::default();
        let mesh = crate::Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let mesh = scene
            .add_asset(crate::MeshAsset::new("tree".into(), mesh).unwrap())
            .unwrap();
        scene.vegetation_profile = Some(
            VegetationProfile::new(
                VegetationSettings {
                    spacing: 2.,
                    density: 0.8,
                    max_slope_degrees: 35.,
                    seed: 42,
                },
                vec![VegetationSpecies {
                    id: 1,
                    weight: 1.,
                    scale: [0.8, 1.2],
                }],
                VegetationLod::new(10., 30., 60., 0.3, 9).unwrap(),
            )
            .unwrap(),
        );
        let binding = crate::VegetationMeshBinding { species: 1, mesh };
        scene.vegetation_mesh_bindings.push(binding);
        let text = encode(&scene).unwrap();
        assert_eq!(
            decode(&text).unwrap().vegetation_mesh_bindings,
            vec![binding]
        );
        let record = text
            .lines()
            .find(|line| line.starts_with("vegetation-mesh "))
            .unwrap();
        assert!(decode(&text.replace(record, &format!("{record}\n{record}"))).is_err());
        scene.vegetation_mesh_bindings[0].species = 99;
        assert!(encode(&scene).is_err());
        scene.vegetation_mesh_bindings[0] = crate::VegetationMeshBinding {
            species: 1,
            mesh: 0,
        };
        assert!(encode(&scene).is_err());
    }

    #[test]
    fn scene_vegetation_profile_round_trips_and_rejects_invalid_records() {
        let profile = VegetationProfile::new(
            VegetationSettings {
                spacing: 2.,
                density: 0.8,
                max_slope_degrees: 35.,
                seed: 42,
            },
            vec![VegetationSpecies {
                id: 1,
                weight: 1.,
                scale: [0.8, 1.2],
            }],
            VegetationLod::new(10., 30., 60., 0.3, 9).unwrap(),
        )
        .unwrap();
        let scene = Scene {
            vegetation_profile: Some(profile.clone()),
            ..Scene::default()
        };
        let text = encode(&scene).unwrap();
        assert!(text.starts_with("gana-scene 53"));
        assert_eq!(decode(&text).unwrap().vegetation_profile, Some(profile));
        let record = text
            .lines()
            .find(|line| line.starts_with("scene-vegetation "))
            .unwrap();
        assert!(decode(&text.replace(record, "scene-vegetation zz")).is_err());
        assert!(decode(&text.replace(record, &format!("{record}\n{record}"))).is_err());
        let legacy = text
            .replace("gana-scene 53", "gana-scene 45")
            .replace(record, "");
        assert!(decode(&legacy).unwrap().vegetation_profile.is_none());
    }
}
