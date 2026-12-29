//! Geographic sampling for the sourced showcase. TIFF decoding lives in gana_assets.
use std::path::Path;

pub struct Dem {
    raster: gana_assets::ElevationRaster,
    side: usize,
}

impl Dem {
    pub fn read(path: &Path) -> Result<Self, String> {
        let raster = gana_assets::ElevationRaster::open(path)?;
        let (side, depth) = raster.dimensions();
        if side != depth {
            return Err("Showcase requires a square elevation raster".into());
        }
        Ok(Self { raster, side })
    }

    pub fn side(&self) -> usize {
        self.side
    }

    pub fn sample(&self, x: f32, z: f32, size: f32) -> f32 {
        let scale = (self.side - 1) as f32 / size;
        let x = (x * scale).clamp(0., (self.side - 1) as f32);
        let z = (z * scale).clamp(0., (self.side - 1) as f32);
        let (ix, iz) = (x as usize, z as usize);
        let (jx, jz) = ((ix + 1).min(self.side - 1), (iz + 1).min(self.side - 1));
        let value = |a, b| self.raster.samples()[b * self.side + a];
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let h = lerp(
            lerp(value(ix, iz), value(jx, iz), x - ix as f32),
            lerp(value(ix, jz), value(jx, jz), x - ix as f32),
            z - iz as f32,
        );
        // Lower sea-level samples below the separate ocean surface.
        h - 4. * (1. - super::smoothstep(0., 4., h))
    }
}
