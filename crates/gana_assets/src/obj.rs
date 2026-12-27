//! Bounded Wavefront OBJ static mesh import with a subset of MTL materials.
use super::{
    decode_texture, digest, finish_geometry, read_file, source_name, texture_format,
    DependencyInspection, Geometry, ImportNotice, MAX_FILE, MAX_TRIANGLES, MAX_VERTICES,
};
use gana_core::{Material, Mesh, MeshAsset, NormalTexture, SurfaceTextures, Texture};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, Read};
use std::path::{Component, Path, PathBuf};

const MAX_OBJ_SECTION_VERTICES: usize = 4_000_000;
const MAX_OBJ_SECTION_TRIANGLES: usize = 6_000_000;

// Keep diagnostics tied to the first physical line of a continued statement.
fn logical_lines(source: &str) -> impl Iterator<Item = Result<(usize, Cow<'_, str>), String>> {
    fn content(line: &str) -> &str {
        line.split('#').next().unwrap_or("").trim_end()
    }
    let mut lines = source.lines().enumerate();
    std::iter::from_fn(move || {
        let (index, first) = lines.next()?;
        let line_no = index + 1;
        if first.len() > 1024 * 1024 {
            return Some(Err(format!("Line {line_no}: physical line exceeds 1 MiB")));
        }
        let Some(prefix) = content(first).strip_suffix('\\') else {
            return Some(Ok((line_no, Cow::Borrowed(first))));
        };
        if prefix.len() > 1024 * 1024 {
            return Some(Err(format!(
                "Line {line_no}: continued statement exceeds 1 MiB"
            )));
        }
        let mut joined = prefix.to_owned();
        loop {
            let Some((_, next)) = lines.next() else {
                return Some(Err(format!("Line {line_no}: unterminated continuation")));
            };
            if next.len() > 1024 * 1024 {
                return Some(Err(format!("Line {line_no}: physical line exceeds 1 MiB")));
            }
            let next = content(next).trim_start();
            let continuation = next.strip_suffix('\\');
            let part = continuation.unwrap_or(next);
            if joined.len().saturating_add(part.len()).saturating_add(1) > 1024 * 1024 {
                return Some(Err(format!(
                    "Line {line_no}: continued statement exceeds 1 MiB"
                )));
            }
            joined.push(' ');
            joined.push_str(part);
            if continuation.is_none() {
                return Some(Ok((line_no, Cow::Owned(joined))));
            }
        }
    })
}

// Read one bounded logical statement at a time, including continued lines.
fn stream_logical_lines(
    mut reader: impl BufRead,
) -> impl Iterator<Item = Result<(usize, Cow<'static, str>), String>> {
    fn physical_line(reader: &mut impl BufRead) -> Result<Option<String>, String> {
        let mut bytes = Vec::new();
        Read::take(reader, 1024 * 1024 + 3)
            .read_until(b'\n', &mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.is_empty() {
            return Ok(None);
        }
        if bytes.len() == 1024 * 1024 + 3 && bytes.last() != Some(&b'\n') {
            return Err("OBJ physical line exceeds 1 MiB".into());
        }
        let line = String::from_utf8(bytes).map_err(|_| "Expected UTF-8 Wavefront source")?;
        let line = line.trim_end_matches(['\r', '\n']);
        if line.len() > 1024 * 1024 {
            return Err("OBJ physical line exceeds 1 MiB".into());
        }
        Ok(Some(line.to_owned()))
    }
    fn content(line: &str) -> &str {
        line.split('#').next().unwrap_or("").trim_end()
    }
    let mut line_no = 0usize;
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let result = (|| {
            let Some(first) = physical_line(&mut reader)? else {
                return Ok(None);
            };
            line_no += 1;
            let start = line_no;
            let Some(prefix) = content(&first).strip_suffix('\\') else {
                return Ok(Some((start, Cow::Owned(first))));
            };
            let mut joined = prefix.to_owned();
            loop {
                let next = physical_line(&mut reader)?
                    .ok_or_else(|| format!("Line {start}: unterminated continuation"))?;
                line_no += 1;
                let next = content(&next).trim_start();
                let continuation = next.strip_suffix('\\');
                let part = continuation.unwrap_or(next);
                if joined.len().saturating_add(part.len()).saturating_add(1) > 1024 * 1024 {
                    return Err(format!("Line {start}: continued statement exceeds 1 MiB"));
                }
                joined.push(' ');
                joined.push_str(part);
                if continuation.is_none() {
                    return Ok(Some((start, Cow::Owned(joined))));
                }
            }
        })();
        match result {
            Ok(Some(line)) => Some(Ok(line)),
            Ok(None) => {
                done = true;
                None
            }
            Err(error) => {
                done = true;
                Some(Err(error))
            }
        }
    })
}

fn source_lines(
    path: &Path,
) -> Result<impl Iterator<Item = Result<(usize, Cow<'static, str>), String>>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(stream_logical_lines(std::io::BufReader::new(file)))
}

fn text(path: &Path, limit: usize) -> Result<String, String> {
    String::from_utf8(read_file(path, limit)?).map_err(|_| "Expected UTF-8 Wavefront source".into())
}

fn relative(name: &str) -> Result<&Path, String> {
    let path = Path::new(name);
    if name.is_empty()
        || name.contains([':', '\\', '\0'])
        || name.chars().any(char::is_control)
        || name
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
        || path.is_absolute()
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(
            "Wavefront dependencies must be relative paths without parent traversal".into(),
        );
    }
    Ok(path)
}

fn material_libraries(arg: &str) -> Result<Vec<&str>, String> {
    let words: Vec<_> = arg.split_whitespace().take(4097).collect();
    if words.len() > 4096 {
        return Err("Too many OBJ dependencies".into());
    }
    // Preserve existing support for a single library whose filename contains spaces.
    let names = if words.len() > 1
        && words.iter().all(|name| {
            Path::new(name)
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("mtl"))
        }) {
        words
    } else {
        vec![arg]
    };
    if names.len() > 4096 {
        return Err("Too many OBJ dependencies".into());
    }
    for name in &names {
        relative(name)?;
    }
    Ok(names)
}

/// Inspect the MTL files and diffuse maps declared by a Wavefront source.
pub fn inspect_obj_dependencies(path: &Path) -> Result<Vec<DependencyInspection>, String> {
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    let mut libraries = std::collections::BTreeSet::new();
    for line in source_lines(path)? {
        let (_, line) = line?;
        let (op, arg) = statement(&line);
        if op == "mtllib" {
            libraries.extend(material_libraries(arg)?.into_iter().map(str::to_owned));
            if libraries.len() > 4096 {
                return Err("Too many OBJ dependencies".into());
            }
        }
    }
    let mut paths: std::collections::BTreeSet<_> = libraries.iter().cloned().collect();
    for library in libraries {
        // Missing libraries remain visible to the registry.
        let Ok(resolved) = dependency(base, &library) else {
            continue;
        };
        let Ok(data) = text(&resolved, 4 * 1024 * 1024) else {
            continue;
        };
        let prefix = library.rsplit_once('/').map(|(dir, _)| dir);
        for line in logical_lines(&data) {
            let (_, line) = line?;
            let (op, arg) = statement(&line);
            if matches!(op, "map_Kd" | "map_Ke" | "norm" | "map_Pr" | "map_Pm") {
                relative(arg)?;
                let name = prefix.map_or_else(|| arg.to_owned(), |dir| format!("{dir}/{arg}"));
                paths.insert(name);
                if paths.len() > 4096 {
                    return Err("Too many OBJ dependencies".into());
                }
            }
        }
    }
    let mut total = 0usize;
    Ok(paths
        .into_iter()
        .map(|uri| {
            let fingerprint = dependency(base, &uri)
                .and_then(|p| read_file(&p, MAX_FILE))
                .and_then(|bytes| {
                    total = total
                        .checked_add(bytes.len())
                        .ok_or("Dependency size overflow")?;
                    if total > 256 * 1024 * 1024 {
                        return Err("Dependency inspection exceeds 256 MB".into());
                    }
                    Ok(digest::hex(&digest::fingerprint(&bytes)))
                });
            DependencyInspection { uri, fingerprint }
        })
        .collect())
}

