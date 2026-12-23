//! OpenGL storage for usage-aware material textures.
use crate::SurfaceTextureKey;
use gana_core::{Texture, TextureUsage};
use std::{collections::BTreeMap, ffi::c_void, marker::PhantomData, rc::Rc};

const TEXTURE_2D: u32 = 0x0de1;
const RGBA: u32 = 0x1908;
const UNSIGNED_BYTE: u32 = 0x1401;
const RGBA8: i32 = 0x8058;
const SRGB8_ALPHA8: i32 = 0x8c43;

#[derive(Clone, Copy)]
pub struct GlTextureApi {
    pub gen_textures: unsafe extern "system" fn(i32, *mut u32),
    pub delete_textures: unsafe extern "system" fn(i32, *const u32),
    pub bind_texture: unsafe extern "system" fn(u32, u32),
    pub tex_image_2d:
        unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void),
    pub tex_parameter_i: unsafe extern "system" fn(u32, u32, i32),
    pub active_texture: unsafe extern "system" fn(u32),
    pub get_error: unsafe extern "system" fn() -> u32,
}

struct Entry {
    name: u32,
    bytes: usize,
    source: Texture,
}

/// Owns complete mip chains. Budget counts RGBA payload bytes across levels.
pub struct GlTextureDevice {
    api: GlTextureApi,
    entries: BTreeMap<SurfaceTextureKey, Entry>,
    bytes: usize,
    budget: usize,
    _thread: PhantomData<Rc<()>>,
}

impl GlTextureDevice {
    /// # Safety
    /// The API must belong to the current context on this thread throughout
    /// operations and destruction. Texture upload uses the current active unit
    /// and leaves its 2D binding at zero. Pixel unpack state must be default.
    pub unsafe fn new(api: GlTextureApi, budget: usize) -> Self {
        Self {
            api,
            entries: BTreeMap::new(),
            bytes: 0,
            budget,
            _thread: PhantomData,
        }
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }
    pub fn name(&self, key: SurfaceTextureKey) -> Option<u32> {
        self.entries.get(&key).map(|e| e.name)
    }

    pub fn ensure(&mut self, key: SurfaceTextureKey, source: &Texture) -> Result<bool, String> {
        if source.content_id() != key.content {
            return Err("Texture content key mismatch".into());
        }
        if let Some(entry) = self.entries.get(&key) {
            if entry.source != *source {
                return Err("Texture content ID collision".into());
            }
            return Ok(false);
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        let (mut w, mut h) = (source.width(), source.height());
        let mut bytes = 0usize;
        loop {
            bytes = bytes
                .checked_add(w as usize * h as usize * 4)
                .ok_or("Texture size overflow")?;
            if w == 1 && h == 1 {
                break;
            }
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }
        let total = self
            .bytes
            .checked_add(bytes)
            .filter(|n| *n <= self.budget)
            .ok_or("Texture device budget exceeded")?;
        let levels = source.mipmaps(key.usage);
        let mut name = 0;
        unsafe {
            (self.api.gen_textures)(1, &mut name);
        }
        if name == 0 {
            return Err("OpenGL failed to create texture".into());
        }
        let format = if key.usage == TextureUsage::Color {
            SRGB8_ALPHA8
        } else {
            RGBA8
        };
        unsafe {
            (self.api.bind_texture)(TEXTURE_2D, name);
            for (level, image) in levels.iter().enumerate() {
                (self.api.tex_image_2d)(
                    TEXTURE_2D,
                    level as i32,
                    format,
                    image.width() as i32,
                    image.height() as i32,
                    0,
                    RGBA,
                    UNSIGNED_BYTE,
                    image.pixels().as_ptr().cast(),
                );
            }
            (self.api.tex_parameter_i)(TEXTURE_2D, 0x2801, 0x2703); // trilinear minification
            (self.api.tex_parameter_i)(TEXTURE_2D, 0x2800, 0x2601);
            (self.api.tex_parameter_i)(TEXTURE_2D, 0x2802, 0x2901);
            (self.api.tex_parameter_i)(TEXTURE_2D, 0x2803, 0x2901);
            (self.api.bind_texture)(TEXTURE_2D, 0);
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            unsafe {
                (self.api.delete_textures)(1, &name);
            }
            return Err(format!("OpenGL texture upload error 0x{error:04x}"));
        }
        self.entries.insert(
            key,
            Entry {
                name,
                bytes,
                source: source.clone(),
            },
        );
        self.bytes = total;
        Ok(true)
    }

    pub fn remove(&mut self, key: SurfaceTextureKey) {
        if let Some(entry) = self.entries.remove(&key) {
            unsafe {
                (self.api.delete_textures)(1, &entry.name);
            }
            self.bytes -= entry.bytes;
        }
    }
}

impl Drop for GlTextureDevice {
    fn drop(&mut self) {
        for entry in self.entries.values() {
            unsafe {
                (self.api.delete_textures)(1, &entry.name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    #[derive(Default)]
    struct Mock {
        next: u32,
        error: u32,
        fail: bool,
        live: Vec<u32>,
        levels: Vec<(i32, i32, i32)>,
    }
    thread_local! { static GL: RefCell<Mock> = RefCell::new(Mock::default()); }
    unsafe extern "system" fn gen(_: i32, p: *mut u32) {
        GL.with(|s| {
            let mut s = s.borrow_mut();
            s.next += 1;
            let n = s.next;
            s.live.push(n);
            unsafe {
                *p = n;
            }
        });
    }
    unsafe extern "system" fn delete(_: i32, p: *const u32) {
        GL.with(|s| s.borrow_mut().live.retain(|n| *n != unsafe { *p }));
    }
    unsafe extern "system" fn bind(_: u32, _: u32) {}
    unsafe extern "system" fn image(
        _: u32,
        level: i32,
        format: i32,
        _: i32,
        _: i32,
        _: i32,
        _: u32,
        _: u32,
        _: *const c_void,
    ) {
        GL.with(|s| {
            let mut s = s.borrow_mut();
            s.levels.push((level, format, 0));
            if s.fail {
                s.error = 0x0505;
            }
        });
    }
    unsafe extern "system" fn param(_: u32, _: u32, _: i32) {}
    unsafe extern "system" fn active(_: u32) {}
    unsafe extern "system" fn error() -> u32 {
        GL.with(|s| std::mem::take(&mut s.borrow_mut().error))
    }

    #[test]
    fn uploads_usage_specific_mips_and_preserves_cache_on_failure() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlTextureApi {
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            active_texture: active,
            get_error: error,
        };
        let mut device = unsafe { GlTextureDevice::new(api, 1024) };
        let source = Texture::new(2, 2, vec![128; 16]).unwrap();
        let color = SurfaceTextureKey {
            content: source.content_id(),
            usage: TextureUsage::Color,
        };
        let normal = SurfaceTextureKey {
            usage: TextureUsage::Normal,
            ..color
        };
        assert!(device.ensure(color, &source).unwrap());
        assert!(!device.ensure(color, &source).unwrap());
        assert_eq!(device.bytes(), 20);
        GL.with(|s| {
            assert_eq!(
                s.borrow().levels,
                [(0, SRGB8_ALPHA8, 0), (1, SRGB8_ALPHA8, 0)]
            );
            s.borrow_mut().fail = true;
        });
        assert!(device.ensure(normal, &source).is_err());
        assert!(device.name(color).is_some());
        assert!(device.name(normal).is_none());
        GL.with(|s| assert_eq!(s.borrow().live.len(), 1));
        device.remove(color);
        assert_eq!(device.bytes(), 0);
    }
}
