use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TextureUsage {
    Color,
    Data,
    Normal,
}

/// A page source for a virtual texture. Pages are square and edge texels are
/// padded to the page size. Coordinates are page indices at the requested mip.
pub trait VirtualTextureSource: Send + Sync {
    fn dimensions(&self) -> (u32, u32, u32);
    fn usage(&self) -> TextureUsage;
    fn read_page(&self, mip: u8, x: u32, y: u32) -> Result<Texture, String>;
}

/// A decoded, tightly packed RGBA8 image. Rows start at the top.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Texture {
    width: u32,
    height: u32,
    pixels: Arc<Vec<u8>>,
    id: u64,
}

/// Default tile and preview size used by partitioned texture workflows.
pub const MAX_TEXTURE_SIDE: u32 = 1024;
/// Legacy budget for callers that explicitly choose bounded texture storage.
pub const MAX_TEXTURE_BYTES: usize = 8 * 1024 * 1024;

struct TextureHash(u64);

impl TextureHash {
    fn new(width: u32, height: u32) -> Self {
        let mut hash = Self(0xcbf29ce484222325);
        hash.update(&width.to_le_bytes());
        hash.update(&height.to_le_bytes());
        hash
    }

    fn update(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
    }
}

/// Internal append-only texture construction for budgeted producers.
pub(crate) struct TextureBuilder {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    hash: TextureHash,
}

impl TextureBuilder {
    pub(crate) fn new(width: u32, height: u32) -> Result<Self, String> {
        if !Texture::valid_dimensions(width, height) {
            return Err("Invalid texture dimensions or pixel data".into());
        }
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(width as usize * height as usize * 4)
            .map_err(|_| "Insufficient memory for texture")?;
        Ok(Self {
            width,
            height,
            pixels,
            hash: TextureHash::new(width, height),
        })
    }

    /// The writer must only append to the buffer and leave existing bytes intact.
    pub(crate) fn append_with<T>(&mut self, write: impl FnOnce(&mut Vec<u8>) -> T) -> T {
        let start = self.pixels.len();
        let result = write(&mut self.pixels);
        self.hash.update(&self.pixels[start..]);
        result
    }

    pub(crate) fn finish(self) -> Result<Texture, String> {
        if self.pixels.len() != self.width as usize * self.height as usize * 4 {
            return Err("Invalid texture dimensions or pixel data".into());
        }
        Ok(Texture {
            width: self.width,
            height: self.height,
            pixels: Arc::new(self.pixels),
            id: self.hash.0,
        })
    }
}

impl Texture {
    pub(crate) fn account_heap(&self, heap: &mut crate::memory::HeapEstimate) {
        heap.shared(self.pixels.as_ptr() as usize, self.pixels.capacity());
    }

    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, String> {
        if !Self::valid_dimensions(width, height)
            || pixels.len() != width as usize * height as usize * 4
        {
            return Err("Invalid texture dimensions or pixel data".into());
        }
        let mut hash = TextureHash::new(width, height);
        hash.update(&pixels);
        Ok(Self {
            width,
            height,
            id: hash.0,
            pixels: Arc::new(pixels),
        })
    }

