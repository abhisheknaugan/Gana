use std::sync::Arc;

/// A decoded, tightly packed RGBA8 image. Rows start at the top.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Texture {
    width: u32,
    height: u32,
    pixels: Arc<[u8]>,
}

pub const MAX_TEXTURE_SIDE: u32 = 1024;
pub const MAX_TEXTURE_BYTES: usize = 8 * 1024 * 1024;

impl Texture {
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
            pixels: pixels.into(),
        })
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
}
