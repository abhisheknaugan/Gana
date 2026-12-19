use crate::{
    mesh::{MAX_TRIANGLES, MAX_VERTICES},
    Mesh, MeshAsset,
};
use std::fmt::Write;

pub fn encode(asset: &MeshAsset, out: &mut String) -> Result<(), String> {
    write!(out, "mesh {} ", asset.id).map_err(|e| e.to_string())?;
    for b in asset.name.as_bytes() {
        write!(out, "{b:02x}").map_err(|e| e.to_string())?;
    }
    writeln!(
        out,
        " {} {}",
        asset.mesh.vertices().len(),
        asset.mesh.triangles().len()
    )
    .map_err(|e| e.to_string())?;
    for v in asset.mesh.vertices() {
        writeln!(
            out,
            "v {:08x} {:08x} {:08x}",
            v[0].to_bits(),
            v[1].to_bits(),
            v[2].to_bits()
        )
        .map_err(|e| e.to_string())?;
    }
    for t in asset.mesh.triangles() {
        writeln!(out, "t {} {} {}", t[0], t[1], t[2]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn decode<'a>(
    header: &str,
    lines: &mut impl Iterator<Item = &'a str>,
) -> Result<MeshAsset, String> {
    let invalid = || "Invalid mesh data".to_string();
    let fields: Vec<_> = header.split_whitespace().collect();
    if fields.len() != 5 || fields[0] != "mesh" {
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
    if nv == 0 || nt == 0 || nv > MAX_VERTICES || nt > MAX_TRIANGLES {
        return Err(invalid());
    }
    let mut vertices = Vec::with_capacity(nv);
    let mut triangles = Vec::with_capacity(nt);
    for _ in 0..nv {
        let parts: Vec<_> = lines
            .next()
            .ok_or_else(invalid)?
            .split_whitespace()
            .collect();
        if parts.len() != 4 || parts[0] != "v" {
            return Err(invalid());
        }
        let mut v = [0.; 3];
        for (out, part) in v.iter_mut().zip(&parts[1..]) {
            *out = f32::from_bits(u32::from_str_radix(part, 16).map_err(|_| invalid())?);
        }
        vertices.push(v);
    }
    for _ in 0..nt {
        let parts: Vec<_> = lines
            .next()
            .ok_or_else(invalid)?
            .split_whitespace()
            .collect();
        if parts.len() != 4 || parts[0] != "t" {
            return Err(invalid());
        }
        let mut t = [0; 3];
        for (out, part) in t.iter_mut().zip(&parts[1..]) {
            *out = part.parse().map_err(|_| invalid())?;
        }
        triangles.push(t);
    }
    let asset = MeshAsset::new(name, Mesh::new(vertices, triangles)?)?;
    if asset.id != id {
        return Err("Mesh content ID does not match".into());
    }
    Ok(asset)
}
