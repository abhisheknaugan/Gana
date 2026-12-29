//! Static triangle import for glTF 2.0 and GLB 2.0.

mod asset_watch;
mod bmp;
mod cache;
mod cache_product;
mod character;
mod compatibility;
mod digest;
mod elevation;
pub use elevation::ElevationRaster;
mod jpeg;
mod mip_archive;
mod mip_cache;
mod model_importer;
mod model_reimport;
mod obj;
mod ogg;
mod png;
/// Import a PNG as an RGBA texture.
pub fn import_png_texture(path: &Path) -> Result<Texture, String> {
    let bytes = read_large_file(path)?;
    png::decode(&bytes)
}

/// Decode a PNG as independently usable tiles. Tile offsets are in source pixels. The
/// callback may persist each tile and release it before the next is decoded.
pub fn visit_png_texture_tiles(
    path: &Path,
    tile_side: u32,
    visit: impl FnMut(u32, u32, Texture) -> Result<(), String>,
) -> Result<(u32, u32), String> {
    png::visit_tiles(&read_large_file(path)?, tile_side, visit)
}

fn texture_format(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some("png"),
        "tga" => Some("tga"),
        "bmp" => Some("bmp"),
        "jpg" | "jpeg" => Some("jpeg"),
        _ => None,
    }
}

fn decode_texture(path: &Path, bytes: &[u8]) -> Result<Texture, String> {
    match texture_format(path) {
        Some("png") => png::decode(bytes),
        Some("tga") => tga::decode(bytes),
        Some("bmp") => bmp::decode(bytes),
        Some("jpeg") => jpeg::decode(bytes),
        _ => Err("Supported texture formats are PNG, JPEG, TGA and BMP".into()),
    }
}

/// Import a bounded PNG, JPEG, TGA or BMP image as top-left RGBA8.
pub fn import_texture(path: &Path) -> Result<Texture, String> {
    if texture_format(path).is_none() {
        return Err("Supported texture formats are PNG, JPEG, TGA and BMP".into());
    }
    decode_texture(path, &read_large_file(path)?)
}

/// Encode an RGBA8 texture as a lossless PNG in memory.
pub fn encode_png_texture(texture: &Texture) -> Vec<u8> {
    png::encode(texture)
}

/// Maximum encoded grayscale PNG heightmap size, including container overhead.
pub const MAX_HEIGHTMAP_PNG_BYTES: usize = gana_core::TiledHeightmap::MAX_BYTES + 1024 * 1024;

/// Convert a grayscale PNG to a binary PGM heightmap. Sixteen-bit samples are preserved.
/// PNG dimensions follow the decoder's budget, independently of binary PGM import.
pub fn png_heightmap_pgm(bytes: &[u8]) -> Result<Vec<u8>, String> {
    png::heightmap_pgm(bytes)
}

/// Read a heightmap source. PNG retains the decoder's bounded allocation budget.
/// Binary PGM samples are sized by their validated header.
pub fn read_heightmap_source(path: &Path, png: bool) -> Result<Vec<u8>, String> {
    if png {
        return read_file(path, MAX_HEIGHTMAP_PNG_BYTES);
    }
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 65536];
    loop {
        let count = file.read(&mut chunk).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        bytes
            .try_reserve(count)
            .map_err(|_| "Insufficient memory for heightmap source")?;
        bytes.extend_from_slice(&chunk[..count]);
    }
    Ok(bytes)
}

/// Import a bounded image for use as a terrain layer.
pub fn import_terrain_texture(path: &Path) -> Result<Texture, String> {
    let texture = import_texture(path)?;
    if texture.width() > gana_core::MAX_TERRAIN_LAYER_SIDE
        || texture.height() > gana_core::MAX_TERRAIN_LAYER_SIDE
    {
        return Err(format!(
            "Terrain layer image is {}x{} pixels; each side must be at most {} pixels. Use gana_terrain_fit to create a smaller copy.",
            texture.width(),
            texture.height(),
            gana_core::MAX_TERRAIN_LAYER_SIDE
        ));
    }
    Ok(texture)
}

/// Import and explicitly downsample a terrain layer to its supported bound.
/// Callers choose color, data or normal filtering. The source file is unchanged.
pub fn import_terrain_texture_fitted(
    path: &Path,
    usage: gana_core::TextureUsage,
) -> Result<Texture, String> {
    import_terrain_texture_fitted_to(path, usage, gana_core::MAX_TERRAIN_LAYER_SIDE)
}

