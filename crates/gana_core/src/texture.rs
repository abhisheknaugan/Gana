use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TextureUsage {
    Color,
    Data,
    Normal,
}

/// A decoded, tightly packed RGBA8 image. Rows start at the top.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Texture {
    width: u32,
    height: u32,
    pixels: Arc<[u8]>,
    id: u64,
}

pub const MAX_TEXTURE_SIDE: u32 = 1024;
pub const MAX_TEXTURE_BYTES: usize = 8 * 1024 * 1024;

impl Texture {
    pub(crate) fn account_heap(&self, heap: &mut crate::memory::HeapEstimate) {
        heap.shared(self.pixels.as_ptr() as usize, self.pixels.len());
    }

    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, String> {
        if width == 0
            || height == 0
            || width > MAX_TEXTURE_SIDE
            || height > MAX_TEXTURE_SIDE
            || pixels.len() != width as usize * height as usize * 4
        {
            return Err("Invalid texture dimensions or pixel data".into());
        }
        Ok(Self {
            width,
            height,
            id: Self::hash(width, height, &pixels),
            pixels: pixels.into(),
        })
    }
    fn hash(width: u32, height: u32, pixels: &[u8]) -> u64 {
        let mut hash = 0xcbf29ce484222325u64;
        for byte in width
            .to_le_bytes()
            .iter()
            .chain(&height.to_le_bytes())
            .chain(pixels)
        {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
        hash
    }
    pub fn content_id(&self) -> u64 {
        self.id
    }
    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Build a complete mip chain. Color is averaged in linear light.
    pub fn mipmaps(&self, usage: TextureUsage) -> Vec<Self> {
        let mut levels = vec![self.clone()];
        while levels.last().unwrap().width > 1 || levels.last().unwrap().height > 1 {
            levels.push(levels.last().unwrap().next_mip(usage));
        }
        levels
    }

    /// Return one mip without retaining the rest of the chain.
    pub fn mip_level(&self, usage: TextureUsage, level: u8) -> Option<Self> {
        let root = self.width.max(self.height).ilog2() as u8;
        if level > root {
            return None;
        }
        let mut image = self.clone();
        for _ in 0..level {
            image = image.next_mip(usage);
        }
        Some(image)
    }

    fn next_mip(&self, usage: TextureUsage) -> Self {
        fn linear(v: f32) -> f32 {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        fn srgb(v: f32) -> f32 {
            if v <= 0.0031308 {
                v * 12.92
            } else {
                1.055 * v.powf(1. / 2.4) - 0.055
            }
        }
        let linear_values: [f32; 256] = std::array::from_fn(|i| linear(i as f32 / 255.));
        let (sw, sh) = (self.width as usize, self.height as usize);
        let (w, h) = ((sw / 2).max(1), (sh / 2).max(1));
        let mut pixels = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let (x0, x1) = (
                    x as f32 * sw as f32 / w as f32,
                    (x + 1) as f32 * sw as f32 / w as f32,
                );
                let (y0, y1) = (
                    y as f32 * sh as f32 / h as f32,
                    (y + 1) as f32 * sh as f32 / h as f32,
                );
                let mut sum = [0.; 4];
                let mut weight = 0.;
                for sy in y0.floor() as usize..(y1.ceil() as usize).min(sh) {
                    for sx in x0.floor() as usize..(x1.ceil() as usize).min(sw) {
                        let area = (x1.min((sx + 1) as f32) - x0.max(sx as f32))
                            * (y1.min((sy + 1) as f32) - y0.max(sy as f32));
                        let p = &self.pixels[(sy * sw + sx) * 4..][..4];
                        for channel in 0..4 {
                            let mut value = f32::from(p[channel]) / 255.;
                            if channel < 3 {
                                value = match usage {
                                    TextureUsage::Color => linear_values[p[channel] as usize],
                                    TextureUsage::Data => value,
                                    TextureUsage::Normal => value * 2. - 1.,
                                };
                            }
                            sum[channel] += value * area;
                        }
                        weight += area;
                    }
                }
                let mut value = sum.map(|v| v / weight);
                if usage == TextureUsage::Normal {
                    let length = (value[0].powi(2) + value[1].powi(2) + value[2].powi(2)).sqrt();
                    let normal = if length > 1e-6 {
                        [value[0] / length, value[1] / length, value[2] / length]
                    } else {
                        [0., 0., 1.]
                    };
                    for i in 0..3 {
                        value[i] = normal[i] * 0.5 + 0.5;
                    }
                } else if usage == TextureUsage::Color {
                    for channel in &mut value[..3] {
                        *channel = srgb(*channel);
                    }
                }
                pixels.extend(value.map(|v| (v.clamp(0., 1.) * 255.).round() as u8));
            }
        }
        Self::new(w as u32, h as u32, pixels).expect("valid mip dimensions")
    }
}

/// A source of validated texture mip levels. Implementations may read from disk.
/// Calls can fail, so consumers must retain their existing fallback on error.
pub trait TextureMipSource: Send + Sync {
    fn content_id(&self) -> u64;
    fn dimensions(&self) -> (u32, u32);
    fn read_mip(&self, usage: TextureUsage, level: u8) -> Result<Texture, String>;

    /// Return None while an asynchronous read is in progress.
    fn try_read_mip(&self, usage: TextureUsage, level: u8) -> Result<Option<Texture>, String> {
        self.read_mip(usage, level).map(Some)
    }
}

impl TextureMipSource for Texture {
    fn content_id(&self) -> u64 {
        Texture::content_id(self)
    }

    fn dimensions(&self) -> (u32, u32) {
        (self.width(), self.height())
    }

    fn read_mip(&self, usage: TextureUsage, level: u8) -> Result<Texture, String> {
        self.mip_level(usage, level)
            .ok_or_else(|| "Invalid mip level".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn individual_mips_match_chains_for_all_usages() {
        let image = Texture::new(5, 3, (0..60).map(|i| (i * 13) as u8).collect()).unwrap();
        for usage in [
            TextureUsage::Color,
            TextureUsage::Data,
            TextureUsage::Normal,
        ] {
            let chain = image.mipmaps(usage);
            for (level, expected) in chain.iter().enumerate() {
                assert_eq!(image.mip_level(usage, level as u8).as_ref(), Some(expected));
            }
            assert!(image.mip_level(usage, chain.len() as u8).is_none());
        }
    }

    #[test]
    fn mipmaps_average_color_in_linear_light_and_include_odd_edges() {
        let texture =
            Texture::new(3, 1, vec![0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255]).unwrap();
        let color = texture.mipmaps(TextureUsage::Color);
        let data = texture.mipmaps(TextureUsage::Data);
        assert_eq!(color.len(), 2);
        assert_eq!((color[1].width(), color[1].height()), (1, 1));
        assert_eq!(data[1].pixels(), &[85, 85, 85, 255]);
        assert!(color[1].pixels()[0] > 150);
    }

    #[test]
    fn normal_mips_renormalize_and_handle_opposing_vectors() {
        let texture = Texture::new(2, 1, vec![255, 128, 128, 255, 0, 127, 127, 255]).unwrap();
        let levels = texture.mipmaps(TextureUsage::Normal);
        assert_eq!(levels[1].pixels(), &[128, 128, 255, 255]);
    }
}
