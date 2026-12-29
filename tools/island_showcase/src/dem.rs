use std::{fs, path::Path};

/// Reads the uncompressed, single-band float32 GeoTIFF returned by USGS 3DEP.
/// Unsupported encodings fail explicitly so a rendered image cannot become terrain.
pub struct Dem {
    side: usize,
    values: Vec<f32>,
}

impl Dem {
    pub fn read(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let fail = || "Invalid or unsupported USGS GeoTIFF".to_string();
        let little = match bytes.get(..4) {
            Some([b'I', b'I', 42, 0]) => true,
            Some([b'M', b'M', 0, 42]) => false,
            _ => return Err(fail()),
        };
        let short = |p: usize| -> Option<u16> {
            let b: [u8; 2] = bytes.get(p..p.checked_add(2)?)?.try_into().ok()?;
            Some(if little {
                u16::from_le_bytes(b)
            } else {
                u16::from_be_bytes(b)
            })
        };
        let long = |p: usize| -> Option<u32> {
            let b: [u8; 4] = bytes.get(p..p.checked_add(4)?)?.try_into().ok()?;
            Some(if little {
                u32::from_le_bytes(b)
            } else {
                u32::from_be_bytes(b)
            })
        };
        let ifd = long(4).ok_or_else(fail)? as usize;
        let count = short(ifd).ok_or_else(fail)? as usize;
        if count > 4096 {
            return Err(fail());
        }
        let mut tags = std::collections::HashMap::new();
        for i in 0..count {
            let p = ifd + 2 + i * 12;
            let tag = short(p).ok_or_else(fail)?;
            let ty = short(p + 2).ok_or_else(fail)?;
            let n = long(p + 4).ok_or_else(fail)? as usize;
            let width = match ty {
                3 => 2usize,
                4 => 4,
                _ => continue,
            };
            let length = n.checked_mul(width).ok_or_else(fail)?;
            let start = if length <= 4 {
                p + 8
            } else {
                long(p + 8).ok_or_else(fail)? as usize
            };
            if n > 1_000_000 {
                return Err(fail());
            }
            let mut data = Vec::with_capacity(n);
            for j in 0..n {
                data.push(if ty == 3 {
                    short(start + j * 2).ok_or_else(fail)? as u32
                } else {
                    long(start + j * 4).ok_or_else(fail)?
                });
            }
            tags.insert(tag, data);
        }
        let single = |tag| tags.get(&tag).and_then(|v| v.first()).copied();
        let side = single(256).ok_or_else(fail)? as usize;
        if !(2..=4097).contains(&side)
            || single(257) != Some(side as u32)
            || single(258) != Some(32)
            || single(259) != Some(1)
            || single(277).unwrap_or(1) != 1
            || single(339) != Some(3)
        {
            return Err(fail());
        }
        let mut values = vec![f32::NAN; side * side];
        let mut write_pixel = |x: usize, y: usize, offset: usize| -> Result<(), String> {
            let bits = long(offset).ok_or_else(fail)?;
            let h = f32::from_bits(bits);
            if !h.is_finite() || !(-500.0..=9000.0).contains(&h) {
                return Err(fail());
            }
            values[y * side + x] = h;
            Ok(())
        };
        if let (Some(tw), Some(th), Some(offsets)) = (single(322), single(323), tags.get(&324)) {
            let (tw, th) = (tw as usize, th as usize);
            if tw == 0 || th == 0 || tw > 4096 || th > 4096 {
                return Err(fail());
            }
            let across = side.div_ceil(tw);
            if offsets.len() != across * side.div_ceil(th) {
                return Err(fail());
            }
            for (i, &offset) in offsets.iter().enumerate() {
                for dy in 0..th {
                    for dx in 0..tw {
                        let (x, y) = ((i % across) * tw + dx, (i / across) * th + dy);
                        if x < side && y < side {
                            write_pixel(x, y, offset as usize + (dy * tw + dx) * 4)?;
                        }
                    }
                }
            }
        } else {
            let offsets = tags.get(&273).ok_or_else(fail)?;
            let rows = single(278).ok_or_else(fail)? as usize;
            if rows == 0 || offsets.len() != side.div_ceil(rows) {
                return Err(fail());
            }
            for (i, &offset) in offsets.iter().enumerate() {
                for dy in 0..rows.min(side - i * rows) {
                    for x in 0..side {
                        write_pixel(x, i * rows + dy, offset as usize + (dy * side + x) * 4)?;
                    }
                }
            }
        }
        if values.iter().any(|v| !v.is_finite()) {
            return Err(fail());
        }
        Ok(Self { side, values })
    }

    pub fn side(&self) -> usize {
        self.side
    }

    /// North is the first raster row, matching positive scene Z toward the south.
    pub fn sample(&self, x: f32, z: f32, size: f32) -> f32 {
        let scale = (self.side - 1) as f32 / size;
        let x = (x * scale).clamp(0., (self.side - 1) as f32);
        let z = (z * scale).clamp(0., (self.side - 1) as f32);
        let (ix, iz) = (x as usize, z as usize);
        let (jx, jz) = ((ix + 1).min(self.side - 1), (iz + 1).min(self.side - 1));
        let value = |a, b| self.values[b * self.side + a];
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let h = lerp(
            lerp(value(ix, iz), value(jx, iz), x - ix as f32),
            lerp(value(ix, jz), value(jx, jz), x - ix as f32),
            z - iz as f32,
        );
        // USGS reports sea level as zero. Lower the submerged surface to avoid z fighting.
        h - 4. * (1. - super::smoothstep(0., 4., h))
    }
}