/// Fit a terrain layer to a caller-selected bound within the layer limit.
pub fn import_terrain_texture_fitted_to(
    path: &Path,
    usage: gana_core::TextureUsage,
    max_side: u32,
) -> Result<Texture, String> {
    if max_side == 0 || max_side > gana_core::MAX_TERRAIN_LAYER_SIDE {
        return Err("Invalid terrain layer size bound".into());
    }
    import_texture(path)?.fit_within(max_side, usage)
}
mod paged_catalog;
mod project;
mod registry;
mod rig;
mod scene_audio;
mod sections;
mod tga;
mod validation;
mod virtual_texture;
mod wav;
pub use asset_watch::{AssetWatch, AssetWatchMode, WatchChanges, WatchIssue};
pub use cache::{
    import_gltf_cached, import_model_cached, import_model_snapshot, import_obj_cached,
    inspect_gltf_dependencies, model_fingerprint, CacheState, CachedImport, DependencyInspection,
    SourceDependency,
};
pub use character::{
    audit_gltf_characters, audit_gltf_static_nodes, import_first_gltf_character,
    import_gltf_character, CharacterImportAudit, CharacterImportSummary, ImportedCharacter,
    MeshAuditSummary, StaticNodeAudit,
};
pub use compatibility::{inspect_gltf_compatibility, ImportNotice};
pub use mip_archive::{
    write_texture_mip_archive, ArchiveMipSource, MipArchiveInfo, TextureMipArchive,
};
pub use mip_cache::open_cached_texture_mips;
pub use model_importer::{
    register_model_importer, registered_model_extensions, ModelImporter, ModelImporterRegistry,
};
pub use model_reimport::{
    plan_model_reimports, plan_model_reimports_in_project, reimport_changed_models, ModelReimport,
    ModelReimportPlan,
};
pub use obj::{
    import_obj, import_obj_sections, inspect_obj_compatibility, inspect_obj_dependencies,
};
pub use ogg::{decode_ogg, import_audio, import_ogg, VorbisStream};
pub use paged_catalog::PagedContentCatalog;
pub use project::{
    scan_asset_folder, scan_content_folder, ContentAsset, ContentCatalog, ContentFolderScan,
    ContentKind, ProjectAsset, ProjectCatalog,
};
pub use registry::{
    AssetId, AssetRegistry, DiskDependencyIndex, RegistryAsset, RegistryInspection, SharedMap,
};
pub use rig::{import_gltf_rig, ImportedRig};
pub use scene_audio::{
    copy_scene_audio_streams, open_audio_stream, open_scene_audio_stream, stage_scene_audio_stream,
    SceneAudioSource,
};
pub use sections::{
    import_gltf_sections, import_gltf_sections_snapshot, import_model_sections,
    import_model_sections_snapshot,
};
pub use validation::{
    validate_content, ContentAudit, ContentAuditEntry, ContentDetails, ContentValidation,
};
pub use virtual_texture::{
    build_virtual_texture, copy_scene_virtual_textures, export_world_with_virtual_textures,
    resolve_virtual_texture_bindings, save_bundle_with_virtual_textures,
    update_bundle_with_virtual_textures, FileVirtualTexture, ResolvedVirtualTextureBinding,
};
pub use wav::{decode_wav, import_wav, WavStream};
#[cfg(test)]
mod tests;
use gana_core::{
    Affine, Material, Mesh, MeshAsset, NormalTexture, OcclusionTexture, SurfaceTextures, Texture,
};
use json::JsonValue;
use std::{
    collections::HashSet,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_FILE: usize = 64 * 1024 * 1024;
const MAX_VERTICES: usize = 200_000;
const MAX_TRIANGLES: usize = 300_000;

/// Import a supported static model using its file extension.
pub fn import_model(path: &Path) -> Result<MeshAsset, String> {
    model_importer::find(path)?.import(path)
}

/// Inspect external files declared by a supported model.
pub fn inspect_model_dependencies(path: &Path) -> Result<Vec<DependencyInspection>, String> {
    model_importer::find(path)?.dependencies(path)
}

/// Inspect the limitations of the selected static model importer.
pub fn inspect_model_compatibility(path: &Path) -> Result<Vec<ImportNotice>, String> {
    model_importer::find(path)?.compatibility(path)
}

fn read_large_file(path: &Path) -> Result<Vec<u8>, String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Asset buffer is not a regular file".into());
    }
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 65536];
    loop {
        let count = file.read(&mut chunk).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        bytes
            .try_reserve(count)
            .map_err(|_| "Insufficient memory for asset buffer")?;
        bytes.extend_from_slice(&chunk[..count]);
    }
    Ok(bytes)
}

fn read_file(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err("Asset file exceeds the import limit".into());
    }
    Ok(bytes)
}
fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let end = offset.checked_add(4).ok_or("Invalid byte offset")?;
    let slice = bytes.get(offset..end).ok_or("Truncated binary data")?;
    Ok(u32::from_le_bytes(
        slice.try_into().map_err(|_| "Invalid binary data")?,
    ))
}
fn unpack_glb(bytes: &[u8]) -> Result<(&[u8], Option<&[u8]>), String> {
    if bytes.len() < 20
        || &bytes[..4] != b"glTF"
        || u32_at(bytes, 4)? != 2
        || u32_at(bytes, 8)? as usize != bytes.len()
    {
        return Err("Invalid or unsupported GLB header".into());
    }
    let mut pos = 12;
    let mut document = None;
    let mut bin = None;
    while pos < bytes.len() {
        let len = u32_at(bytes, pos)? as usize;
        let kind = u32_at(bytes, pos + 4)?;
        let start = pos.checked_add(8).ok_or("Invalid GLB chunk")?;
        let end = start.checked_add(len).ok_or("Invalid GLB chunk")?;
        let data = bytes.get(start..end).ok_or("Truncated GLB chunk")?;
        if !len.is_multiple_of(4) {
            return Err("Unaligned GLB chunk".into());
        }
        if pos == 12 && kind != 0x4e4f534a {
            return Err("GLB must start with JSON".into());
        }
        match kind {
            0x4e4f534a if document.is_none() => document = Some(data),
            0x004e4942 if bin.is_none() => bin = Some(data),
            0x4e4f534a | 0x004e4942 => return Err("Duplicate GLB chunk".into()),
            _ => {}
        }
        pos = end;
    }
    Ok((document.ok_or("Missing GLB JSON")?, bin))
}

// Read GLB chunks independently so the container is never copied into a
// second whole-file buffer. Inspection can skip the binary payload entirely.
fn read_glb_document(
    path: &Path,
    include_bin: bool,
) -> Result<(JsonValue, Option<Vec<u8>>), String> {
    use std::io::{Seek, SeekFrom};
    let mut file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let length = file.metadata().map_err(|e| e.to_string())?.len();
    let mut header = [0u8; 12];
    file.read_exact(&mut header).map_err(|e| e.to_string())?;
    if &header[..4] != b"glTF"
        || u32_at(&header, 4)? != 2
        || u64::from(u32_at(&header, 8)?) != length
    {
        return Err("Invalid or unsupported GLB header".into());
    }
    let mut position = 12u64;
    let mut document = None;
    let mut bin = None;
    let mut saw_bin = false;
    while position < length {
        let mut chunk = [0u8; 8];
        file.read_exact(&mut chunk).map_err(|e| e.to_string())?;
        let size = u32_at(&chunk, 0)? as u64;
        let kind = u32_at(&chunk, 4)?;
        position = position.checked_add(8).ok_or("Invalid GLB chunk")?;
        let end = position.checked_add(size).ok_or("Invalid GLB chunk")?;
        if end > length || !size.is_multiple_of(4) || (document.is_none() && kind != 0x4e4f534a) {
            return Err("Invalid or truncated GLB chunk".into());
        }
        match kind {
            0x4e4f534a => {
                if document.is_some() {
                    return Err("Duplicate GLB JSON".into());
                }
                let mut bytes = vec![0; size as usize];
                file.read_exact(&mut bytes).map_err(|e| e.to_string())?;
                document = Some(parse_json(&bytes)?);
            }
            0x004e4942 => {
                if saw_bin {
                    return Err("Duplicate GLB binary chunk".into());
                }
                saw_bin = true;
                if include_bin {
                    let size = usize::try_from(size).map_err(|_| "GLB buffer size overflow")?;
                    let mut bytes = Vec::new();
                    bytes
                        .try_reserve_exact(size)
                        .map_err(|_| "Insufficient memory for GLB buffer")?;
                    bytes.resize(size, 0);
                    file.read_exact(&mut bytes).map_err(|e| e.to_string())?;
                    bin = Some(bytes);
                } else {
                    file.seek(SeekFrom::Start(end)).map_err(|e| e.to_string())?;
                }
            }
            _ => {
                file.seek(SeekFrom::Start(end)).map_err(|e| e.to_string())?;
            }
        }
        position = end;
    }
    let doc = document.ok_or("Missing GLB JSON")?;
    if doc["asset"]["version"].as_str() != Some("2.0") {
        return Err("Only glTF 2.0 is supported".into());
    }
    Ok((doc, bin))
}