    fn valid_dimensions(width: u32, height: u32) -> bool {
        width > 0
            && height > 0
            && (width as usize)
                .checked_mul(height as usize)
                .and_then(|n| n.checked_mul(4))
                .is_some()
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

    /// Dimensions produced by fitting within a square bound without upscaling.
    pub fn fitted_dimensions(&self, max_side: u32) -> Result<(u32, u32), String> {
        if max_side == 0 {
            return Err("Invalid texture size bound".into());
        }
        let longest = self.width.max(self.height);
        if longest <= max_side {
            return Ok((self.width, self.height));
        }
        let scaled = |side: u32| {
            ((u64::from(side) * u64::from(max_side) + u64::from(longest / 2)) / u64::from(longest))
                .max(1)
        };
        Ok((scaled(self.width) as u32, scaled(self.height) as u32))
    }

    /// Fit within a square bound without upscaling. The area filter respects
    /// color, data and normal-map semantics and preserves aspect ratio.
    pub fn fit_within(&self, max_side: u32, usage: TextureUsage) -> Result<Self, String> {
        let (width, height) = self.fitted_dimensions(max_side)?;
        if (width, height) == (self.width, self.height) {
            return Ok(self.clone());
        }
        Ok(self.resample(width as usize, height as usize, usage, false))
    }

    /// Downsample one level, retaining average normal length for variance.
    pub fn next_mip(&self, usage: TextureUsage) -> Self {
        self.resample(
            (self.width as usize / 2).max(1),
            (self.height as usize / 2).max(1),
            usage,
            true,
        )
    }

    fn resample(
        &self,
        w: usize,
        h: usize,
        usage: TextureUsage,
        preserve_normal_length: bool,
    ) -> Self {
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
                // Mip levels retain the length of the average normal. The
                // renderer uses it to estimate unresolved normal variance.
                // Standalone resized images remain conventional unit normals.
                if usage == TextureUsage::Normal {
                    let normal = if preserve_normal_length {
                        [value[0], value[1], value[2]]
                    } else {
                        let length =
                            (value[0].powi(2) + value[1].powi(2) + value[2].powi(2)).sqrt();
                        if length > 1e-6 {
                            [value[0] / length, value[1] / length, value[2] / length]
                        } else {
                            [0., 0., 1.]
                        }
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
    fn streaming_texture_preserves_content_ids_and_owns_the_buffer() {
        let pixels: Vec<_> = (0..7 * 5 * 4).map(|i| i as u8).collect();
        let address = pixels.as_ptr();
        let texture = Texture::new(7, 5, pixels).unwrap();
        assert_eq!(texture.pixels().as_ptr(), address);
        let mut builder = TextureBuilder::new(7, 5).unwrap();
        for chunk in texture.pixels().chunks(13) {
            builder.append_with(|pixels| pixels.extend_from_slice(chunk));
        }
        assert_eq!(builder.finish().unwrap(), texture);
        let mut legacy = 0xcbf29ce484222325u64;
        for &byte in 7u32
            .to_le_bytes()
            .iter()
            .chain(&5u32.to_le_bytes())
            .chain(texture.pixels())
        {
            legacy = (legacy ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
        assert_eq!(texture.content_id(), legacy);
        assert!(TextureBuilder::new(0, 5).is_err());
        assert!(TextureBuilder::new(7, 5).unwrap().finish().is_err());
    }

    #[test]
    #[ignore = "synthetic texture finalization benchmark"]
    fn benchmark_streaming_texture_finalization() {
        use std::{
            hint::black_box,
            time::{Duration, Instant},
        };
        let source: Vec<_> = (0..1024 * 1024 * 4).map(|i| i as u8).collect();
        for streaming in [false, true] {
            let total = Instant::now();
            let mut peak = Duration::ZERO;
            let mut finish = Duration::ZERO;
            for _ in 0..8 {
                if streaming {
                    let mut builder = TextureBuilder::new(1024, 1024).unwrap();
                    for chunk in source.chunks(1024 * 4 * 16) {
                        let start = Instant::now();
                        builder.append_with(|pixels| pixels.extend_from_slice(chunk));
                        peak = peak.max(start.elapsed());
                    }
                    let start = Instant::now();
                    black_box(builder.finish().unwrap());
                    finish += start.elapsed();
                } else {
                    let mut pixels = Vec::with_capacity(source.len());
                    for chunk in source.chunks(1024 * 4 * 16) {
                        let start = Instant::now();
                        pixels.extend_from_slice(chunk);
                        peak = peak.max(start.elapsed());
                    }
                    let start = Instant::now();
                    black_box(Texture::new(1024, 1024, pixels).unwrap());
                    finish += start.elapsed();
                }
            }
            eprintln!("streaming={streaming}, peak row batch={peak:?}, total finalization={finish:?}, total={:?}", total.elapsed());
        }
    }

    #[test]
    fn fit_within_preserves_aspect_and_filter_semantics() {
        let image = Texture::new(
            4,
            2,
            (0..8)
                .flat_map(|i| {
                    let value = if i % 2 == 0 { 0 } else { 255 };
                    [value, value, value, 255]
                })
                .collect(),
        )
        .unwrap();
        for usage in [
            TextureUsage::Color,
            TextureUsage::Data,
            TextureUsage::Normal,
        ] {
            let fitted = image.fit_within(2, usage).unwrap();
            assert_eq!((fitted.width(), fitted.height()), (2, 1));
            let mip = image.mip_level(usage, 1).unwrap();
            if usage == TextureUsage::Normal {
                assert_ne!(fitted, mip);
                assert_eq!(fitted.pixels()[2], 255);
                assert_eq!(mip.pixels()[2], 128);
            } else {
                assert_eq!(fitted, mip);
            }
            assert_eq!(image.fit_within(8, usage).unwrap(), image);
        }
        let color = image.fit_within(2, TextureUsage::Color).unwrap();
        let data = image.fit_within(2, TextureUsage::Data).unwrap();
        assert!(color.pixels()[0] > data.pixels()[0]);
        assert!(image.fit_within(0, TextureUsage::Data).is_err());
        assert_eq!(
            image
                .fit_within(MAX_TEXTURE_SIDE + 1, TextureUsage::Data)
                .unwrap(),
            image
        );
        let odd = Texture::new(7, 3, vec![255; 7 * 3 * 4])
            .unwrap()
            .fit_within(4, TextureUsage::Color)
            .unwrap();
        assert_eq!((odd.width(), odd.height()), (4, 2));
        assert!(odd.pixels().iter().all(|&v| v == 255));
    }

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
    fn normal_mips_preserve_variance_for_opposing_vectors() {
        let texture = Texture::new(2, 1, vec![255, 128, 128, 255, 0, 127, 127, 255]).unwrap();
        let levels = texture.mipmaps(TextureUsage::Normal);
        assert_eq!(levels[1].pixels(), &[128, 128, 128, 255]);
        assert_eq!(
            texture
                .fit_within(1, TextureUsage::Normal)
                .unwrap()
                .pixels(),
            &[128, 128, 255, 255]
        );
    }

    #[test]
    fn normal_variance_survives_multiple_mips() {
        let texture = Texture::new(
            4,
            1,
            vec![
                255, 128, 128, 255, 0, 127, 127, 255, 128, 128, 255, 255, 128, 128, 255, 255,
            ],
        )
        .unwrap();
        let levels = texture.mipmaps(TextureUsage::Normal);
        assert_eq!(levels[1].pixels()[..3], [128, 128, 128]);
        assert!(levels[2].pixels()[2] < 200);
        assert!(levels[2].pixels()[2] > 180);
    }

    #[test]
    #[ignore = "synthetic normal mip generation benchmark"]
    fn benchmark_normal_mip_variance() {
        use std::{hint::black_box, time::Instant};
        let pixels = (0..1024 * 1024)
            .flat_map(|i| {
                if i % 2 == 0 {
                    [191, 128, 238, 255]
                } else {
                    [64, 127, 238, 255]
                }
            })
            .collect();
        let image = Texture::new(1024, 1024, pixels).unwrap();
        for preserve in [false, true] {
            let start = Instant::now();
            for _ in 0..5 {
                if preserve {
                    black_box(image.mipmaps(TextureUsage::Normal));
                } else {
                    let mut levels = vec![image.clone()];
                    while levels.last().unwrap().width() > 1 {
                        let level = levels.last().unwrap();
                        levels.push(
                            level
                                .fit_within(level.width() / 2, TextureUsage::Normal)
                                .unwrap(),
                        );
                    }
                    black_box(levels);
                }
            }
            eprintln!(
                "preserve variance {preserve}, five 1024-square chains: {:?}",
                start.elapsed()
            );
        }
    }
}
