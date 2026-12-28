use crate::{
    Material, Mesh, MeshAsset, NormalTexture, OcclusionTexture, SurfaceTextures, Texture,
    MAX_TEXTURE_BYTES, MAX_TEXTURE_SIDE,
};
use std::fmt::Write;

pub fn write_material(out: &mut String, material: Material) -> Result<(), String> {
    for value in material.factors() {
        write!(out, " {:08x}", value.to_bits()).map_err(|e| e.to_string())?;
    }
    write_emissive(out, material)?;
    Ok(())
}
fn write_emissive(out: &mut String, material: Material) -> Result<(), String> {
    if material.emissive != [0.; 3] {
        write!(
            out,
            " e {:08x} {:08x} {:08x}",
            material.emissive[0].to_bits(),
            material.emissive[1].to_bits(),
            material.emissive[2].to_bits()
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}
pub fn read_material(parts: &[&str]) -> Result<Material, String> {
    if parts.len() != 6 && (parts.len() != 10 || parts[6] != "e") {
        return Err("Invalid material data".into());
    }
    let mut factors = [0.; 6];
    for (value, part) in factors.iter_mut().zip(parts.iter()) {
        *value =
            f32::from_bits(u32::from_str_radix(part, 16).map_err(|_| "Invalid material data")?);
    }
    let mut material = Material::from_factors(factors)?;
    if parts.len() == 10 {
        for (value, part) in material.emissive.iter_mut().zip(&parts[7..]) {
            *value =
                f32::from_bits(u32::from_str_radix(part, 16).map_err(|_| "Invalid material data")?);
        }
        material.validate()?;
    }
    Ok(material)
}
pub fn encode(asset: &MeshAsset, out: &mut String) -> Result<(), String> {
    encode_with_texture_bytes(asset, out).map(|_| ())
}

/// Encode a mesh and return the exact bytes contributed by texture records.
pub(crate) fn encode_with_texture_bytes(
    asset: &MeshAsset,
    out: &mut String,
) -> Result<usize, String> {
    write!(out, "mesh {} ", asset.id).map_err(|e| e.to_string())?;
    for b in asset.name.as_bytes() {
        write!(out, "{b:02x}").map_err(|e| e.to_string())?;
    }
    writeln!(
        out,
        " {} {} {} {} {}",
        asset.mesh.vertices().len(),
        asset.mesh.triangles().len(),
        asset.mesh.materials().len(),
        asset.mesh.textures().len(),
        u8::from(!asset.mesh.vertex_normals().is_empty())
    )
    .map_err(|e| e.to_string())?;
    for (i, &material) in asset.mesh.materials().iter().enumerate() {
        out.push('m');
        write_material(
            out,
            Material {
                emissive: [0.; 3],
                ..material
            },
        )?;
        if !asset.mesh.textures().is_empty() {
            write!(
                out,
                " {}",
                asset.mesh.material_textures()[i].map_or(-1, i64::from)
            )
            .map_err(|e| e.to_string())?;
            let normal = asset.mesh.normal_textures().get(i).copied().flatten();
            write!(
                out,
                " {} {:08x}",
                normal.map_or(-1, |n| i64::from(n.texture)),
                normal.map_or(1.0, |n| n.scale).to_bits()
            )
            .map_err(|e| e.to_string())?;
            write!(
                out,
                " {}",
                asset
                    .mesh
                    .metallic_roughness_textures()
                    .get(i)
                    .copied()
                    .flatten()
                    .map_or(-1, i64::from)
            )
            .map_err(|e| e.to_string())?;
        }
        if let Some(surface) = asset.mesh.surface_textures().get(i) {
            write!(
                out,
                " s {} {} {:08x}",
                surface.emissive.map_or(-1, i64::from),
                surface.occlusion.map_or(-1, |o| i64::from(o.texture)),
                surface.occlusion.map_or(1., |o| o.strength).to_bits()
            )
            .map_err(|e| e.to_string())?;
        }
        write_emissive(out, material)?;
        out.push('\n');
    }
    let texture_start = out.len();
    for texture in asset.mesh.textures() {
        write!(out, "x {} {} ", texture.width(), texture.height()).map_err(|e| e.to_string())?;
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for &b in texture.pixels() {
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 15) as usize] as char);
        }
        out.push('\n');
    }
    let texture_bytes = out.len() - texture_start;
    for (i, v) in asset.mesh.vertices().iter().enumerate() {
        write!(
            out,
            "v {:08x} {:08x} {:08x}",
            v[0].to_bits(),
            v[1].to_bits(),
            v[2].to_bits()
        )
        .map_err(|e| e.to_string())?;
        if let Some(uv) = asset.mesh.texcoords().get(i) {
            write!(out, " {:08x} {:08x}", uv[0].to_bits(), uv[1].to_bits())
                .map_err(|e| e.to_string())?;
        }
        if let Some(normal) = asset.mesh.vertex_normals().get(i) {
            write!(
                out,
                " {:08x} {:08x} {:08x}",
                normal[0].to_bits(),
                normal[1].to_bits(),
                normal[2].to_bits()
            )
            .map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    for (i, t) in asset.mesh.triangles().iter().enumerate() {
        write!(out, "t {} {} {}", t[0], t[1], t[2]).map_err(|e| e.to_string())?;
        if let Some(slot) = asset.mesh.triangle_materials().get(i) {
            write!(out, " {slot}").map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    Ok(texture_bytes)
}

pub fn decode<'a>(
    header: &str,
    lines: &mut impl Iterator<Item = &'a str>,
    version: u32,
) -> Result<MeshAsset, String> {
    let has_materials = version >= 4;
    let has_textures = version >= 5;
    let has_normals = version >= 6;
    let has_vertex_normals = version >= 7;
    let has_metallic_roughness = version >= 11;
    let has_surface_textures = version >= 30;
    let invalid = || "Invalid mesh data".to_string();
    let fields: Vec<_> = header.split_whitespace().collect();
    if fields.len()
        != if has_vertex_normals {
            8
        } else if has_textures {
            7
        } else if has_materials {
            6
        } else {
            5
        }
        || fields[0] != "mesh"
    {
        return Err(invalid());
    }
    let id = fields[1].parse::<u64>().map_err(|_| invalid())?;
    let hex = fields[2].as_bytes();
    if hex.len() % 2 != 0 || hex.len() > 2048 || !hex.is_ascii() {
        return Err(invalid());
    }
    let name = hex
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| {
            u8::from_str_radix(std::str::from_utf8(b).map_err(|_| invalid())?, 16)
                .map_err(|_| invalid())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let name = String::from_utf8(name).map_err(|_| invalid())?;
    let nv = fields[3].parse::<usize>().map_err(|_| invalid())?;
    let nt = fields[4].parse::<usize>().map_err(|_| invalid())?;
    if nv == 0 || nt == 0 || u32::try_from(nv).is_err() {
        return Err(invalid());
    }
    let nm = if has_materials {
        fields[5].parse::<usize>().map_err(|_| invalid())?
    } else {
        0
    };
    if nm > 4096 {
        return Err(invalid());
    }
    let nx = if has_textures {
        fields[6].parse::<usize>().map_err(|_| invalid())?
    } else {
        0
    };
    if nx > 4096 || (nx > 0 && nm == 0) {
        return Err(invalid());
    }
    let has_vertex_data = if has_vertex_normals {
        match fields[7] {
            "0" => false,
            "1" => true,
            _ => return Err(invalid()),
        }
    } else {
        false
    };
    let mut materials = Vec::with_capacity(nm);
    let mut material_textures = Vec::with_capacity(nm);
    let mut normal_textures = Vec::with_capacity(nm);
    let mut metallic_roughness = Vec::with_capacity(nm);
    let mut surfaces = Vec::with_capacity(nm);
    for _ in 0..nm {
        let mut parts: Vec<_> = lines
            .next()
            .ok_or_else(invalid)?
            .split_whitespace()
            .collect();
        if parts.first() != Some(&"m") {
            return Err(invalid());
        }
        let emission = if parts.len() >= 5 && parts[parts.len() - 4] == "e" {
            Some(parts.split_off(parts.len() - 4))
        } else {
            None
        };
        if has_surface_textures && parts.len() >= 5 && parts[parts.len() - 4] == "s" {
            let data = parts.split_off(parts.len() - 4);
            let index = |s: &str| -> Result<Option<u32>, String> {
                let n = s.parse::<i64>().map_err(|_| invalid())?;
                if n == -1 {
                    Ok(None)
                } else if n >= 0 && n < nx as i64 {
                    Ok(Some(n as u32))
                } else {
                    Err(invalid())
                }
            };
            let strength = f32::from_bits(u32::from_str_radix(data[3], 16).map_err(|_| invalid())?);
            if !strength.is_finite() || !(0.0..=1.0).contains(&strength) {
                return Err(invalid());
            }
            surfaces.push(SurfaceTextures {
                emissive: index(data[1])?,
                occlusion: index(data[2])?.map(|texture| OcclusionTexture { texture, strength }),
            });
        } else {
            surfaces.push(SurfaceTextures::default());
        }
        let material_index = materials.len();
        if nx > 0 {
            if parts.len()
                != if has_metallic_roughness {
                    11
                } else if has_normals {
                    10
                } else {
                    8
                }
            {
                return Err(invalid());
            }
            materials.push(read_material(&parts[1..7])?);
            let slot = parts[7].parse::<i64>().map_err(|_| invalid())?;
            material_textures.push(if slot == -1 {
                None
            } else if slot >= 0 && slot < nx as i64 {
                Some(slot as u32)
            } else {
                return Err(invalid());
            });
            if has_normals {
                let slot = parts[8].parse::<i64>().map_err(|_| invalid())?;
                let scale =
                    f32::from_bits(u32::from_str_radix(parts[9], 16).map_err(|_| invalid())?);
                normal_textures.push(if slot == -1 {
                    None
                } else if slot >= 0 && slot < nx as i64 {
                    Some(NormalTexture {
                        texture: slot as u32,
                        scale,
                    })
                } else {
                    return Err(invalid());
                });
            }
            if has_metallic_roughness {
                let slot = parts[10].parse::<i64>().map_err(|_| invalid())?;
                metallic_roughness.push(if slot == -1 {
                    None
                } else if slot >= 0 && slot < nx as i64 {
                    Some(slot as u32)
                } else {
                    return Err(invalid());
                });
            }
        } else {
            materials.push(read_material(&parts[1..])?);
        }
        if let Some(emission) = emission {
            let mut factors = parts[1..7].to_vec();
            factors.extend(emission);
            materials[material_index] = read_material(&factors)?;
        }
    }
    let mut textures = Vec::with_capacity(nx);
    let mut texture_bytes = 0usize;
    for _ in 0..nx {
        let parts: Vec<_> = lines
            .next()
            .ok_or_else(invalid)?
            .split_whitespace()
            .collect();
        if parts.len() != 4 || parts[0] != "x" {
            return Err(invalid());
        }
        let w = parts[1].parse::<u32>().map_err(|_| invalid())?;
        let h = parts[2].parse::<u32>().map_err(|_| invalid())?;
        if w == 0 || h == 0 || w > MAX_TEXTURE_SIDE || h > MAX_TEXTURE_SIDE {
            return Err(invalid());
        }
        let size = w as usize * h as usize * 4;
        texture_bytes = texture_bytes.checked_add(size).ok_or_else(invalid)?;
        if texture_bytes > MAX_TEXTURE_BYTES || parts[3].len() != size * 2 || !parts[3].is_ascii() {
            return Err(invalid());
        }
        let pixels = parts[3]
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| {
                u8::from_str_radix(std::str::from_utf8(b).map_err(|_| invalid())?, 16)
                    .map_err(|_| invalid())
            })
            .collect::<Result<Vec<_>, _>>()?;
        textures.push(Texture::new(w, h, pixels)?);
    }
    let mut vertices = Vec::new();
    vertices.try_reserve_exact(nv).map_err(|_| invalid())?;
    let mut texcoords = Vec::new();
    let mut vertex_normals = Vec::new();
    let mut triangles = Vec::new();
    triangles.try_reserve_exact(nt).map_err(|_| invalid())?;
    let mut slots = Vec::new();
    if nm > 0 {
        slots.try_reserve_exact(nt).map_err(|_| invalid())?;
    }
    for _ in 0..nv {
        let parts: Vec<_> = lines
            .next()
            .ok_or_else(invalid)?
            .split_whitespace()
            .collect();
        let uv_end = if nx > 0 { 6 } else { 4 };
        if parts.len() != uv_end + if has_vertex_data { 3 } else { 0 } || parts[0] != "v" {
            return Err(invalid());
        }
        let mut v = [0.; 3];
        for (out, part) in v.iter_mut().zip(&parts[1..4]) {
            *out = f32::from_bits(u32::from_str_radix(part, 16).map_err(|_| invalid())?);
        }
        vertices.push(v);
        if nx > 0 {
            let mut uv = [0.; 2];
            for (out, part) in uv.iter_mut().zip(&parts[4..6]) {
                *out = f32::from_bits(u32::from_str_radix(part, 16).map_err(|_| invalid())?);
            }
            texcoords.push(uv);
        }
        if has_vertex_data {
            let mut normal = [0.; 3];
            for (out, part) in normal.iter_mut().zip(&parts[uv_end..uv_end + 3]) {
                *out = f32::from_bits(u32::from_str_radix(part, 16).map_err(|_| invalid())?);
            }
            vertex_normals.push(normal);
        }
    }
    for _ in 0..nt {
        let parts: Vec<_> = lines
            .next()
            .ok_or_else(invalid)?
            .split_whitespace()
            .collect();
        if parts.len() != if nm > 0 { 5 } else { 4 } || parts[0] != "t" {
            return Err(invalid());
        }
        let mut t = [0; 3];
        for (out, part) in t.iter_mut().zip(&parts[1..4]) {
            *out = part.parse().map_err(|_| invalid())?;
        }
        triangles.push(t);
        if nm > 0 {
            slots.push(parts[4].parse().map_err(|_| invalid())?);
        }
    }
    let mut mesh = Mesh::new(vertices, triangles)?;
    if nm > 0 {
        mesh = mesh.with_materials(materials, slots)?;
    }
    if nx > 0 {
        mesh = mesh.with_textures(texcoords, textures, material_textures)?;
        if has_normals {
            mesh = mesh.with_normal_textures(normal_textures)?;
        }
        if has_metallic_roughness {
            mesh = mesh.with_metallic_roughness_textures(metallic_roughness)?;
        }
        if has_surface_textures {
            mesh = mesh.with_surface_textures(surfaces)?;
        }
    }
    if has_vertex_data {
        mesh = mesh.with_vertex_normals(vertex_normals)?;
    }
    let asset = MeshAsset::new(name, mesh)?;
    if asset.id != id {
        return Err("Mesh content ID does not match".into());
    }
    Ok(asset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "large mesh serialization stress test"]
    fn mesh_round_trip_exceeds_legacy_section_targets() {
        let vertices = vec![[0.; 3]; crate::MAX_VERTICES + 1];
        let triangles = vec![[0, 1, 2]; crate::MAX_TRIANGLES + 1];
        let asset =
            MeshAsset::new("large".into(), Mesh::new(vertices, triangles).unwrap()).unwrap();
        let mut text = String::new();
        encode(&asset, &mut text).unwrap();
        let mut lines = text.lines();
        let header = lines.next().unwrap();
        let decoded = decode(header, &mut lines, 60).unwrap();
        assert_eq!(decoded, asset);
        assert!(lines.next().is_none());
    }
}