fn read_model_document(
    path: &Path,
    include_bin: bool,
) -> Result<(JsonValue, Option<Vec<u8>>), String> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("glb"))
    {
        read_glb_document(path, include_bin)
    } else {
        let bytes = read_large_file(path)?;
        let (doc, bin) = source_document(&bytes, path)?;
        Ok((doc, bin.map(<[u8]>::to_vec)))
    }
}
fn parse_json(bytes: &[u8]) -> Result<JsonValue, String> {
    // Bound parser recursion before passing untrusted JSON to the parser.
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    for &b in bytes {
        if quoted {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                quoted = false;
            }
        } else {
            match b {
                b'"' => quoted = true,
                b'{' | b'[' => {
                    depth += 1;
                    if depth > 64 {
                        return Err("glTF JSON is nested too deeply".into());
                    }
                }
                b'}' | b']' => {
                    depth = depth.checked_sub(1).ok_or("Invalid glTF JSON")?;
                }
                _ => {}
            }
        }
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "glTF JSON is not UTF-8")?;
    json::parse(text.trim_end_matches([' ', '\n', '\r', '\t', '\0']))
        .map_err(|e| format!("Invalid glTF JSON: {e}"))
}
fn number(v: &JsonValue, label: &str) -> Result<usize, String> {
    let n = v
        .as_f64()
        .ok_or_else(|| format!("Missing or invalid {label}"))?;
    if !n.is_finite() || n < 0. || n.fract() != 0. || n > u32::MAX as f64 {
        return Err(format!("Invalid {label}"));
    }
    Ok(n as usize)
}
fn opt_num(v: &JsonValue, label: &str, default: usize) -> Result<usize, String> {
    if v.is_null() {
        Ok(default)
    } else {
        number(v, label)
    }
}
fn array<'a>(v: &'a JsonValue, label: &str) -> Result<Vec<&'a JsonValue>, String> {
    if !v.is_array() {
        return Err(format!("Missing or invalid {label}"));
    }
    Ok(v.members().collect())
}
fn optional_array<'a>(v: &'a JsonValue, label: &str) -> Result<Vec<&'a JsonValue>, String> {
    if v.is_null() {
        Ok(Vec::new())
    } else {
        array(v, label)
    }
}
fn floats<const N: usize>(v: &JsonValue, label: &str) -> Result<[f32; N], String> {
    let values = array(v, label)?;
    if values.len() != N {
        return Err(format!("Invalid {label} length"));
    }
    let mut out = [0.; N];
    for (dst, src) in out.iter_mut().zip(values) {
        *dst = src
            .as_f32()
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("Invalid {label}"))?;
    }
    Ok(out)
}
fn percent_decode(s: &str) -> Result<String, String> {
    let mut bytes = Vec::new();
    let mut iter = s.bytes();
    while let Some(b) = iter.next() {
        if b == b'%' {
            let a = iter.next().ok_or("Invalid URI escape")?;
            let c = iter.next().ok_or("Invalid URI escape")?;
            let hex = [a, c];
            let hex = std::str::from_utf8(&hex).map_err(|_| "Invalid URI escape")?;
            bytes.push(u8::from_str_radix(hex, 16).map_err(|_| "Invalid URI escape")?);
        } else {
            bytes.push(b);
        }
    }
    String::from_utf8(bytes).map_err(|_| "Invalid URI text".into())
}
fn external_source_path(base: &Path, uri: &str) -> Result<PathBuf, String> {
    let decoded = percent_decode(uri)?;
    let relative = Path::new(&decoded);
    if decoded.contains(':')
        || decoded.contains('\\')
        || relative.is_absolute()
        || relative.components().any(|c| {
            !matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
    {
        return Err("Buffer URI must be a relative path inside the model folder".into());
    }
    let root = base.canonicalize().map_err(|e| e.to_string())?;
    let path: PathBuf = root
        .join(relative)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if !path.starts_with(&root) {
        return Err("Buffer URI leaves the model folder".into());
    }
    Ok(path)
}

/// Inspect a portable dependency URI without loading the entire file into memory.
pub fn inspect_model_file_dependency(source: &Path, uri: &str) -> DependencyInspection {
    let fingerprint = (|| {
        let base = source.parent().unwrap_or_else(|| Path::new("."));
        let path = external_source_path(base, uri)?;
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        if !file.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("Model dependency is not a regular file".into());
        }
        digest::digest_reader(std::io::BufReader::new(file))
            .map(|hash| digest::hex(&hash))
            .map_err(|e| e.to_string())
    })();
    DependencyInspection {
        uri: uri.into(),
        fingerprint,
    }
}

fn external_buffer_limited(base: &Path, uri: &str, limit: usize) -> Result<Vec<u8>, String> {
    let path = external_source_path(base, uri)?;
    if limit == usize::MAX {
        read_large_file(&path)
    } else {
        read_file(&path, limit)
    }
}
#[derive(Clone, Copy)]
enum SourceFiles<'a> {
    Live(&'a Path),
    Snapshot(&'a std::collections::BTreeMap<String, Vec<u8>>),
}
impl SourceFiles<'_> {
    fn read(self, uri: &str) -> Result<Vec<u8>, String> {
        match self {
            Self::Live(base) => external_buffer_limited(base, uri, usize::MAX),
            Self::Snapshot(files) => files
                .get(uri)
                .cloned()
                .ok_or_else(|| "Missing source dependency".into()),
        }
    }
    fn read_buffer(self, uri: &str) -> Result<Vec<u8>, String> {
        match self {
            Self::Live(base) => external_buffer_limited(base, uri, usize::MAX),
            Self::Snapshot(files) => files
                .get(uri)
                .cloned()
                .ok_or_else(|| "Missing source dependency".into()),
        }
    }
}
fn base64(data: &str) -> Result<Vec<u8>, String> {
    fn digit(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    if !data.len().is_multiple_of(4) {
        return Err("Invalid base64 buffer".into());
    }
    let mut out = Vec::with_capacity(data.len() / 4 * 3);
    let chunks = data.as_bytes().as_chunks::<4>().0;
    let count = chunks.len();
    for (i, c) in chunks.iter().enumerate() {
        let a = digit(c[0]).ok_or("Invalid base64 buffer")?;
        let b = digit(c[1]).ok_or("Invalid base64 buffer")?;
        let pad = if c[2] == b'=' {
            2
        } else if c[3] == b'=' {
            1
        } else {
            0
        };
        if pad > 0 && i + 1 != count || pad == 2 && c[3] != b'=' {
            return Err("Invalid base64 padding".into());
        }
        let d = if pad < 2 {
            digit(c[2]).ok_or("Invalid base64 buffer")?
        } else {
            0
        };
        let e = if pad == 0 {
            digit(c[3]).ok_or("Invalid base64 buffer")?
        } else {
            0
        };
        out.push((a << 2) | (b >> 4));
        if pad < 2 {
            out.push((b << 4) | (d >> 2));
        }
        if pad == 0 {
            out.push((d << 6) | e);
        }
    }
    Ok(out)
}
fn load_buffers(
    doc: &JsonValue,
    bin: Option<&[u8]>,
    base: SourceFiles<'_>,
) -> Result<Vec<Vec<u8>>, String> {
    load_buffers_owned(doc, bin.map(<[u8]>::to_vec), base)
}

fn load_buffers_owned(
    doc: &JsonValue,
    mut bin: Option<Vec<u8>>,
    base: SourceFiles<'_>,
) -> Result<Vec<Vec<u8>>, String> {
    let mut result = Vec::new();
    for (i, buf) in optional_array(&doc["buffers"], "buffers")?
        .into_iter()
        .enumerate()
    {
        let len = number(&buf["byteLength"], "buffer byteLength")?;
        let mut data = if let Some(uri) = buf["uri"].as_str() {
            if let Some((header, encoded)) =
                uri.split_once(',').filter(|(h, _)| h.starts_with("data:"))
            {
                if header != "data:application/octet-stream;base64"
                    && header != "data:application/gltf-buffer;base64"
                {
                    return Err("Unsupported buffer data URI".into());
                }
                base64(encoded)?
            } else {
                base.read_buffer(uri)?
            }
        } else if i == 0 {
            bin.take().ok_or("Missing GLB binary buffer")?
        } else {
            return Err("Buffer has no URI".into());
        };
        if data.len() < len {
            return Err("Buffer is shorter than declared".into());
        }
        data.truncate(len);
        result.push(data);
    }
    Ok(result)
}

struct Access<'a> {
    data: std::borrow::Cow<'a, [u8]>,
    stride: usize,
    count: usize,
}

fn buffer_view_data<'a>(
    doc: &JsonValue,
    buffers: &'a [Vec<u8>],
    index: usize,
) -> Result<&'a [u8], String> {
    let view = &doc["bufferViews"][index];
    if view.is_null() || !view["extensions"]["EXT_meshopt_compression"].is_null() {
        return Err("Missing or compressed buffer view".into());
    }
    let buffer = buffers
        .get(number(&view["buffer"], "buffer index")?)
        .ok_or("Missing buffer")?;
    let offset = opt_num(&view["byteOffset"], "buffer view offset", 0)?;
    let end = offset
        .checked_add(number(&view["byteLength"], "buffer view length")?)
        .ok_or("Buffer view overflow")?;
    buffer
        .get(offset..end)
        .ok_or_else(|| "Buffer view outside buffer".into())
}
fn accessor<'a>(
    doc: &JsonValue,
    buffers: &'a [Vec<u8>],
    index: usize,
    kind: &str,
    components: usize,
    allowed: &[usize],
) -> Result<(Access<'a>, usize), String> {
    let a = &doc["accessors"][index];
    if a.is_null() || a["type"].as_str() != Some(kind) {
        return Err("Unsupported or missing accessor".into());
    }
    let component = number(&a["componentType"], "componentType")?;
    if !allowed.contains(&component) {
        return Err("Unsupported accessor component type".into());
    }
    let size = match component {
        5121 => 1,
        5123 => 2,
        5125 | 5126 => 4,
        _ => return Err("Unsupported component type".into()),
    };
    let element = size * components;
    let count = number(&a["count"], "accessor count")?;
    if count == 0 {
        return Err("Empty accessor".into());
    }
    let base = if a["bufferView"].is_null() {
        if opt_num(&a["byteOffset"], "accessor offset", 0)? != 0 {
            return Err("Accessor without a buffer view cannot have an offset".into());
        }
        None
    } else {
        let index = number(&a["bufferView"], "bufferView")?;
        let data = buffer_view_data(doc, buffers, index)?;
        let start = opt_num(&a["byteOffset"], "accessor offset", 0)?;
        let stride = opt_num(
            &doc["bufferViews"][index]["byteStride"],
            "byteStride",
            element,
        )?;
        if stride < element || stride % size != 0 || start % size != 0 {
            return Err("Invalid accessor stride or offset".into());
        }
        let end = (count - 1)
            .checked_mul(stride)
            .and_then(|v| v.checked_add(element))
            .and_then(|v| v.checked_add(start))
            .ok_or("Accessor overflow")?;
        Some((
            data.get(start..end).ok_or("Accessor outside buffer view")?,
            stride,
        ))
    };
    if a["sparse"].is_null() {
        let (data, stride) = match base {
            Some((data, stride)) => (data.into(), stride),
            None => {
                let length = count
                    .checked_mul(element)
                    .ok_or("Zero initialized accessor size overflow")?;
                let mut zeros = Vec::new();
                zeros
                    .try_reserve_exact(length)
                    .map_err(|_| "Insufficient memory for accessor")?;
                zeros.resize(length, 0);
                (std::borrow::Cow::Owned(zeros), element)
            }
        };
        return Ok((
            Access {
                data,
                stride,
                count,
            },
            size,
        ));
    }

    let sparse = &a["sparse"];
    let sparse_count = number(&sparse["count"], "sparse count")?;
    if sparse_count == 0 || sparse_count > count {
        return Err("Invalid sparse accessor count".into());
    }
    let indices = &sparse["indices"];
    let index_size = match number(&indices["componentType"], "sparse index type")? {
        5121 => 1,
        5123 => 2,
        5125 => 4,
        _ => return Err("Invalid sparse index type".into()),
    };
    let values = &sparse["values"];
    let sparse_view = |part: &JsonValue, width: usize, alignment: usize| -> Result<&[u8], String> {
        let index = number(&part["bufferView"], "sparse buffer view")?;
        if !doc["bufferViews"][index]["byteStride"].is_null() {
            return Err("Sparse buffer view cannot have a stride".into());
        }
        let data = buffer_view_data(doc, buffers, index)?;
        let start = opt_num(&part["byteOffset"], "sparse offset", 0)?;
        if start % alignment != 0 {
            return Err("Invalid sparse offset alignment".into());
        }
        let end = sparse_count
            .checked_mul(width)
            .and_then(|n| n.checked_add(start))
            .ok_or("Sparse accessor overflow")?;
        data.get(start..end)
            .ok_or_else(|| "Sparse accessor outside buffer view".into())
    };
    let index_data = sparse_view(indices, index_size, index_size)?;
    let value_data = sparse_view(values, element, size)?;
    let length = count
        .checked_mul(element)
        .ok_or("Sparse accessor size overflow")?;
    let mut packed = Vec::new();
    packed
        .try_reserve_exact(length)
        .map_err(|_| "Insufficient memory for sparse accessor")?;
    packed.resize(length, 0);
    if let Some((data, stride)) = base {
        for row in 0..count {
            packed[row * element..(row + 1) * element]
                .copy_from_slice(&data[row * stride..row * stride + element]);
        }
    }
    let mut previous = None;
    for row in 0..sparse_count {
        let offset = row * index_size;
        let index = match index_size {
            1 => usize::from(index_data[offset]),
            2 => usize::from(u16::from_le_bytes(
                index_data[offset..offset + 2].try_into().unwrap(),
            )),
            _ => u32::from_le_bytes(index_data[offset..offset + 4].try_into().unwrap()) as usize,
        };
        if index >= count || previous.is_some_and(|last| index <= last) {
            return Err("Invalid sparse accessor indices".into());
        }
        previous = Some(index);
        packed[index * element..(index + 1) * element]
            .copy_from_slice(&value_data[row * element..(row + 1) * element]);
    }
    Ok((
        Access {
            data: packed.into(),
            stride: element,
            count,
        },
        size,
    ))
}
fn node_transform(node: &JsonValue) -> Result<Affine, String> {
    if !node["matrix"].is_null() {
        if ["translation", "rotation", "scale"]
            .iter()
            .any(|k| !node[*k].is_null())
        {
            return Err("Node has both matrix and TRS".into());
        }
        let m = floats::<16>(&node["matrix"], "node matrix")?;
        if m[3].abs() > 1e-5 || m[7].abs() > 1e-5 || m[11].abs() > 1e-5 || (m[15] - 1.).abs() > 1e-5
        {
            return Err("Node matrix is not affine".into());
        }
        return Ok(Affine {
            basis: [[m[0], m[1], m[2]], [m[4], m[5], m[6]], [m[8], m[9], m[10]]],
            translation: [m[12], m[13], m[14]],
        });
    }
    let translation = if node["translation"].is_null() {
        [0.; 3]
    } else {
        floats(&node["translation"], "translation")?
    };
    let scale = if node["scale"].is_null() {
        [1.; 3]
    } else {
        floats(&node["scale"], "scale")?
    };
    let [x, y, z, w] = if node["rotation"].is_null() {
        [0., 0., 0., 1.]
    } else {
        floats(&node["rotation"], "rotation")?
    };
    let norm = (x * x + y * y + z * z + w * w).sqrt();
    if !norm.is_finite() || (norm - 1.).abs() > 0.01 {
        return Err("Invalid node quaternion".into());
    }
    let (x, y, z, w) = (x / norm, y / norm, z / norm, w / norm);
    let rotation = [
        [
            1. - 2. * (y * y + z * z),
            2. * (x * y + z * w),
            2. * (x * z - y * w),
        ],
        [
            2. * (x * y - z * w),
            1. - 2. * (x * x + z * z),
            2. * (y * z + x * w),
        ],
        [
            2. * (x * z + y * w),
            2. * (y * z - x * w),
            1. - 2. * (x * x + y * y),
        ],
    ];
    Ok(Affine {
        basis: std::array::from_fn(|i| rotation[i].map(|v| v * scale[i])),
        translation,
    })
}
#[derive(Default)]
struct Geometry {
    vertices: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
    materials: Vec<Material>,
    slots: Vec<u32>,
    texcoords: Vec<[f32; 2]>,
    textures: Vec<Texture>,
    image_indices: Vec<usize>,
    material_textures: Vec<Option<u32>>,
    normal_textures: Vec<Option<NormalTexture>>,
    metallic_roughness_textures: Vec<Option<u32>>,
    surface_textures: Vec<SurfaceTextures>,
    vertex_normals: Vec<[f32; 3]>,
    has_vertex_normals: bool,
}