fn dependency(base: &Path, name: &str) -> Result<PathBuf, String> {
    let root = base.canonicalize().map_err(|e| e.to_string())?;
    let path = root
        .join(relative(name)?)
        .canonicalize()
        .map_err(|e| format!("{name}: {e}"))?;
    if !path.starts_with(root) || !path.is_file() {
        return Err("Wavefront dependency leaves the source folder".into());
    }
    Ok(path)
}

#[derive(Clone, Copy)]
enum ObjFiles<'a> {
    Live(&'a Path),
    Snapshot(&'a BTreeMap<String, Vec<u8>>),
}

impl ObjFiles<'_> {
    fn read(self, name: &str, limit: usize) -> Result<Vec<u8>, String> {
        relative(name)?;
        match self {
            Self::Live(base) => read_file(&dependency(base, name)?, limit),
            Self::Snapshot(files) => {
                let data = files.get(name).ok_or("Missing OBJ dependency snapshot")?;
                if data.len() > limit {
                    return Err("OBJ dependency exceeds import limit".into());
                }
                Ok(data.clone())
            }
        }
    }
}

fn child_name(parent: &str, child: &str) -> Result<String, String> {
    relative(child)?;
    Ok(parent
        .rsplit_once('/')
        .map_or_else(|| child.to_owned(), |(dir, _)| format!("{dir}/{child}")))
}

pub(super) fn snapshot_obj(bytes: &[u8], base: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let source = std::str::from_utf8(bytes).map_err(|_| "Expected UTF-8 Wavefront source")?;
    snapshot_obj_lines(logical_lines(source), base)
}

pub(super) fn snapshot_obj_file(path: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    snapshot_obj_lines(source_lines(path)?, base)
}

fn snapshot_obj_lines<'a>(
    lines: impl Iterator<Item = Result<(usize, Cow<'a, str>), String>>,
    base: &Path,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut files = BTreeMap::new();
    let mut total = 0usize;
    let mut add = |name: &str, limit: usize, files: &mut BTreeMap<String, Vec<u8>>| {
        if !files.contains_key(name) {
            if files.len() >= 4096 {
                return Err("Too many OBJ dependencies".to_owned());
            }
            let data = ObjFiles::Live(base).read(name, limit)?;
            total = total
                .checked_add(data.len())
                .ok_or("Dependency size overflow")?;
            if total > 256 * 1024 * 1024 {
                return Err("OBJ dependency snapshot exceeds 256 MB".into());
            }
            files.insert(name.to_owned(), data);
        }
        Ok(())
    };
    let mut libraries = std::collections::BTreeSet::new();
    for line in lines {
        let (_, line) = line?;
        let (op, arg) = statement(&line);
        if op == "mtllib" {
            libraries.extend(material_libraries(arg)?.into_iter().map(str::to_owned));
            if libraries.len() > 4096 {
                return Err("Too many OBJ dependencies".into());
            }
        }
    }
    for library in libraries {
        add(&library, 4 * 1024 * 1024, &mut files)?;
        let data = std::str::from_utf8(&files[&library]).map_err(|_| "Expected UTF-8 MTL")?;
        let mut maps = Vec::new();
        for line in logical_lines(data) {
            let (_, line) = line?;
            let (op, arg) = statement(&line);
            if matches!(op, "map_Kd" | "map_Ke" | "norm" | "map_Pr" | "map_Pm") {
                maps.push(arg.to_owned());
            }
        }
        for map in maps {
            add(&child_name(&library, &map)?, MAX_FILE, &mut files)?;
        }
    }
    Ok(files)
}

fn values<const N: usize>(s: &str) -> Result<[f32; N], String> {
    let mut out = [0.; N];
    let mut words = s.split_whitespace();
    for v in &mut out {
        *v = words
            .next()
            .ok_or("Missing numeric value")?
            .parse::<f32>()
            .map_err(|_| "Invalid number")?;
        if !v.is_finite() {
            return Err("Nonfinite number".into());
        }
    }
    if words.next().is_some() {
        return Err("Unexpected numeric value".into());
    }
    Ok(out)
}

fn statement(line: &str) -> (&str, &str) {
    let line = line.split('#').next().unwrap_or("").trim();
    line.split_once(char::is_whitespace)
        .map_or((line, ""), |(a, b)| (a, b.trim()))
}

