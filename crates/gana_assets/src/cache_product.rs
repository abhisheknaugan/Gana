use super::digest;
use gana_core::{
    Material, Mesh, MeshAsset, NormalTexture, Texture, MAX_TEXTURE_BYTES, MAX_TRIANGLES,
    MAX_VERTICES,
};

const MAGIC: &[u8; 8] = b"GANAIC05";
pub(super) const MAX_PRODUCT: usize = 64 * 1024 * 1024;

fn word(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn count(out: &mut Vec<u8>, n: usize) {
    word(out, n as u32);
}
fn floats<const N: usize>(out: &mut Vec<u8>, values: &[f32; N]) {
    for v in values {
        word(out, v.to_bits());
    }
}

pub(super) fn encode(asset: &MeshAsset, key: &str) -> Result<Vec<u8>, String> {
    let mesh = &asset.mesh;
    let mut data = Vec::new();
    data.extend_from_slice(&asset.id.to_le_bytes());
    count(&mut data, mesh.vertices().len());
    for v in mesh.vertices() {
        floats(&mut data, v);
    }
    count(&mut data, mesh.triangles().len());
    for t in mesh.triangles() {
        for &i in t {
            word(&mut data, i);
        }
    }
    count(&mut data, mesh.materials().len());
    for m in mesh.materials() {
        floats(&mut data, &m.all_factors());
    }
    count(&mut data, mesh.triangle_materials().len());
    for &v in mesh.triangle_materials() {
        word(&mut data, v);
    }
    count(&mut data, mesh.textures().len());
    for t in mesh.textures() {
        word(&mut data, t.width());
        word(&mut data, t.height());
        count(&mut data, t.pixels().len());
        data.extend_from_slice(t.pixels());
    }
    count(&mut data, mesh.texcoords().len());
    for v in mesh.texcoords() {
        floats(&mut data, v);
    }
    count(&mut data, mesh.material_textures().len());
    for v in mesh.material_textures() {
        word(&mut data, v.unwrap_or(u32::MAX));
    }
    count(&mut data, mesh.normal_textures().len());
    for v in mesh.normal_textures() {
        word(&mut data, v.map_or(u32::MAX, |n| n.texture));
        word(&mut data, v.map_or(1., |n| n.scale).to_bits());
    }
    count(&mut data, mesh.vertex_normals().len());
    for v in mesh.vertex_normals() {
        floats(&mut data, v);
    }
    count(&mut data, mesh.metallic_roughness_textures().len());
    for v in mesh.metallic_roughness_textures() {
        word(&mut data, v.unwrap_or(u32::MAX));
    }
    if data.len() + 88 > MAX_PRODUCT || key.len() != 64 {
        return Err("Invalid or oversized cache product".into());
    }
    let mut out = Vec::with_capacity(88 + data.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(key.as_bytes());
    out.extend_from_slice(&digest::fingerprint(&data));
    out.extend_from_slice(&data);
    Ok(out)
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn word(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn count(&mut self, max: usize) -> Option<usize> {
        let n = self.word()? as usize;
        (n <= max).then_some(n)
    }
    fn floats<const N: usize>(&mut self) -> Option<[f32; N]> {
        let mut values = [0.; N];
        for v in &mut values {
            *v = f32::from_bits(self.word()?);
        }
        Some(values)
    }
}

pub(super) fn decode(bytes: &[u8], key: &str, name: &str) -> Option<MeshAsset> {
    let mut r = Reader(bytes);
    if r.take(8)? != MAGIC || r.take(64)? != key.as_bytes() {
        return None;
    }
    let checksum = r.take(16)?;
    if checksum != digest::fingerprint(r.0) {
        return None;
    }
    let id = u64::from_le_bytes(r.take(8)?.try_into().ok()?);
    let n = r.count(MAX_VERTICES)?;
    let vertices = (0..n).map(|_| r.floats()).collect::<Option<Vec<_>>>()?;
    let n = r.count(MAX_TRIANGLES)?;
    let triangles = (0..n)
        .map(|_| Some([r.word()?, r.word()?, r.word()?]))
        .collect::<Option<Vec<_>>>()?;
    let n = r.count(4096)?;
    let materials = (0..n)
        .map(|_| Material::from_all_factors(r.floats()?).ok())
        .collect::<Option<Vec<_>>>()?;
    let n = r.count(MAX_TRIANGLES)?;
    let slots = (0..n).map(|_| r.word()).collect::<Option<Vec<_>>>()?;
    let mut mesh = Mesh::new(vertices, triangles).ok()?;
    if !materials.is_empty() {
        mesh = mesh.with_materials(materials, slots).ok()?;
    } else if !slots.is_empty() {
        return None;
    }
    let n = r.count(4096)?;
    let mut textures = Vec::with_capacity(n);
    let mut total = 0usize;
    for _ in 0..n {
        let width = r.word()?;
        let height = r.word()?;
        let len = r.count(MAX_TEXTURE_BYTES)?;
        total = total.checked_add(len)?;
        if total > MAX_TEXTURE_BYTES {
            return None;
        }
        textures.push(Texture::new(width, height, r.take(len)?.to_vec()).ok()?);
    }
    let n = r.count(MAX_VERTICES)?;
    let uv = (0..n).map(|_| r.floats()).collect::<Option<Vec<_>>>()?;
    let n = r.count(4096)?;
    let slots = (0..n)
        .map(|_| {
            Some(match r.word()? {
                u32::MAX => None,
                v => Some(v),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let n = r.count(4096)?;
    let mut normals = Vec::with_capacity(n);
    for _ in 0..n {
        let texture = r.word()?;
        let scale = f32::from_bits(r.word()?);
        normals.push((texture != u32::MAX).then_some(NormalTexture { texture, scale }));
    }
    let n = r.count(MAX_VERTICES)?;
    let vertex_normals = (0..n).map(|_| r.floats()).collect::<Option<Vec<_>>>()?;
    let n = r.count(4096)?;
    let metallic_roughness = (0..n)
        .map(|_| {
            Some(match r.word()? {
                u32::MAX => None,
                v => Some(v),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    if !r.0.is_empty() {
        return None;
    }
    if !textures.is_empty() {
        mesh = mesh.with_textures(uv, textures, slots).ok()?;
        if !normals.is_empty() {
            mesh = mesh.with_normal_textures(normals).ok()?;
        }
        if !metallic_roughness.is_empty() {
            mesh = mesh
                .with_metallic_roughness_textures(metallic_roughness)
                .ok()?;
        }
    } else if !uv.is_empty()
        || !slots.is_empty()
        || !normals.is_empty()
        || !metallic_roughness.is_empty()
    {
        return None;
    }
    if !vertex_normals.is_empty() {
        mesh = mesh.with_vertex_normals(vertex_normals).ok()?;
    }
    let asset = MeshAsset::new(name.to_owned(), mesh).ok()?;
    (asset.id == id).then_some(asset)
}