/// A mesh currently stores one UV set shared by its material textures.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TextureCoordinates {
    set: usize,
    offset: [f32; 2],
    scale: [f32; 2],
    sin: f32,
    cos: f32,
}

impl TextureCoordinates {
    fn apply(self, uv: [f32; 2]) -> [f32; 2] {
        let [u, v] = [uv[0] * self.scale[0], uv[1] * self.scale[1]];
        [
            self.offset[0] + self.cos * u - self.sin * v,
            self.offset[1] + self.sin * u + self.cos * v,
        ]
    }
}

fn texture_coordinates(info: &JsonValue) -> Result<TextureCoordinates, String> {
    let extensions = &info["extensions"];
    let transform = &extensions["KHR_texture_transform"];
    if (!extensions.is_null() && !extensions.is_object())
        || (!transform.is_null() && !transform.is_object())
    {
        return Err("Invalid texture transform extension".into());
    }
    if !extensions.is_null()
        && extensions
            .entries()
            .any(|(name, _)| name != "KHR_texture_transform")
    {
        return Err("Unsupported texture information extension".into());
    }
    let set = if !transform["texCoord"].is_null() {
        number(&transform["texCoord"], "texture coordinate set")?
    } else {
        opt_num(&info["texCoord"], "texture coordinate set", 0)?
    };
    let offset = if transform["offset"].is_null() {
        [0.; 2]
    } else {
        floats(&transform["offset"], "texture offset")?
    };
    let scale = if transform["scale"].is_null() {
        [1.; 2]
    } else {
        floats(&transform["scale"], "texture scale")?
    };
    let rotation = if transform["rotation"].is_null() {
        0.
    } else {
        transform["rotation"]
            .as_f32()
            .ok_or("Invalid texture rotation")?
    };
    if !offset.iter().chain(&scale).all(|v| v.is_finite()) || !rotation.is_finite() {
        return Err("Non-finite texture transform".into());
    }
    let (sin, cos) = rotation.sin_cos();
    Ok(TextureCoordinates {
        set,
        offset,
        scale,
        sin,
        cos,
    })
}