/// Report OBJ and MTL features that the static importer cannot represent.
pub fn inspect_obj_compatibility(path: &Path) -> Result<Vec<ImportNotice>, String> {
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    let mut notices = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut libraries = std::collections::BTreeSet::new();
    let mut add = |location: String, code: String, message: String| {
        if notices.len() < 200 && seen.insert(code) {
            notices.push(ImportNotice { location, message });
        }
    };
    for line in source_lines(path)? {
        let (i, line) = line?;
        let (op, arg) = statement(&line);
        let location = format!("OBJ line {i}");
        match op {
            "mtllib" => {
                libraries.extend(material_libraries(arg)?.into_iter().map(str::to_owned));
                if libraries.len() > 4096 {
                    return Err("Too many OBJ dependencies".into());
                }
            }
            "v" if arg.split_whitespace().count() > 3 => add(
                location,
                "vertex-extra".into(),
                "Vertex weights and colors are unsupported".into(),
            ),
            "vt" if !(1..=2).contains(&arg.split_whitespace().count()) => add(
                location,
                "uv-size".into(),
                "Texture coordinates must have one or two components".into(),
            ),
            "p" | "l" | "curv" | "curv2" | "surf" | "vp" => add(
                location,
                format!("geometry-{op}"),
                format!("Geometry directive {op} is omitted by static import"),
            ),
            _ => {}
        }
    }
    let mut total = 0usize;
    for library in libraries {
        let data = dependency(base, &library).and_then(|p| text(&p, 4 * 1024 * 1024));
        let data = match data {
            Ok(data) => data,
            Err(error) => {
                add(library.clone(), format!("missing-{library}"), error);
                continue;
            }
        };
        total = total.saturating_add(data.len());
        if total > 256 * 1024 * 1024 {
            return Err("MTL inspection exceeds 256 MB".into());
        }
        for line in logical_lines(&data) {
            let (i, line) = line?;
            let (op, arg) = statement(&line);
            let location = format!("{library}, line {i}");
            if matches!(op, "map_Kd" | "map_Ke" | "norm" | "map_Pr" | "map_Pm")
                && arg.starts_with('-')
            {
                add(
                    location,
                    "map-options".into(),
                    "MTL texture options are unsupported".into(),
                );
            } else if (op.starts_with("map_")
                && !matches!(op, "map_Kd" | "map_Ke" | "map_Pr" | "map_Pm"))
                || matches!(op, "bump" | "disp" | "decal" | "refl" | "Tf" | "Ni" | "Ks")
            {
                add(
                    location,
                    format!("mtl-{op}"),
                    format!("MTL property {op} is ignored"),
                );
            }
        }
    }
    Ok(notices)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Corner {
    position: usize,
    uv: Option<usize>,
    normal: Option<usize>,
}

fn index(s: &str, count: usize) -> Result<usize, String> {
    let n = s.parse::<i64>().map_err(|_| "Invalid OBJ index")?;
    let i = if n > 0 {
        n - 1
    } else if n < 0 {
        count as i64 + n
    } else {
        -1
    };
    if i < 0 || i as usize >= count {
        return Err("OBJ index out of range".into());
    }
    Ok(i as usize)
}

fn corner(s: &str, positions: usize, uvs: usize, normals: usize) -> Result<Corner, String> {
    let mut parts = s.split('/');
    let position = index(parts.next().unwrap_or(""), positions)?;
    let uv = parts
        .next()
        .filter(|s| !s.is_empty())
        .map(|s| index(s, uvs))
        .transpose()?;
    let normal = parts
        .next()
        .filter(|s| !s.is_empty())
        .map(|s| index(s, normals))
        .transpose()?;
    if parts.next().is_some() {
        return Err("Invalid OBJ face corner".into());
    }
    Ok(Corner {
        position,
        uv,
        normal,
    })
}

// Ear clipping in the dominant plane handles simple concave polygons.
fn triangulate(points: &[[f32; 3]]) -> Result<Vec<[usize; 3]>, String> {
    if !(3..=128).contains(&points.len()) {
        return Err("OBJ faces need 3 to 128 corners".into());
    }
    let mut normal = [0f64; 3];
    for i in 0..points.len() {
        let a = points[i].map(f64::from);
        let b = points[(i + 1) % points.len()].map(f64::from);
        for k in 0..3 {
            normal[k] += (a[(k + 1) % 3] - b[(k + 1) % 3]) * (a[(k + 2) % 3] + b[(k + 2) % 3]);
        }
    }
    let axis = (0..3)
        .max_by(|&a, &b| normal[a].abs().total_cmp(&normal[b].abs()))
        .unwrap();
    if normal[axis].abs() < 1e-12 {
        return Err("Degenerate OBJ face".into());
    }
    let p: Vec<_> = points
        .iter()
        .map(|v| [f64::from(v[(axis + 1) % 3]), f64::from(v[(axis + 2) % 3])])
        .collect();
    let cross = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    for i in 0..p.len() {
        let next_i = (i + 1) % p.len();
        for j in i + 1..p.len() {
            let next_j = (j + 1) % p.len();
            if next_i == j || next_j == i {
                continue;
            }
            let [a, b, c, d] = [p[i], p[next_i], p[j], p[next_j]];
            let overlaps = (0..2)
                .all(|k| a[k].min(b[k]) <= c[k].max(d[k]) && c[k].min(d[k]) <= a[k].max(b[k]));
            if overlaps
                && cross(a, b, c) * cross(a, b, d) <= 0.
                && cross(c, d, a) * cross(c, d, b) <= 0.
            {
                return Err("Self-intersecting OBJ face".into());
            }
        }
    }
    let sign = normal[axis].signum();
    let mut remaining: Vec<_> = (0..p.len()).collect();
    let mut triangles = Vec::with_capacity(p.len() - 2);
    while remaining.len() > 3 {
        let mut ear = None;
        for j in 0..remaining.len() {
            let a = remaining[(j + remaining.len() - 1) % remaining.len()];
            let b = remaining[j];
            let c = remaining[(j + 1) % remaining.len()];
            if cross(p[a], p[b], p[c]) * sign <= 1e-12 {
                continue;
            }
            let contains = remaining.iter().copied().any(|i| {
                i != a
                    && i != b
                    && i != c
                    && cross(p[a], p[b], p[i]) * sign >= -1e-12
                    && cross(p[b], p[c], p[i]) * sign >= -1e-12
                    && cross(p[c], p[a], p[i]) * sign >= -1e-12
            });
            if !contains {
                ear = Some((j, [a, b, c]));
                break;
            }
        }
        let (j, tri) = ear.ok_or("Cannot triangulate OBJ face")?;
        triangles.push(tri);
        remaining.remove(j);
    }
    if cross(p[remaining[0]], p[remaining[1]], p[remaining[2]]) * sign <= 1e-12 {
        return Err("Degenerate OBJ triangle".into());
    }
    triangles.push([remaining[0], remaining[1], remaining[2]]);
    Ok(triangles)
}

#[derive(Default)]
struct ObjMaterials {
    names: BTreeMap<String, usize>,
    materials: Vec<Material>,
    textures: Vec<Texture>,
    slots: Vec<Option<u32>>,
    emissive: Vec<Option<u32>>,
    normals: Vec<Option<NormalTexture>>,
    pbr: Vec<PbrMaps>,
    texture_ids: BTreeMap<String, u32>,
}

#[derive(Default)]
struct PbrMaps {
    roughness: Option<String>,
    metallic: Option<String>,
    roughness_factor: bool,
    metallic_factor: bool,
}

impl ObjMaterials {
    fn new() -> Self {
        Self {
            materials: vec![Material::default()],
            slots: vec![None],
            emissive: vec![None],
            normals: vec![None],
            pbr: vec![PbrMaps::default()],
            ..Self::default()
        }
    }
    fn texture(&mut self, files: ObjFiles<'_>, library: &str, arg: &str) -> Result<u32, String> {
        if arg.starts_with('-') {
            return Err("MTL texture options are unsupported".into());
        }
        let image = child_name(library, arg)?;
        if texture_format(Path::new(&image)).is_none() {
            return Err("MTL textures must be PNG, JPEG, TGA or BMP".into());
        }
        if let Some(&id) = self.texture_ids.get(&image) {
            return Ok(id);
        }
        let texture = decode_texture(Path::new(&image), &files.read(&image, 8 * 1024 * 1024)?)?;
        if self
            .textures
            .iter()
            .map(|t| t.pixels().len())
            .sum::<usize>()
            .saturating_add(texture.pixels().len())
            > gana_core::MAX_TEXTURE_BYTES
        {
            return Err("OBJ texture budget exceeded".into());
        }
        let id = self.textures.len() as u32;
        self.textures.push(texture);
        self.texture_ids.insert(image, id);
        Ok(id)
    }
    fn load(&mut self, files: ObjFiles<'_>, library: &str) -> Result<(), String> {
        let data = String::from_utf8(files.read(library, 4 * 1024 * 1024)?)
            .map_err(|_| "Expected UTF-8 MTL")?;
        let mut current = None;
        for line in logical_lines(&data) {
            let (_, line) = line?;
            let (op, arg) = statement(&line);
            if op == "newmtl" {
                if arg.is_empty() || self.names.contains_key(arg) || self.materials.len() >= 4096 {
                    return Err("Invalid or duplicate MTL material".into());
                }
                let i = self.materials.len();
                self.names.insert(arg.into(), i);
                self.materials.push(Material::default());
                self.slots.push(None);
                self.emissive.push(None);
                self.normals.push(None);
                self.pbr.push(PbrMaps::default());
                current = Some(i);
            } else if let Some(i) = current {
                match op {
                    "Kd" => self.materials[i].base_color[..3].copy_from_slice(&values::<3>(arg)?),
                    "Ke" => self.materials[i].emissive = values(arg)?,
                    "Ns" => {
                        let [ns] = values(arg)?;
                        if ns < 0. {
                            return Err("Invalid MTL shininess".into());
                        }
                        self.materials[i].roughness = (2. / (ns + 2.)).sqrt().clamp(0., 1.);
                        self.pbr[i].roughness_factor = true;
                    }
                    "Pr" => {
                        let [v] = values(arg)?;
                        self.materials[i].roughness = v;
                        self.pbr[i].roughness_factor = true;
                    }
                    "Pm" => {
                        let [v] = values(arg)?;
                        self.materials[i].metallic = v;
                        self.pbr[i].metallic_factor = true;
                    }
                    "d" => {
                        let [v] = values(arg)?;
                        if !(0.0..=1.0).contains(&v) {
                            return Err("Invalid MTL opacity".into());
                        }
                        self.materials[i].base_color[3] = v;
                    }
                    "Tr" => {
                        let [v] = values(arg)?;
                        if !(0.0..=1.0).contains(&v) {
                            return Err("Invalid MTL transparency".into());
                        }
                        self.materials[i].base_color[3] = 1. - v;
                    }
                    "map_Kd" => self.slots[i] = Some(self.texture(files, library, arg)?),
                    "map_Ke" => self.emissive[i] = Some(self.texture(files, library, arg)?),
                    "map_Pr" | "map_Pm" => {
                        if arg.starts_with('-') {
                            return Err("MTL texture options are unsupported".into());
                        }
                        let name = child_name(library, arg)?;
                        if texture_format(Path::new(&name)).is_none() {
                            return Err("MTL textures must be PNG, JPEG, TGA or BMP".into());
                        }
                        if op == "map_Pr" {
                            self.pbr[i].roughness = Some(name);
                        } else {
                            self.pbr[i].metallic = Some(name);
                        }
                    }
                    // The common norm extension explicitly denotes a tangent-space normal map.
                    // Height maps declared with bump or map_Bump are not treated as normals.
                    "norm" => {
                        self.normals[i] = Some(NormalTexture {
                            texture: self.texture(files, library, arg)?,
                            scale: 1.,
                        })
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn pack_pbr(&mut self, files: ObjFiles<'_>) -> Result<Vec<Option<u32>>, String> {
        let mut packed = BTreeMap::new();
        let mut slots = vec![None; self.materials.len()];
        for (i, maps) in self.pbr.iter().enumerate() {
            if maps.roughness.is_none() && maps.metallic.is_none() {
                continue;
            }
            if maps.roughness.is_some() && !maps.roughness_factor {
                self.materials[i].roughness = 1.;
            }
            if maps.metallic.is_some() && !maps.metallic_factor {
                self.materials[i].metallic = 1.;
            }
            let key = (maps.roughness.clone(), maps.metallic.clone());
            if let Some(&id) = packed.get(&key) {
                slots[i] = Some(id);
                continue;
            }
            let read = |name: &Option<String>| -> Result<Option<Texture>, String> {
                name.as_ref()
                    .map(|name| {
                        decode_texture(Path::new(name), &files.read(name, 8 * 1024 * 1024)?)
                    })
                    .transpose()
            };
            let rough = read(&maps.roughness)?;
            let metal = read(&maps.metallic)?;
            let shape = rough.as_ref().or(metal.as_ref()).ok_or("Missing PBR map")?;
            if rough
                .as_ref()
                .zip(metal.as_ref())
                .is_some_and(|(a, b)| a.width() != b.width() || a.height() != b.height())
            {
                return Err("MTL roughness and metallic maps must have matching dimensions".into());
            }
            let mut pixels = Vec::with_capacity(shape.pixels().len());
            for n in (0..shape.pixels().len()).step_by(4) {
                pixels.extend_from_slice(&[
                    255,
                    rough.as_ref().map_or(255, |t| t.pixels()[n]),
                    metal.as_ref().map_or(255, |t| t.pixels()[n]),
                    255,
                ]);
            }
            let texture = Texture::new(shape.width(), shape.height(), pixels)?;
            if self
                .textures
                .iter()
                .map(|t| t.pixels().len())
                .sum::<usize>()
                .saturating_add(texture.pixels().len())
                > gana_core::MAX_TEXTURE_BYTES
            {
                return Err("OBJ texture budget exceeded".into());
            }
            let id = self.textures.len() as u32;
            self.textures.push(texture);
            packed.insert(key, id);
            slots[i] = Some(id);
        }
        Ok(slots)
    }
}

/// Import static OBJ polygons, explicit normals, UVs and supported MTL texture maps.
pub fn import_obj(path: &Path) -> Result<MeshAsset, String> {
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    convert_obj_lines(path, source_lines(path)?, ObjFiles::Live(base))
}

/// Stream OBJ statements and partition the converted geometry into engine-sized meshes.
pub fn import_obj_sections(path: &Path) -> Result<Vec<MeshAsset>, String> {
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    parse_obj_lines(
        path,
        source_lines(path)?,
        ObjFiles::Live(base),
        Some((MAX_VERTICES, MAX_TRIANGLES)),
    )
}

pub(super) fn convert_obj_snapshot(
    path: &Path,
    bytes: &[u8],
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<MeshAsset, String> {
    convert_obj(path, bytes, ObjFiles::Snapshot(files))
}

pub(super) fn convert_obj_file_snapshot(
    path: &Path,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<MeshAsset, String> {
    convert_obj_lines(path, source_lines(path)?, ObjFiles::Snapshot(files))
}

fn convert_obj(path: &Path, bytes: &[u8], files: ObjFiles<'_>) -> Result<MeshAsset, String> {
    let data = std::str::from_utf8(bytes).map_err(|_| "Expected UTF-8 Wavefront source")?;
    convert_obj_lines(path, logical_lines(data), files)
}

fn convert_obj_lines<'a>(
    path: &Path,
    lines: impl Iterator<Item = Result<(usize, Cow<'a, str>), String>>,
    files: ObjFiles<'_>,
) -> Result<MeshAsset, String> {
    parse_obj_lines(path, lines, files, None)?
        .into_iter()
        .next()
        .ok_or_else(|| "No OBJ triangles found".into())
}

fn parse_obj_lines<'a>(
    path: &Path,
    lines: impl Iterator<Item = Result<(usize, Cow<'a, str>), String>>,
    files: ObjFiles<'_>,
    section_limits: Option<(usize, usize)>,
) -> Result<Vec<MeshAsset>, String> {
    let vertex_limit = if section_limits.is_some() {
        MAX_OBJ_SECTION_VERTICES
    } else {
        MAX_VERTICES
    };
    let triangle_limit = if section_limits.is_some() {
        MAX_OBJ_SECTION_TRIANGLES
    } else {
        MAX_TRIANGLES
    };
    let mut positions = Vec::new();
    let mut uvs = Vec::new();
    let mut normals = Vec::new();
    let mut vertices = Vec::new();
    let mut texcoords = Vec::new();
    let mut vertex_normals = Vec::new();
    let mut smoothing_keys = Vec::new();
    let mut triangles = Vec::new();
    let mut slots = Vec::new();
    let mut corners = HashMap::new();
    let mut materials = ObjMaterials::new();
    let mut loaded_libraries = std::collections::BTreeSet::new();
    let mut material = 0usize;
    let mut smoothing = None;
    let mut has_normals = false;
    let mut missing_uv_materials = std::collections::BTreeSet::new();
    for line in lines {
        let (line_no, line) = line?;
        let (op, arg) = statement(&line);
        let mut parse = || -> Result<(), String> {
            match op {
                "v" => {
                    if positions.len() >= vertex_limit {
                        return Err("Too many OBJ positions".into());
                    }
                    positions.push(values::<3>(arg)?);
                }
                "vt" => {
                    if uvs.len() >= vertex_limit {
                        return Err("Too many OBJ UVs".into());
                    }
                    let [u, v] = if arg.split_whitespace().count() == 1 {
                        let [u] = values(arg)?;
                        [u, 0.]
                    } else {
                        values(arg)?
                    };
                    uvs.push([u, 1. - v]);
                }
                "vn" => {
                    if normals.len() >= vertex_limit {
                        return Err("Too many OBJ normals".into());
                    }
                    let n = values::<3>(arg)?;
                    let len = n.iter().map(|x| x * x).sum::<f32>().sqrt();
                    if !len.is_finite() || len < 1e-10 {
                        return Err("Invalid OBJ normal".into());
                    }
                    normals.push(n.map(|x| x / len));
                }
                "mtllib" => {
                    for library in material_libraries(arg)? {
                        if loaded_libraries.insert(library.to_owned()) {
                            if loaded_libraries.len() > 4096 {
                                return Err("Too many OBJ dependencies".into());
                            }
                            materials.load(files, library)?;
                        }
                    }
                }
                "usemtl" => material = *materials.names.get(arg).ok_or("Unknown OBJ material")?,
                "s" => {
                    smoothing = match arg {
                        "off" | "0" => None,
                        "on" => Some(1),
                        value => Some(
                            value
                                .parse::<u32>()
                                .map_err(|_| "Invalid OBJ smoothing group")?,
                        ),
                    };
                    if smoothing == Some(0) {
                        return Err("Invalid OBJ smoothing group".into());
                    }
                }
                "f" => {
                    let parts: Vec<_> = arg
                        .split_whitespace()
                        .take(129)
                        .map(|s| corner(s, positions.len(), uvs.len(), normals.len()))
                        .collect::<Result<_, _>>()?;
                    let points: Vec<_> = parts.iter().map(|c| positions[c.position]).collect();
                    let faces = triangulate(&points)?;
                    if triangles.len() + faces.len() > triangle_limit {
                        return Err("Too many OBJ triangles".into());
                    }
                    let mut indices = Vec::with_capacity(parts.len());
                    for c in parts {
                        if c.uv.is_none() {
                            missing_uv_materials.insert(material);
                        }
                        let group = if c.normal.is_none() { smoothing } else { None };
                        let key = (c, group);
                        let i = if let Some(&i) = corners.get(&key) {
                            i
                        } else {
                            if vertices.len() >= vertex_limit {
                                return Err("Too many OBJ vertices".into());
                            }
                            let i = vertices.len() as u32;
                            vertices.push(positions[c.position]);
                            texcoords.push(c.uv.map_or([0.; 2], |i| uvs[i]));
                            vertex_normals.push(c.normal.map_or([0.; 3], |i| normals[i]));
                            smoothing_keys.push(group.map(|g| (c.position, g)));
                            has_normals |= c.normal.is_some() || group.is_some();
                            corners.insert(key, i);
                            i
                        };
                        indices.push(i);
                    }
                    for f in faces {
                        triangles.push(f.map(|i| indices[i]));
                        slots.push(material as u32);
                    }
                }
                _ => {}
            }
            Ok(())
        };
        parse().map_err(|e| format!("OBJ line {line_no}: {e}"))?;
    }
    if missing_uv_materials.iter().any(|&i| {
        materials.slots[i].is_some()
            || materials.emissive[i].is_some()
            || materials.normals[i].is_some()
            || materials.pbr[i].roughness.is_some()
            || materials.pbr[i].metallic.is_some()
    }) {
        return Err("Textured OBJ faces require UV coordinates".into());
    }
    // Accumulate area-weighted normals by source position and smoothing group.
    // UV seams share the same normal while different groups stay separate.
    let mut accumulated: HashMap<(usize, u32), [f64; 3]> = HashMap::new();
    let generate_smooth = smoothing_keys.iter().any(Option::is_some);
    for triangle in triangles.iter().filter(|_| generate_smooth) {
        let [a, b, c] = triangle.map(|i| vertices[i as usize].map(f64::from));
        let u = std::array::from_fn::<_, 3, _>(|i| b[i] - a[i]);
        let v = std::array::from_fn::<_, 3, _>(|i| c[i] - a[i]);
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        for &i in triangle {
            if let Some(key) = smoothing_keys[i as usize] {
                let sum = accumulated.entry(key).or_default();
                for axis in 0..3 {
                    sum[axis] += n[axis];
                }
            }
        }
    }
    for (normal, key) in vertex_normals.iter_mut().zip(smoothing_keys) {
        if let Some(sum) = key.and_then(|key| accumulated.get(&key)) {
            let length = sum.iter().map(|v| v * v).sum::<f64>().sqrt();
            if length > 1e-20 && length.is_finite() {
                *normal = sum.map(|v| (v / length) as f32);
            }
        }
    }
    let pbr = materials.pack_pbr(files)?;
    if let Some((section_vertices, section_triangles)) = section_limits {
        let surface_textures = materials
            .emissive
            .into_iter()
            .map(|emissive| SurfaceTextures {
                emissive,
                occlusion: None,
            })
            .collect();
        let geometry = Geometry {
            vertices,
            triangles,
            slots,
            texcoords,
            vertex_normals,
            has_vertex_normals: has_normals,
            materials: materials.materials,
            textures: materials.textures,
            material_textures: materials.slots,
            normal_textures: materials.normals,
            metallic_roughness_textures: pbr,
            surface_textures,
            ..Default::default()
        };
        let mut sections = Vec::new();
        super::sections::partition_geometry(
            &geometry,
            section_vertices,
            section_triangles,
            |section| {
                if sections.len() >= 100_000 {
                    return Err("Mesh sections exceed the scene object limit".into());
                }
                sections.push(finish_geometry(
                    section,
                    format!("{} section {}", source_name(path), sections.len() + 1),
                )?);
                Ok(())
            },
        )?;
        if sections.is_empty() {
            return Err("No OBJ triangles found".into());
        }
        return Ok(sections);
    }
    let mut mesh = Mesh::new(vertices, triangles)?.with_materials(materials.materials, slots)?;
    if has_normals {
        mesh = mesh.with_vertex_normals(vertex_normals)?;
    }
    if !materials.textures.is_empty() {
        mesh = mesh.with_textures(texcoords, materials.textures, materials.slots)?;
        mesh = mesh.with_metallic_roughness_textures(pbr)?;
        mesh = mesh.with_normal_textures(materials.normals)?;
        let surface = materials
            .emissive
            .into_iter()
            .map(|emissive| SurfaceTextures {
                emissive,
                occlusion: None,
            })
            .collect();
        mesh = mesh.with_surface_textures(surface)?;
    }
    Ok(vec![MeshAsset::new(source_name(path), mesh)?])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "gana-obj-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn write(&self, source: &str) -> PathBuf {
            let path = self.0.join("model.obj");
            std::fs::write(&path, source).unwrap();
            path
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn sectioned_obj_preserves_materials_uvs_and_smoothing_across_boundaries() {
        let temp = Temp::new();
        std::fs::write(
            temp.0.join("paint.mtl"),
            "newmtl Red\nKd 1 0 0\nmap_Kd color.png\nnewmtl Blue\nKd 0 0 1\nmap_Kd color.png\n",
        )
        .unwrap();
        std::fs::write(
            temp.0.join("color.png"),
            include_bytes!("../../../examples/assets/paving.png"),
        )
        .unwrap();
        let source = "mtllib paint.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nvt 0 0\nvt 1 0\nvt 0 1\nvt 1 1\ns 1\nusemtl Red\nf 1/1 2/2 3/3\nusemtl Blue\nf -4/4 -1/2 -3/1\n";
        let path = temp.write(source);
        let single = import_obj(&path).unwrap();
        let parts = parse_obj_lines(
            &path,
            logical_lines(source),
            ObjFiles::Live(&temp.0),
            Some((3, 1)),
        )
        .unwrap();
        assert_eq!(parts.len(), 2);
        for (index, part) in parts.iter().enumerate() {
            let original = single.mesh.triangles()[index];
            let section = part.mesh.triangles()[0];
            assert_eq!(
                part.mesh.triangle_materials()[0],
                single.mesh.triangle_materials()[index]
            );
            assert_eq!(part.mesh.materials(), single.mesh.materials());
            for (a, b) in original.into_iter().zip(section) {
                assert_eq!(
                    single.mesh.vertices()[a as usize],
                    part.mesh.vertices()[b as usize]
                );
                assert_eq!(
                    single.mesh.texcoords()[a as usize],
                    part.mesh.texcoords()[b as usize]
                );
                assert_eq!(
                    single.mesh.vertex_normals()[a as usize],
                    part.mesh.vertex_normals()[b as usize]
                );
            }
        }
    }

    #[test]
    fn sectioned_obj_exceeds_single_mesh_vertex_limit() {
        use std::io::Write;
        let temp = Temp::new();
        let path = temp.0.join("large.obj");
        let mut writer = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        let count = MAX_VERTICES + 1;
        assert!(count.is_multiple_of(3));
        for i in 0..count / 3 {
            let x = i * 2;
            writeln!(writer, "v {x} 0 0\nv {} 0 0\nv {x} 1 0", x + 1).unwrap();
        }
        for i in (1..count).step_by(3) {
            writeln!(writer, "f {i} {} {}", i + 1, i + 2).unwrap();
        }
        writer.flush().unwrap();
        assert!(import_obj(&path).is_err());
        let sections = import_obj_sections(&path).unwrap();
        assert_eq!(sections.len(), 2);
        assert_eq!(
            sections
                .iter()
                .map(|s| s.mesh.triangles().len())
                .sum::<usize>(),
            count / 3
        );
        assert!(sections
            .iter()
            .all(|s| s.mesh.vertices().len() <= MAX_VERTICES));
    }

    #[test]
    fn streamed_statements_match_in_memory_and_reject_bad_lines() {
        let source = "v 0 0 0\r\nf 1 \\\n 2 3 # face\n# comment\n";
        let expected: Vec<_> = logical_lines(source)
            .map(|line| line.map(|(n, s)| (n, s.into_owned())))
            .collect();
        let actual: Vec<_> = stream_logical_lines(std::io::Cursor::new(source))
            .map(|line| line.map(|(n, s)| (n, s.into_owned())))
            .collect();
        assert_eq!(actual, expected);
        assert!(stream_logical_lines(std::io::Cursor::new([0xff]))
            .next()
            .unwrap()
            .is_err());
        let oversized = vec![b'x'; 1024 * 1024 + 1];
        assert!(stream_logical_lines(std::io::Cursor::new(oversized))
            .next()
            .unwrap()
            .is_err());
        assert!(stream_logical_lines(std::io::Cursor::new("f 1 \\"))
            .next()
            .unwrap()
            .is_err());
    }

    #[test]
    #[ignore = "large source import stress test"]
    fn streamed_obj_exceeds_legacy_source_limit_and_reuses_cache() {
        let dir = Temp::new();
        let path = dir.0.join("large.obj");
        let mut file = std::fs::File::create(&path).unwrap();
        let mut comment = vec![b' '; 64 * 1024];
        comment[0] = b'#';
        *comment.last_mut().unwrap() = b'\n';
        for _ in 0..=1024 {
            std::io::Write::write_all(&mut file, &comment).unwrap();
        }
        std::io::Write::write_all(&mut file, b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
        drop(file);
        assert!(std::fs::metadata(&path).unwrap().len() > MAX_FILE as u64);
        let cache = dir.0.join("cache");
        let built = super::super::import_obj_cached(&path, &cache).unwrap();
        assert_eq!(built.state, super::super::CacheState::Built);
        let hit = super::super::import_obj_cached(&path, &cache).unwrap();
        assert_eq!(hit.state, super::super::CacheState::Hit);
        assert_eq!(hit.asset, built.asset);
        let (snapshot, fingerprint) = super::super::import_model_snapshot(&path).unwrap();
        assert_eq!(snapshot, built.asset);
        assert_eq!(super::super::model_fingerprint(&path).unwrap(), fingerprint);
    }

    #[test]
    fn multiple_material_libraries_are_indexed_and_invalidate_cache() {
        use super::super::{import_obj_cached, CacheState};
        let dir = Temp::new();
        let path = dir.write("mtllib first.mtl second.mtl\nmtllib first.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl Second\nf 1 2 3\n");
        std::fs::write(dir.0.join("first.mtl"), "newmtl First\nKd 1 0 0\n").unwrap();
        let second = dir.0.join("second.mtl");
        std::fs::write(&second, "newmtl Second\nKd 0 1 0\n").unwrap();
        assert_eq!(inspect_obj_dependencies(&path).unwrap().len(), 2);
        assert!(inspect_obj_compatibility(&path).unwrap().is_empty());
        let cache = dir.0.join("cache");
        let first = import_obj_cached(&path, &cache).unwrap();
        assert_eq!(first.state, CacheState::Built);
        assert_eq!(first.asset.mesh.materials()[2].base_color, [0., 1., 0., 1.]);
        assert_eq!(
            import_obj_cached(&path, &cache).unwrap().state,
            CacheState::Hit
        );
        std::fs::write(&second, "newmtl Second\nKd 0 0 1\n").unwrap();
        let changed = import_obj_cached(&path, &cache).unwrap();
        assert_eq!(changed.state, CacheState::Built);
        assert_eq!(
            changed.asset.mesh.materials()[2].base_color,
            [0., 0., 1., 1.]
        );
    }

    #[test]
    fn mtl_transparency_and_dissolve_follow_source_order() {
        let dir = Temp::new();
        let path =
            dir.write("mtllib model.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl Paint\nf 1 2 3\n");
        let library = dir.0.join("model.mtl");
        for (fields, opacity) in [("d 0.9\nTr 0.25", 0.75), ("Tr 0.25\nd 0.5", 0.5)] {
            std::fs::write(&library, format!("newmtl Paint\n{fields}\n")).unwrap();
            let asset = import_obj(&path).unwrap();
            assert_eq!(asset.mesh.materials()[1].base_color[3], opacity);
            assert!(inspect_obj_compatibility(&path).unwrap().is_empty());
        }
        for field in ["Tr -0.1", "d 1.1", "Tr NaN"] {
            std::fs::write(&library, format!("newmtl Paint\n{field}\n")).unwrap();
            assert!(import_obj(&path).is_err());
        }
    }

    #[test]
    fn continued_obj_and_mtl_statements_work_in_cached_imports() {
        let dir = Temp::new();
        let path = dir.write("mtllib \\\n model.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl Paint\nf 1/1 2/2 \\\n 3/3\n");
        std::fs::write(
            dir.0.join("model.mtl"),
            "newmtl Paint\nmap_Kd \\\n color.png\n",
        )
        .unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/paving.png"),
            dir.0.join("color.png"),
        )
        .unwrap();
        let live = import_obj(&path).unwrap();
        assert_eq!(live.mesh.triangles(), &[[0, 1, 2]]);
        assert_eq!(live.mesh.textures().len(), 1);
        assert_eq!(inspect_obj_dependencies(&path).unwrap().len(), 2);
        let cached = super::super::import_obj_cached(&path, &dir.0.join("cache")).unwrap();
        assert_eq!(cached.asset, live);
        assert!(inspect_obj_compatibility(&path).unwrap().is_empty());
    }

    #[test]
    fn continued_statements_reject_truncation_and_report_source_lines() {
        let lines: Vec<_> = logical_lines("v 0 0 0\nf 1 \\\n 2 3\n# comment \\\n")
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(lines[1].0, 2);
        assert_eq!(lines[1].1, "f 1  2 3");
        assert_eq!(lines[2].0, 4);
        assert!(logical_lines("f 1 \\\n").next().unwrap().is_err());
        let large = format!("f {}\\\n 3", "1 ".repeat(600_000));
        assert!(logical_lines(&large).next().unwrap().is_err());
    }

    #[test]
    fn single_component_obj_uv_defaults_v_to_zero() {
        let dir = Temp::new();
        let path = dir.write("mtllib model.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0.25\nvt 0.5 0.5\nvt 1\nusemtl Paint\nf 1/1 2/2 3/3\n");
        std::fs::write(dir.0.join("model.mtl"), "newmtl Paint\nmap_Kd color.png\n").unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/paving.png"),
            dir.0.join("color.png"),
        )
        .unwrap();
        let asset = import_obj(&path).unwrap();
        assert_eq!(asset.mesh.texcoords(), &[[0.25, 1.], [0.5, 0.5], [1., 1.]]);
        assert!(inspect_obj_compatibility(&path).unwrap().is_empty());
        assert!(
            import_obj(&dir.write("v 0 0 0\nv 1 0 0\nv 0 1 0\nvt 1 2 3\nf 1/1 2/1 3/1")).is_err()
        );
    }

    #[test]
    fn imports_concave_textured_sample_with_relative_indices() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/courtyard.obj");
        let asset = import_obj(&path).unwrap();
        let mesh = &asset.mesh;
        assert_eq!(mesh.vertices().len(), 6);
        assert_eq!(mesh.triangles().len(), 4);
        assert_eq!(mesh.textures().len(), 1);
        assert_eq!(mesh.materials()[1].roughness, 0.75);
        assert_eq!(mesh.material_textures()[1], Some(0));
        assert!(mesh.vertex_normals().iter().all(|n| *n == [0., 1., 0.]));
        assert_eq!(mesh.texcoords().len(), 6);
        let mut scene = gana_core::Scene::default();
        scene.add_asset(asset).unwrap();
        assert_eq!(
            gana_core::scene_io::decode(&gana_core::scene_io::encode(&scene).unwrap()).unwrap(),
            scene
        );
    }

    #[test]
    fn rejects_invalid_faces_and_unsafe_dependencies() {
        let dir = Temp::new();
        for source in [
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 0 2 3",
            "v 0 0 0\nv 1 0 0\nv 2 0 0\nf 1 2 3",
            "v 0 0 0\nv 1 1 0\nv 0 1 0\nv 1 0 0\nf 1 2 3 4",
            "mtllib ../outside.mtl",
            "mtllib C:/outside.mtl",
            "v NaN 0 0",
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1/4 2/4 3/4",
        ] {
            assert!(import_obj(&dir.write(source)).is_err(), "{source}");
        }
        std::fs::write(
            dir.0.join("model.mtl"),
            "newmtl Test\nmap_Kd ../outside.png",
        )
        .unwrap();
        assert!(import_obj(&dir.write("mtllib model.mtl")).is_err());
    }

    #[test]
    fn indexes_nested_materials_and_missing_textures_without_losing_identity() {
        let dir = Temp::new();
        std::fs::create_dir(dir.0.join("materials")).unwrap();
        dir.write("mtllib materials/paint%20coat.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3");
        std::fs::write(
            dir.0.join("materials/paint%20coat.mtl"),
            "newmtl Paint\nmap_Kd missing.png",
        )
        .unwrap();
        let deps = inspect_obj_dependencies(&dir.0.join("model.obj")).unwrap();
        assert_eq!(deps.len(), 2);
        assert!(deps
            .iter()
            .any(|d| d.uri == "materials/paint%20coat.mtl" && d.fingerprint.is_ok()));
        assert!(deps
            .iter()
            .any(|d| d.uri == "materials/missing.png" && d.fingerprint.is_err()));
        let mut registry = super::super::AssetRegistry::default();
        let result = registry.index_model(&dir.0, "model.obj").unwrap();
        assert_eq!(result.unavailable.len(), 1);
        let texture = registry.find("materials/missing.png").unwrap().unwrap();
        assert!(registry
            .affected_by(texture)
            .unwrap()
            .contains(&result.source));
        let refreshed = registry.index_model(&dir.0, "model.obj").unwrap();
        assert_eq!(refreshed.source, result.source);
        assert!(super::super::import_model(&dir.0.join("model.obj")).is_err());
    }

    #[test]
    fn obj_cache_tracks_source_material_and_texture_changes() {
        use super::super::{import_obj_cached, CacheState};
        let dir = Temp::new();
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets");
        for name in ["courtyard.obj", "courtyard.mtl", "paving.png"] {
            std::fs::copy(examples.join(name), dir.0.join(name)).unwrap();
        }
        let path = dir.0.join("courtyard.obj");
        let cache = dir.0.join("cache");
        let initial = import_obj_cached(&path, &cache).unwrap();
        assert_eq!(initial.state, CacheState::Built);
        let hit = import_obj_cached(&path, &cache).unwrap();
        assert_eq!(hit.state, CacheState::Hit);
        assert_eq!(hit.asset, import_obj(&path).unwrap());
        let mtl = dir.0.join("courtyard.mtl");
        let data = std::fs::read_to_string(&mtl)
            .unwrap()
            .replace("Pr 0.75", "Pr 0.25");
        std::fs::write(&mtl, data).unwrap();
        let changed = import_obj_cached(&path, &cache).unwrap();
        assert_eq!(changed.state, CacheState::Built);
        assert_ne!(changed.asset.id, initial.asset.id);
        let mut source = std::fs::read_to_string(&path).unwrap();
        source.push_str("\n# source changed\n");
        std::fs::write(&path, source).unwrap();
        assert_eq!(
            import_obj_cached(&path, &cache).unwrap().state,
            CacheState::Built
        );
        std::fs::write(dir.0.join("paving.png"), b"invalid PNG").unwrap();
        assert!(import_obj_cached(&path, &cache).is_err());
    }

    #[test]
    fn smoothing_groups_share_normals_across_uv_seams_and_keep_hard_edges() {
        let dir = Temp::new();
        let header = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nvt 0 0\nvt 1 0\nvt 0 1\nvt 1 1\n";
        let smooth = format!("{header}s 1\nf 1/1 2/2 3/3\nf 1/4 4/3 2/2\n");
        let asset = import_obj(&dir.write(&smooth)).unwrap();
        let normals: Vec<_> = asset
            .mesh
            .vertices()
            .iter()
            .zip(asset.mesh.vertex_normals())
            .filter(|(p, _)| **p == [0., 0., 0.])
            .map(|(_, n)| *n)
            .collect();
        assert_eq!(normals.len(), 2);
        assert_eq!(normals[0], normals[1]);
        assert!((normals[0][1] - 0.70710677).abs() < 0.0001);
        assert!((normals[0][2] - 0.70710677).abs() < 0.0001);
        let hard = format!("{header}s 1\nf 1/1 2/2 3/3\ns 2\nf 1/4 4/3 2/2\n");
        let asset = import_obj(&dir.write(&hard)).unwrap();
        let normals: Vec<_> = asset
            .mesh
            .vertices()
            .iter()
            .zip(asset.mesh.vertex_normals())
            .filter(|(p, _)| **p == [0., 0., 0.])
            .map(|(_, n)| *n)
            .collect();
        assert_eq!(normals.len(), 2);
        assert!(normals.contains(&[0., 0., 1.]));
        assert!(normals.contains(&[0., 1., 0.]));
        assert!(import_obj(&dir.write(&format!("{header}s invalid\nf 1 2 3"))).is_err());
        let explicit = format!("{header}vn 1 0 0\ns 1\nf 1//1 2//1 3//1\n");
        let asset = import_obj(&dir.write(&explicit)).unwrap();
        assert!(asset
            .mesh
            .vertex_normals()
            .iter()
            .all(|n| *n == [1., 0., 0.]));
    }

    #[test]
    fn compatibility_reports_ignored_geometry_and_material_features() {
        let dir = Temp::new();
        let path = dir.write("mtllib model.mtl\nv 0 0 0 1 1 1\nl 1 2\nl 2 3\nvt 0 0 1\n");
        std::fs::write(
            dir.0.join("model.mtl"),
            "newmtl Test\nmap_Bump normal.png\nmap_Kd -s 2 2 2 color.png\n",
        )
        .unwrap();
        let notices = super::super::inspect_model_compatibility(&path).unwrap();
        assert_eq!(notices.len(), 5);
        assert!(notices.iter().any(|n| n.message.contains("map_Bump")));
        assert!(notices
            .iter()
            .any(|n| n.message.contains("texture options")));
        assert!(notices.iter().any(|n| n.location == "OBJ line 3"));
        let sample =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/courtyard.obj");
        assert!(inspect_obj_compatibility(&sample).unwrap().is_empty());
    }

    #[test]
    fn obj_surface_maps_survive_cache_and_scene_and_require_uvs() {
        use super::super::{import_obj_cached, CacheState};
        let dir = Temp::new();
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets");
        std::fs::copy(examples.join("paving.png"), dir.0.join("surface.png")).unwrap();
        std::fs::write(
            dir.0.join("model.mtl"),
            "newmtl Glow\nKe 0.2 0.4 0.8\nmap_Ke surface.png\nnorm surface.png\n",
        )
        .unwrap();
        let source = "mtllib model.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl Glow\nf 1/1 2/2 3/3\n";
        let path = dir.write(source);
        let cache = dir.0.join("cache");
        let built = import_obj_cached(&path, &cache).unwrap();
        assert_eq!(built.state, CacheState::Built);
        let mesh = &built.asset.mesh;
        assert_eq!(mesh.textures().len(), 1);
        assert_eq!(mesh.surface_textures()[1].emissive, Some(0));
        assert_eq!(mesh.normal_textures()[1].unwrap().texture, 0);
        let hit = import_obj_cached(&path, &cache).unwrap();
        assert_eq!(hit.state, CacheState::Hit);
        assert_eq!(hit.asset, built.asset);
        assert!(inspect_obj_dependencies(&path)
            .unwrap()
            .iter()
            .any(|d| d.uri == "surface.png"));
        let mut scene = gana_core::Scene::default();
        scene.add_asset(hit.asset).unwrap();
        assert_eq!(
            gana_core::scene_io::decode(&gana_core::scene_io::encode(&scene).unwrap()).unwrap(),
            scene
        );
        dir.write(&source.replace("f 1/1 2/2 3/3", "f 1 2 3"));
        assert!(import_obj(&path).is_err());
    }

    #[test]
    fn mixed_texture_formats_round_trip_and_invalidate_obj_cache() {
        use super::super::{import_obj_cached, import_terrain_texture, import_texture, CacheState};
        let dir = Temp::new();
        let mut tga = vec![0; 18];
        tga[2] = 2;
        tga[12] = 1;
        tga[14] = 1;
        tga[16] = 24;
        tga[17] = 0x20;
        tga.extend_from_slice(&[30, 20, 10]);
        let mut bmp = vec![0; 54];
        bmp[..2].copy_from_slice(b"BM");
        bmp[2..6].copy_from_slice(&58u32.to_le_bytes());
        bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        bmp[18..22].copy_from_slice(&1u32.to_le_bytes());
        bmp[22..26].copy_from_slice(&1u32.to_le_bytes());
        bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
        bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
        bmp.extend_from_slice(&[90, 80, 70, 0]);
        std::fs::write(dir.0.join("color.TGA"), &tga).unwrap();
        std::fs::write(dir.0.join("data.bmp"), &bmp).unwrap();
        assert_eq!(
            import_texture(&dir.0.join("color.TGA")).unwrap().pixels(),
            &[10, 20, 30, 255]
        );
        assert_eq!(
            import_terrain_texture(&dir.0.join("data.bmp"))
                .unwrap()
                .pixels(),
            &[70, 80, 90, 255]
        );
        assert!(import_texture(&dir.0.join("color.unknown")).is_err());
        std::fs::write(
            dir.0.join("model.mtl"),
            "newmtl Paint\nmap_Kd color.TGA\nmap_Ke color.TGA\nnorm data.bmp\nmap_Pr color.TGA\nmap_Pm data.bmp\n",
        ).unwrap();
        let path = dir.write("mtllib model.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl Paint\nf 1/1 2/2 3/3\n");
        let cache = dir.0.join("cache");
        let built = import_obj_cached(&path, &cache).unwrap();
        assert_eq!(built.state, CacheState::Built);
        let mesh = &built.asset.mesh;
        let packed = mesh.metallic_roughness_textures()[1].unwrap() as usize;
        assert_eq!(mesh.textures()[packed].pixels(), &[255, 10, 70, 255]);
        assert_eq!(
            import_obj_cached(&path, &cache).unwrap().state,
            CacheState::Hit
        );
        assert_eq!(inspect_obj_dependencies(&path).unwrap().len(), 3);
        let mut scene = gana_core::Scene::default();
        scene.add_asset(built.asset).unwrap();
        assert_eq!(
            gana_core::scene_io::decode(&gana_core::scene_io::encode(&scene).unwrap()).unwrap(),
            scene
        );
        tga[20] = 55;
        std::fs::write(dir.0.join("color.TGA"), tga).unwrap();
        assert_eq!(
            import_obj_cached(&path, &cache).unwrap().state,
            CacheState::Built
        );
    }

    #[test]
    fn obj_pbr_maps_pack_linear_channels_and_invalidate_cache() {
        use super::super::{import_obj_cached, CacheState};
        let dir = Temp::new();
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets");
        for name in [
            "obj-surface.obj",
            "obj-surface.mtl",
            "paving.png",
            "obj-normal.png",
            "obj-emission.png",
            "obj-roughness.png",
            "obj-metallic.png",
        ] {
            std::fs::copy(examples.join(name), dir.0.join(name)).unwrap();
        }
        let path = dir.0.join("obj-surface.obj");
        let cache = dir.0.join("cache");
        let first = import_obj_cached(&path, &cache).unwrap();
        let mesh = &first.asset.mesh;
        let id = mesh.metallic_roughness_textures()[1].unwrap() as usize;
        let pixels = mesh.textures()[id].pixels();
        assert_eq!(&pixels[..4], &[255, 45, 220, 255]);
        assert_eq!(&pixels[4..8], &[255, 190, 25, 255]);
        assert_eq!(mesh.materials()[1].metallic, 1.);
        assert_eq!(
            import_obj_cached(&path, &cache).unwrap().state,
            CacheState::Hit
        );
        std::fs::copy(
            dir.0.join("obj-metallic.png"),
            dir.0.join("obj-roughness.png"),
        )
        .unwrap();
        let changed = import_obj_cached(&path, &cache).unwrap();
        assert_eq!(changed.state, CacheState::Built);
        assert_ne!(changed.asset.id, first.asset.id);
        // A valid one-pixel grayscale PNG must not be silently resized.
        let small: &[u8] = &[
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
            8, 0, 0, 0, 0, 58, 126, 155, 85, 0, 0, 0, 10, 73, 68, 65, 84, 120, 156, 99, 168, 7, 0,
            0, 129, 0, 128, 211, 148, 83, 74, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
        ];
        std::fs::write(dir.0.join("obj-roughness.png"), small).unwrap();
        assert!(import_obj_cached(&path, &cache)
            .unwrap_err()
            .contains("matching dimensions"));
    }

    #[test]
    fn single_pbr_map_uses_neutral_other_channel_and_explicit_factor() {
        let dir = Temp::new();
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets");
        std::fs::copy(examples.join("obj-metallic.png"), dir.0.join("metal.png")).unwrap();
        std::fs::write(
            dir.0.join("model.mtl"),
            "newmtl A\nPm 0.4\nmap_Pm metal.png\nnewmtl B\nmap_Pm metal.png\n",
        )
        .unwrap();
        let path = dir.write("mtllib model.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl A\nf 1/1 2/2 3/3\n");
        let asset = import_obj(&path).unwrap();
        let mesh = &asset.mesh;
        let slots = mesh.metallic_roughness_textures();
        assert_eq!(slots[1], slots[2]);
        let id = slots[1].unwrap() as usize;
        assert_eq!(&mesh.textures()[id].pixels()[..4], &[255, 255, 220, 255]);
        assert_eq!(mesh.materials()[1].metallic, 0.4);
        assert_eq!(mesh.materials()[2].metallic, 1.);
        dir.write("mtllib model.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl A\nf 1 2 3\n");
        assert!(import_obj(&path).is_err());
    }
}