fn material_texture_coordinates(
    material: &JsonValue,
) -> Result<Option<TextureCoordinates>, String> {
    let pbr = &material["pbrMetallicRoughness"];
    let mut coordinates = None;
    for info in [
        &pbr["baseColorTexture"],
        &pbr["metallicRoughnessTexture"],
        &material["normalTexture"],
        &material["emissiveTexture"],
        &material["occlusionTexture"],
    ] {
        if info.is_null() {
            continue;
        }
        let next = texture_coordinates(info)?;
        if coordinates.is_some_and(|previous| previous != next) {
            return Err("Material textures use different UV sets or transforms; the mesh supports one shared mapping".into());
        }
        coordinates = Some(next);
    }
    Ok(coordinates)
}

fn validate_gltf_extensions(doc: &JsonValue) -> Result<(), String> {
    for extension in optional_array(&doc["extensionsRequired"], "extensionsRequired")? {
        if extension.as_str() != Some("KHR_texture_transform") {
            return Err("Required glTF extension is not supported".into());
        }
    }
    Ok(())
}

fn texture_info(
    doc: &JsonValue,
    info: &JsonValue,
    buffers: &[Vec<u8>],
    base: SourceFiles<'_>,
    geometry: &mut Geometry,
) -> Result<Option<u32>, String> {
    if info.is_null() {
        return Ok(None);
    }
    texture_coordinates(info)?;
    let texture = &doc["textures"][number(&info["index"], "texture index")?];
    if texture.is_null() {
        return Err("Missing texture".into());
    }
    if !texture["sampler"].is_null() {
        let sampler = &doc["samplers"][number(&texture["sampler"], "sampler index")?];
        if sampler.is_null() {
            return Err("Missing texture sampler".into());
        }
        for axis in ["wrapS", "wrapT"] {
            if opt_num(&sampler[axis], "texture wrap", 10497)? != 10497 {
                return Err("Only repeating texture wrapping is supported".into());
            }
        }
    }
    let image_index = number(&texture["source"], "image index")?;
    if let Some(i) = geometry
        .image_indices
        .iter()
        .position(|&v| v == image_index)
    {
        return Ok(Some(i as u32));
    }
    let image = &doc["images"][image_index];
    if image.is_null() {
        return Err("Missing texture image".into());
    }
    let declared = image["mimeType"].as_str();
    if !image["mimeType"].is_null() && !matches!(declared, Some("image/png" | "image/jpeg")) {
        return Err("Only PNG and JPEG glTF images are supported".into());
    }
    let (bytes, embedded_type) = if let Some(uri) = image["uri"].as_str() {
        if let Some(data) = uri.strip_prefix("data:image/png;base64,") {
            (base64(data)?, Some("image/png"))
        } else if let Some(data) = uri.strip_prefix("data:image/jpeg;base64,") {
            (base64(data)?, Some("image/jpeg"))
        } else if uri.starts_with("data:") {
            return Err("Only PNG and JPEG base64 image data is supported".into());
        } else {
            (base.read(uri)?, None)
        }
    } else {
        if declared.is_none() {
            return Err("A glTF buffer view image requires a MIME type".into());
        }
        let view = &doc["bufferViews"][number(&image["bufferView"], "image bufferView")?];
        let buffer = buffers
            .get(number(&view["buffer"], "image buffer")?)
            .ok_or("Missing image buffer")?;
        let start = opt_num(&view["byteOffset"], "image offset", 0)?;
        let end = start
            .checked_add(number(&view["byteLength"], "image length")?)
            .ok_or("Image size overflow")?;
        let bytes = buffer
            .get(start..end)
            .ok_or("Image outside buffer")?
            .to_vec();
        (bytes, None)
    };
    let detected = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        "image/jpeg"
    } else {
        return Err("Expected a PNG or JPEG glTF image".into());
    };
    if declared.is_some_and(|mime| mime != detected)
        || embedded_type.is_some_and(|mime| mime != detected)
    {
        return Err("glTF image MIME type does not match its content".into());
    }
    let decoded = if detected == "image/png" {
        png::decode(&bytes)?
    } else {
        jpeg::decode(&bytes)?
    };
    geometry.image_indices.push(image_index);
    geometry.textures.push(decoded);
    Ok(Some((geometry.textures.len() - 1) as u32))
}
fn material(doc: &JsonValue, primitive: &JsonValue) -> Result<Material, String> {
    if primitive["material"].is_null() {
        return Ok(Material::gltf_default());
    }
    let index = number(&primitive["material"], "material index")?;
    let value = &doc["materials"][index];
    if value.is_null() {
        return Err("Missing material".into());
    }
    let pbr = &value["pbrMetallicRoughness"];
    let mut base_color = if pbr["baseColorFactor"].is_null() {
        [1.; 4]
    } else {
        floats(&pbr["baseColorFactor"], "base color")?
    };
    if !base_color
        .iter()
        .all(|v: &f32| v.is_finite() && (0. ..=1.).contains(v))
    {
        return Err("Invalid glTF base color".into());
    }
    if !value["alphaMode"].is_null() && value["alphaMode"].as_str().is_none() {
        return Err("Invalid glTF alpha mode".into());
    }
    match value["alphaMode"].as_str().unwrap_or("OPAQUE") {
        "OPAQUE" | "MASK" => base_color[3] = 1.,
        "BLEND" => {}
        _ => return Err("Invalid glTF alpha mode".into()),
    }
    let factor = |key: &str| -> Result<f32, String> {
        if pbr[key].is_null() {
            Ok(1.)
        } else {
            pbr[key].as_f32().ok_or_else(|| format!("Invalid {key}"))
        }
    };
    let result = Material {
        base_color,
        roughness: factor("roughnessFactor")?,
        metallic: factor("metallicFactor")?,
        emissive: if value["emissiveFactor"].is_null() {
            [0.; 3]
        } else {
            floats(&value["emissiveFactor"], "emissive factor")?
        },
    };
    result.validate()?;
    Ok(result)
}
fn append_mesh(
    doc: &JsonValue,
    buffers: &[Vec<u8>],
    index: usize,
    world: Affine,
    geometry: &mut Geometry,
    base_path: SourceFiles<'_>,
    allow_morphs: bool,
) -> Result<(), String> {
    append_mesh_selected(
        doc,
        buffers,
        index,
        world,
        geometry,
        base_path,
        allow_morphs,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn append_mesh_selected(
    doc: &JsonValue,
    buffers: &[Vec<u8>],
    index: usize,
    world: Affine,
    geometry: &mut Geometry,
    base_path: SourceFiles<'_>,
    allow_morphs: bool,
    selected: Option<usize>,
) -> Result<(), String> {
    let [a, b, c] = world.basis.map(|v| v.map(f64::from));
    let reflected = a[0] * (b[1] * c[2] - b[2] * c[1])
        + a[1] * (b[2] * c[0] - b[0] * c[2])
        + a[2] * (b[0] * c[1] - b[1] * c[0])
        < 0.;
    let mesh = &doc["meshes"][index];
    if mesh.is_null() {
        return Err("Missing mesh".into());
    }
    let primitives = array(&mesh["primitives"], "mesh primitives")?;
    let primitives = if let Some(index) = selected {
        std::slice::from_ref(primitives.get(index).ok_or("Missing mesh primitive")?)
    } else {
        primitives.as_slice()
    };
    for primitive in primitives {
        let mode = opt_num(&primitive["mode"], "primitive mode", 4)?;
        if !matches!(mode, 4..=6)
            || (!allow_morphs && !primitive["targets"].is_null())
            || !primitive["extensions"]["KHR_draco_mesh_compression"].is_null()
        {
            return Err("Unsupported primitive mode, compression or morph targets".into());
        }
        let position = number(&primitive["attributes"]["POSITION"], "POSITION accessor")?;
        let (positions, _) = accessor(doc, buffers, position, "VEC3", 3, &[5126])?;
        let normals = if primitive["attributes"]["NORMAL"].is_null() {
            None
        } else {
            let index = number(&primitive["attributes"]["NORMAL"], "NORMAL accessor")?;
            let (access, _) = accessor(doc, buffers, index, "VEC3", 3, &[5126])?;
            if access.count != positions.count {
                return Err("Normal and position counts differ".into());
            }
            let transform = world
                .normal_transform()
                .ok_or("Cannot transform normals through a singular matrix")?;
            if !geometry.has_vertex_normals {
                geometry
                    .vertex_normals
                    .resize(geometry.vertices.len(), [0.; 3]);
            }
            geometry.has_vertex_normals = true;
            Some((access, transform))
        };
        let material_index = if primitive["material"].is_null() {
            None
        } else {
            Some(number(&primitive["material"], "material index")?)
        };
        let source_material = material_index
            .map(|i| &doc["materials"][i])
            .unwrap_or(&JsonValue::Null);
        let texture = texture_info(
            doc,
            &source_material["pbrMetallicRoughness"]["baseColorTexture"],
            buffers,
            base_path,
            geometry,
        )?;
        let normal_info = &source_material["normalTexture"];
        let metallic_roughness = texture_info(
            doc,
            &source_material["pbrMetallicRoughness"]["metallicRoughnessTexture"],
            buffers,
            base_path,
            geometry,
        )?;
        let emissive = texture_info(
            doc,
            &source_material["emissiveTexture"],
            buffers,
            base_path,
            geometry,
        )?;
        let occlusion_info = &source_material["occlusionTexture"];
        let occlusion = if let Some(texture) =
            texture_info(doc, occlusion_info, buffers, base_path, geometry)?
        {
            let strength = if occlusion_info["strength"].is_null() {
                1.
            } else {
                occlusion_info["strength"]
                    .as_f32()
                    .ok_or("Invalid occlusion strength")?
            };
            if !strength.is_finite() || !(0.0..=1.0).contains(&strength) {
                return Err("Occlusion strength must be between 0 and 1".into());
            }
            Some(OcclusionTexture { texture, strength })
        } else {
            None
        };
        let surface = SurfaceTextures {
            emissive,
            occlusion,
        };
        let normal =
            if let Some(texture) = texture_info(doc, normal_info, buffers, base_path, geometry)? {
                let scale = if normal_info["scale"].is_null() {
                    1.0
                } else {
                    normal_info["scale"]
                        .as_f32()
                        .ok_or("Invalid normal scale")?
                };
                if !scale.is_finite() || !(-16.0..=16.0).contains(&scale) {
                    return Err("Normal scale must be between -16 and 16".into());
                }
                Some(NormalTexture { texture, scale })
            } else {
                None
            };
        let coordinates = material_texture_coordinates(source_material)?;
        let uv = if let Some(coordinates) = coordinates {
            let attribute = format!("TEXCOORD_{}", coordinates.set);
            let index = number(
                &primitive["attributes"][attribute.as_str()],
                &format!("{attribute} accessor"),
            )?;
            let (access, size) = accessor(doc, buffers, index, "VEC2", 2, &[5121, 5123, 5126])?;
            let component = number(&doc["accessors"][index]["componentType"], "UV component")?;
            if access.count != positions.count
                || (component != 5126
                    && doc["accessors"][index]["normalized"].as_bool() != Some(true))
            {
                return Err("Invalid texture coordinates".into());
            }
            Some((access, size, coordinates))
        } else {
            None
        };
        let total = geometry
            .vertices
            .len()
            .checked_add(positions.count)
            .ok_or("Mesh vertex count overflow")?;
        u32::try_from(total).map_err(|_| "Mesh exceeds 32-bit vertex indices")?;
        let base = geometry.vertices.len() as u32;
        for i in 0..positions.count {
            let offset = i * positions.stride;
            let p = std::array::from_fn(|a| {
                f32::from_bits(u32_at(&positions.data, offset + a * 4).unwrap_or(u32::MAX))
            });
            let p = world.point(p);
            if !p.iter().all(|v| v.is_finite()) {
                return Err("Non-finite mesh position".into());
            }
            geometry.vertices.push(p);
            let mut normal = [0.; 3];
            if let Some((access, transform)) = &normals {
                let start = i * access.stride;
                let mut source = [0.; 3];
                for (axis, value) in source.iter_mut().enumerate() {
                    *value = f32::from_bits(u32_at(&access.data, start + axis * 4)?);
                }
                let transformed = transform.vector(source);
                let length = transformed.iter().map(|v| v * v).sum::<f32>().sqrt();
                if !length.is_finite() || length < 1e-10 {
                    return Err("Invalid vertex normal".into());
                }
                normal = transformed.map(|v| v / length);
            }
            if geometry.has_vertex_normals {
                geometry.vertex_normals.push(normal);
            }
            let mut coord = [0.; 2];
            if let Some((access, size, coordinates)) = &uv {
                for (axis, value) in coord.iter_mut().enumerate() {
                    let start = i * access.stride + axis * size;
                    *value = match size {
                        1 => f32::from(access.data[start]) / 255.,
                        2 => {
                            f32::from(u16::from_le_bytes([
                                access.data[start],
                                access.data[start + 1],
                            ])) / 65535.
                        }
                        _ => f32::from_bits(u32_at(&access.data, start)?),
                    };
                }
                if !coord.iter().all(|v| v.is_finite()) {
                    return Err("Non-finite texture coordinates".into());
                }
                coord = coordinates.apply(coord);
                if !coord.iter().all(|v| v.is_finite()) {
                    return Err("Transformed texture coordinates overflow".into());
                }
            }
            geometry.texcoords.push(coord);
        }
        let mut indices = Vec::new();
        if primitive["indices"].is_null() {
            indices.extend((0..positions.count).map(|i| i as u32));
        } else {
            let index = number(&primitive["indices"], "indices accessor")?;
            let (access, size) = accessor(doc, buffers, index, "SCALAR", 1, &[5121, 5123, 5125])?;
            for i in 0..access.count {
                let offset = i * access.stride;
                let value = match size {
                    1 => access.data[offset] as u32,
                    2 => u16::from_le_bytes(
                        access.data[offset..offset + 2]
                            .try_into()
                            .map_err(|_| "Invalid index")?,
                    ) as u32,
                    _ => u32_at(&access.data, offset)?,
                };
                indices.push(value);
            }
        }
        let triangle_count = match mode {
            4 if indices.len() % 3 == 0 => indices.len() / 3,
            5 | 6 if indices.len() >= 3 => indices.len() - 2,
            _ => return Err("Invalid triangle primitive length".into()),
        };
        if indices.iter().any(|&i| i as usize >= positions.count) {
            return Err("Invalid triangle indices".into());
        }
        let mat = material(doc, primitive)?;
        let slot = if let Some(i) = geometry.materials.iter().enumerate().position(|(i, m)| {
            *m == mat
                && geometry.material_textures[i] == texture
                && geometry.normal_textures[i] == normal
                && geometry.metallic_roughness_textures[i] == metallic_roughness
                && geometry.surface_textures[i] == surface
        }) {
            i
        } else {
            if geometry.materials.len() >= 4096 {
                return Err("Too many material slots".into());
            }
            geometry.materials.push(mat);
            geometry.material_textures.push(texture);
            geometry.normal_textures.push(normal);
            geometry
                .metallic_roughness_textures
                .push(metallic_roughness);
            geometry.surface_textures.push(surface);
            geometry.materials.len() - 1
        };
        for i in 0..triangle_count {
            let t = match mode {
                4 => [indices[3 * i], indices[3 * i + 1], indices[3 * i + 2]],
                5 if i % 2 == 0 => [indices[i], indices[i + 1], indices[i + 2]],
                5 => [indices[i + 1], indices[i], indices[i + 2]],
                _ => [indices[0], indices[i + 1], indices[i + 2]],
            };
            if mode != 4 && (t[0] == t[1] || t[1] == t[2] || t[0] == t[2]) {
                continue;
            }
            let mut t = t.map(|index| base + index);
            if reflected {
                t.swap(1, 2);
            }
            geometry.triangles.push(t);
            geometry.slots.push(slot as u32);
        }
    }
    Ok(())
}
fn visit_static_meshes(
    doc: &JsonValue,
    mut visit: impl FnMut(usize, Affine) -> Result<(), String>,
) -> Result<(), String> {
    if doc["asset"]["version"].as_str() != Some("2.0") {
        return Err("Only glTF 2.0 is supported".into());
    }
    validate_gltf_extensions(doc)?;
    let nodes = optional_array(&doc["nodes"], "nodes")?;
    if nodes.is_empty() {
        for i in 0..array(&doc["meshes"], "meshes")?.len() {
            visit(i, Affine::default())?;
        }
    } else {
        let scenes = optional_array(&doc["scenes"], "scenes")?;
        let roots = if scenes.is_empty() {
            let mut children = HashSet::new();
            for node in &nodes {
                for c in optional_array(&node["children"], "children")? {
                    children.insert(number(c, "child index")?);
                }
            }
            (0..nodes.len())
                .filter(|i| !children.contains(i))
                .collect::<Vec<_>>()
        } else {
            let index = opt_num(&doc["scene"], "default scene", 0)?;
            let scene = *scenes.get(index).ok_or("Missing default scene")?;
            optional_array(&scene["nodes"], "scene nodes")?
                .into_iter()
                .map(|v| number(v, "root node"))
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut stack: Vec<_> = roots
            .into_iter()
            .rev()
            .map(|i| (i, Affine::default()))
            .collect();
        let mut visited = HashSet::new();
        while let Some((i, parent)) = stack.pop() {
            if !visited.insert(i) {
                return Err("Repeated or cyclic glTF node".into());
            }
            let node = *nodes.get(i).ok_or("Node index out of range")?;
            if !node["skin"].is_null() || !node["weights"].is_null() {
                return Err("Skinned or morph nodes are not supported".into());
            }
            let world = parent.compose(node_transform(node)?);
            if !node["mesh"].is_null() {
                visit(number(&node["mesh"], "mesh index")?, world)?;
            }
            for child in optional_array(&node["children"], "children")?
                .into_iter()
                .rev()
            {
                stack.push((number(child, "child index")?, world));
            }
        }
        if visited.is_empty() {
            return Err("No root nodes in glTF scene".into());
        }
    }
    Ok(())
}

fn convert(
    doc: &JsonValue,
    buffers: &[Vec<u8>],
    name: String,
    base: SourceFiles<'_>,
) -> Result<MeshAsset, String> {
    let mut geometry = Geometry::default();
    visit_static_meshes(doc, |index, world| {
        append_mesh(doc, buffers, index, world, &mut geometry, base, false)
    })?;
    finish_geometry(geometry, name)
}

fn finish_geometry(geometry: Geometry, name: String) -> Result<MeshAsset, String> {
    let mut mesh = Mesh::new(geometry.vertices, geometry.triangles)?
        .with_materials(geometry.materials, geometry.slots)?;
    if !geometry.textures.is_empty() {
        mesh = mesh.with_textures(
            geometry.texcoords,
            geometry.textures,
            geometry.material_textures,
        )?;
        mesh = mesh.with_normal_textures(geometry.normal_textures)?;
        mesh = mesh.with_metallic_roughness_textures(geometry.metallic_roughness_textures)?;
        mesh = mesh.with_surface_textures(geometry.surface_textures)?;
    }
    if geometry.has_vertex_normals {
        mesh = mesh.with_vertex_normals(geometry.vertex_normals)?;
    }
    MeshAsset::new(name, mesh)
}

fn source_document<'a>(
    bytes: &'a [u8],
    path: &Path,
) -> Result<(JsonValue, Option<&'a [u8]>), String> {
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let (json_bytes, bin) = match extension.as_str() {
        "glb" => unpack_glb(bytes)?,
        "gltf" => (bytes, None),
        _ => return Err("Choose a .gltf or .glb file".into()),
    };
    let doc = parse_json(json_bytes)?;
    if doc["asset"]["version"].as_str() != Some("2.0") {
        return Err("Only glTF 2.0 is supported".into());
    }
    Ok((doc, bin))
}
fn source_name(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Import a static triangle scene, material factors and PNG textures.
pub fn import_gltf(path: &Path) -> Result<MeshAsset, String> {
    let (doc, bin) = read_model_document(path, true)?;
    let files = SourceFiles::Live(path.parent().unwrap_or_else(|| Path::new(".")));
    let buffers = load_buffers_owned(&doc, bin, files)?;
    convert(&doc, &buffers, source_name(path), files)
}
