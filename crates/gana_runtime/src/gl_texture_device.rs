//! OpenGL storage for usage-aware material textures.
use crate::{
    gl_transfer::measure_transfer, GlTransferKind, RenderSurface, SurfaceTextureKey,
    SurfaceTextureSet,
};
use gana_core::{Mesh, Scene, Texture, TextureUsage};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::c_void,
    marker::PhantomData,
    rc::Rc,
};

const TEXTURE_2D: u32 = 0x0de1;
const RGBA: u32 = 0x1908;
const UNSIGNED_BYTE: u32 = 0x1401;
const RGBA8: i32 = 0x8058;
const SRGB8_ALPHA8: i32 = 0x8c43;

#[path = "gl_mip_texture_device.rs"]
mod mip;
pub use mip::GlMipTextureDevice;
#[path = "gl_virtual_page_device.rs"]
mod virtual_pages;
pub use virtual_pages::GlVirtualPageDevice;
#[path = "gl_virtual_atlas.rs"]
mod virtual_atlas;
pub use virtual_atlas::{GlTexSubImage2D, GlVirtualAtlas};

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
    frame: Option<u64>,
    last_use: u64,
}

/// Payload accounting for the complete-chain texture cache.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlTextureMemory {
    pub resident_bytes: usize,
    pub budget_bytes: usize,
    pub resident_textures: usize,
    pub evictions: u64,
    pub pressure_failures: u64,
}

/// Owns complete mip chains. Budget counts RGBA payload bytes across levels.
pub struct GlTextureDevice {
    api: GlTextureApi,
    entries: BTreeMap<SurfaceTextureKey, Entry>,
    bytes: usize,
    budget: usize,
    frame: Option<u64>,
    clock: u64,
    evictions: u64,
    pressure_failures: u64,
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
            frame: None,
            clock: 0,
            evictions: 0,
            pressure_failures: 0,
            _thread: PhantomData,
        }
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Begin a frame shared by all consumers of this device. Textures used in
    /// this frame are protected from automatic eviction until the next frame.
    /// Without this call, uploads retain the original strict budget behavior.
    pub fn begin_frame(&mut self) {
        let next = self.frame.unwrap_or(0).wrapping_add(1);
        if next == 0 {
            for entry in self.entries.values_mut() {
                entry.frame = None;
            }
        }
        self.frame = Some(next);
    }

    pub fn memory(&self) -> GlTextureMemory {
        GlTextureMemory {
            resident_bytes: self.bytes,
            budget_bytes: self.budget,
            resident_textures: self.entries.len(),
            evictions: self.evictions,
            pressure_failures: self.pressure_failures,
        }
    }
    pub fn name(&self, key: SurfaceTextureKey) -> Option<u32> {
        self.entries.get(&key).map(|e| e.name)
    }

    pub fn ensure(&mut self, key: SurfaceTextureKey, source: &Texture) -> Result<bool, String> {
        self.ensure_protected(key, source, &BTreeSet::new())
    }

    fn ensure_protected(
        &mut self,
        key: SurfaceTextureKey,
        source: &Texture,
        protected: &BTreeSet<SurfaceTextureKey>,
    ) -> Result<bool, String> {
        if source.content_id() != key.content {
            return Err("Texture content key mismatch".into());
        }
        self.clock = self.clock.saturating_add(1);
        if let Some(entry) = self.entries.get_mut(&key) {
            if entry.source != *source {
                return Err("Texture content ID collision".into());
            }
            entry.frame = self.frame;
            entry.last_use = self.clock;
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
        if bytes > self.budget {
            self.pressure_failures = self.pressure_failures.saturating_add(1);
            return Err("Texture exceeds device budget".into());
        }
        if self.bytes > self.budget - bytes {
            let mut candidates: Vec<_> = self
                .entries
                .iter()
                .filter(|(key, entry)| {
                    self.frame.is_some() && entry.frame != self.frame && !protected.contains(key)
                })
                .map(|(&key, entry)| (entry.last_use, key, entry.bytes))
                .collect();
            candidates.sort_unstable();
            let mut remaining = self.bytes;
            let mut remove = Vec::new();
            for (_, key, size) in candidates {
                if remaining <= self.budget - bytes {
                    break;
                }
                remaining -= size;
                remove.push(key);
            }
            if remaining > self.budget - bytes {
                self.pressure_failures = self.pressure_failures.saturating_add(1);
                return Err("Texture device budget exceeded by current frame".into());
            }
            for key in remove {
                self.remove(key);
                self.evictions = self.evictions.saturating_add(1);
            }
        }
        let total = self.bytes + bytes;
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
        measure_transfer(GlTransferKind::Texture, bytes, || unsafe {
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
        });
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
                frame: self.frame,
                last_use: self.clock,
            },
        );
        self.bytes = total;
        Ok(true)
    }

    /// Upload missing images, then bind the five material units in shader
    /// order. Missing maps bind zero. The active unit is reset to zero.
    /// A failed upload may leave earlier images cached for a retry.
    pub fn bind_surface(
        &mut self,
        mesh: &Mesh,
        surface: RenderSurface,
    ) -> Result<SurfaceTextureSet, String> {
        let keys = SurfaceTextureSet::resolve(mesh, surface)?;
        let protected: BTreeSet<_> = keys.units().into_iter().flatten().collect();
        for (key, image) in SurfaceTextureSet::images(mesh, surface)? {
            self.ensure_protected(key, image, &protected)?;
        }
        let mut names = [0; 5];
        for (name, key) in names.iter_mut().zip(keys.units()) {
            if let Some(key) = key {
                *name = self.name(key).ok_or("Missing uploaded texture")?;
            }
        }
        self.bind_units(names)?;
        Ok(keys)
    }

    /// Clear the material units and restore active unit zero.
    pub fn unbind_surface(&self) -> Result<(), String> {
        self.bind_units([0; 5])
    }

    fn bind_units(&self, names: [u32; 5]) -> Result<(), String> {
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        unsafe {
            for (unit, name) in names.into_iter().enumerate() {
                (self.api.active_texture)(0x84c0 + unit as u32);
                (self.api.bind_texture)(TEXTURE_2D, name);
            }
            (self.api.active_texture)(0x84c0);
        }
        let error = unsafe { (self.api.get_error)() };
        if error == 0 {
            Ok(())
        } else {
            Err(format!("OpenGL material binding error 0x{error:04x}"))
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Release textures outside the caller's complete set of live keys.
    /// A shared device requires the union of all consumers' keys.
    pub fn retain(&mut self, live: impl IntoIterator<Item = SurfaceTextureKey>) -> usize {
        let live: BTreeSet<_> = live.into_iter().collect();
        let removed: Vec<_> = self
            .entries
            .keys()
            .copied()
            .filter(|key| !live.contains(key))
            .collect();
        let count = removed.len();
        for key in removed {
            self.remove(key);
        }
        count
    }

    /// Release cached textures not referenced by any material in `scene`.
    /// Use this convenience method only when this device is dedicated to the
    /// scene renderer. Shared devices must call [`Self::retain`] with the union
    /// of scene and other consumers' live keys.
    pub fn retain_scene(&mut self, scene: &Scene) -> Result<usize, String> {
        let mut live = BTreeSet::new();
        for asset in &scene.assets {
            let mesh = &asset.mesh;
            for slot in 0..mesh.materials().len() {
                let surface = crate::resolve_render_surface(mesh, Some(slot as u32), None);
                live.extend(
                    SurfaceTextureSet::resolve(mesh, surface)?
                        .units()
                        .into_iter()
                        .flatten(),
                );
            }
        }
        Ok(self.retain(live))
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
        active: u32,
        bindings: BTreeMap<u32, u32>,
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
    unsafe extern "system" fn bind(_: u32, name: u32) {
        GL.with(|s| {
            let mut s = s.borrow_mut();
            let unit = s.active;
            s.bindings.insert(unit, name);
        });
    }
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
    unsafe extern "system" fn active(unit: u32) {
        GL.with(|s| s.borrow_mut().active = unit);
    }
    unsafe extern "system" fn error() -> u32 {
        GL.with(|s| std::mem::take(&mut s.borrow_mut().error))
    }

    #[test]
    fn virtual_pages_preserve_gpu_slots_on_failed_upload() {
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
        let old = crate::TexturePage {
            texture: 1,
            mip: 1,
            x: 0,
            y: 0,
        };
        let fine = crate::TexturePage { mip: 0, ..old };
        let texture = Texture::new(32, 32, [128, 128, 255, 255].repeat(32 * 32)).unwrap();
        let root = crate::VirtualPageUpload {
            page: old,
            install: crate::PageInstall {
                slot: 0,
                evicted: None,
            },
            usage: TextureUsage::Normal,
            image: texture.clone(),
        };
        let replacement = crate::VirtualPageUpload {
            page: fine,
            install: crate::PageInstall {
                slot: 0,
                evicted: Some(old),
            },
            usage: TextureUsage::Normal,
            image: texture,
        };
        let mut device = unsafe { GlVirtualPageDevice::new(api) };
        device.install(&root).unwrap();
        let name = device.name(0, old).unwrap();
        GL.with(|s| s.borrow_mut().fail = true);
        assert!(device.install(&replacement).is_err());
        assert_eq!(device.name(0, old), Some(name));
        assert_eq!(device.name(0, fine), None);
        GL.with(|s| s.borrow_mut().fail = false);
        device.install(&replacement).unwrap();
        assert_eq!(device.name(0, old), None);
        assert!(device.name(0, fine).is_some());
        drop(device);
        GL.with(|s| assert!(s.borrow().live.is_empty()));
    }

    #[test]
    fn streamed_mips_bind_fallback_and_retry_failed_uploads() {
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
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Default::default()], vec![0])
            .unwrap()
            .with_textures(
                vec![[0.; 2]; 3],
                vec![Texture::new(4, 4, vec![255; 64]).unwrap()],
                vec![Some(0)],
            )
            .unwrap();
        let surface = crate::resolve_render_surface(&mesh, Some(0), None);
        let mut stream = crate::SurfaceMipStream::new(80);
        let roots = stream.register(&mesh, surface).unwrap();
        let mut device = unsafe { GlMipTextureDevice::new(api, 80) };
        device.install(&roots[0]).unwrap();
        let root_name = device.name(roots[0].key).unwrap();
        stream.begin_frame();
        stream.request(&mesh, surface, [4., 4.], 1.).unwrap();
        let uploads = stream.update(1);
        GL.with(|s| s.borrow_mut().fail = true);
        assert!(device.install(&uploads[0]).is_err());
        assert_eq!(device.bytes(), 4);
        device
            .bind_surface(&stream, &mesh, surface, [0; 5])
            .unwrap();
        GL.with(|s| assert_eq!(s.borrow().bindings[&0x84c0], root_name));
        GL.with(|s| s.borrow_mut().fail = false);
        device.install(&uploads[0]).unwrap();
        device
            .bind_surface(&stream, &mesh, surface, [0; 5])
            .unwrap();
        GL.with(|s| {
            let s = s.borrow();
            assert_eq!(s.bindings[&0x84c0], device.name(uploads[0].key).unwrap());
            assert_eq!(s.levels.last().unwrap().1, SRGB8_ALPHA8);
            assert_eq!(s.active, 0x84c0);
        });
        assert_eq!(device.bytes(), 68);
        device.unbind_surface().unwrap();
        drop(device);
        GL.with(|s| assert!(s.borrow().live.is_empty()));
    }

    #[test]
    fn coordinated_stream_retries_in_order_and_releases_after_drain() {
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
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Default::default()], vec![0])
            .unwrap()
            .with_textures(
                vec![[0.; 2]; 3],
                vec![Texture::new(4, 4, vec![255; 64]).unwrap()],
                vec![Some(0)],
            )
            .unwrap();
        let surface = crate::resolve_render_surface(&mesh, Some(0), None);
        let key = SurfaceTextureSet::resolve(&mesh, surface)
            .unwrap()
            .base
            .unwrap();
        let mut stream = unsafe { crate::GlSurfaceMipStream::new(api, 80) };
        stream.register(&mesh, surface).unwrap();
        assert_eq!(stream.pending_uploads(), 1);
        assert_eq!(stream.update_budgeted(1, 0).unwrap().uploads, 0);
        assert!(stream.unregister(key).is_err());
        assert!(stream.set_budget(4).is_err());
        GL.with(|s| s.borrow_mut().fail = true);
        assert!(stream.update(1).is_err());
        assert_eq!(stream.pending_uploads(), 1);
        GL.with(|s| s.borrow_mut().fail = false);
        assert_eq!(stream.update(1).unwrap(), 1);
        stream.begin_frame();
        stream.request(&mesh, surface, [4., 4.], 1.).unwrap();
        let stats = stream.update_budgeted(1, 4).unwrap();
        assert_eq!((stats.uploads, stats.bytes), (1, 64));
        assert_eq!(stream.gpu_bytes(), 68);
        assert!(stream.set_budget(3).is_err());
        assert_eq!(stream.gpu_bytes(), 68);
        assert_eq!(stream.set_budget(4).unwrap(), 1);
        assert_eq!(stream.gpu_bytes(), 4);
        stream.unregister(key).unwrap();
        assert_eq!(stream.gpu_bytes(), 0);
        stream.register(&mesh, surface).unwrap();
        stream.update(1).unwrap();
        assert_eq!(stream.retain([key]).unwrap(), 0);
        assert_eq!(stream.retain_scene(&Scene::default()).unwrap(), 1);
        assert_eq!(stream.gpu_bytes(), 0);
        GL.with(|s| assert!(s.borrow().live.is_empty()));
    }

    #[test]
    fn upload_byte_budget_preserves_queue_order() {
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
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Default::default()], vec![0])
            .unwrap()
            .with_textures(
                vec![[0.; 2]; 3],
                vec![Texture::new(2, 2, vec![255; 16]).unwrap()],
                vec![Some(0)],
            )
            .unwrap()
            .with_normal_textures(vec![Some(gana_core::NormalTexture {
                texture: 0,
                scale: 1.,
            })])
            .unwrap();
        let surface = crate::resolve_render_surface(&mesh, Some(0), None);
        let mut stream = unsafe { crate::GlSurfaceMipStream::new(api, 64) };
        stream.register(&mesh, surface).unwrap();
        let first = stream.update_budgeted(8, 4).unwrap();
        assert_eq!((first.uploads, first.bytes, first.queued), (1, 4, 1));
        let second = stream.update_budgeted(8, 4).unwrap();
        assert_eq!((second.uploads, second.bytes, second.queued), (1, 4, 0));
        assert_eq!(stream.gpu_bytes(), 8);
    }

    #[test]
    fn new_texture_reclaims_old_gpu_mips_before_root_install() {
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
        let mesh = |value| {
            Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
                .unwrap()
                .with_materials(vec![Default::default()], vec![0])
                .unwrap()
                .with_textures(
                    vec![[0.; 2]; 3],
                    vec![Texture::new(4, 4, vec![value; 64]).unwrap()],
                    vec![Some(0)],
                )
                .unwrap()
        };
        let a = mesh(255);
        let b = mesh(128);
        let sa = crate::resolve_render_surface(&a, Some(0), None);
        let sb = crate::resolve_render_surface(&b, Some(0), None);
        let mut stream = unsafe { crate::GlSurfaceMipStream::new(api, 68) };
        stream.register(&a, sa).unwrap();
        stream.update(1).unwrap();
        stream.begin_frame();
        stream.request(&a, sa, [4., 4.], 1.).unwrap();
        stream.update(1).unwrap();
        assert_eq!(stream.gpu_bytes(), 68);
        stream.register(&b, sb).unwrap();
        stream.update(1).unwrap();
        assert_eq!(stream.gpu_bytes(), 8);
        let (device, cpu) = stream.bindings();
        device.bind_surface(cpu, &a, sa, [0; 5]).unwrap();
        device.unbind_surface().unwrap();
    }

    #[test]
    fn retain_releases_only_unused_usage_variants() {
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
        let source = Texture::new(1, 1, vec![255; 4]).unwrap();
        let color = SurfaceTextureKey {
            content: source.content_id(),
            usage: TextureUsage::Color,
        };
        let data = SurfaceTextureKey {
            usage: TextureUsage::Data,
            ..color
        };
        device.ensure(color, &source).unwrap();
        device.ensure(data, &source).unwrap();
        assert_eq!(device.retain([color]), 1);
        assert_eq!(device.len(), 1);
        assert_eq!(device.bytes(), 4);
        assert!(device.name(color).is_some());
        assert!(device.name(data).is_none());
        assert_eq!(device.retain([]), 1);
        assert!(device.is_empty());
    }

    #[test]
    fn binds_material_units_and_clears_missing_maps() {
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
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Default::default()], vec![0])
            .unwrap()
            .with_textures(
                vec![[0.; 2]; 3],
                vec![Texture::new(1, 1, vec![255; 4]).unwrap()],
                vec![Some(0)],
            )
            .unwrap();
        let surface = crate::resolve_render_surface(&mesh, Some(0), None);
        let capture = crate::GlTransferCapture::start().unwrap();
        let keys = device.bind_surface(&mesh, surface).unwrap();
        device.bind_surface(&mesh, surface).unwrap();
        let stats = capture.finish();
        assert_eq!(stats.calls, [0, 0, 1, 0]);
        assert_eq!(stats.bytes[2], 4);
        let name = device.name(keys.base.unwrap()).unwrap();
        GL.with(|s| {
            let s = s.borrow();
            assert_eq!(s.active, 0x84c0);
            assert_eq!(s.bindings[&0x84c0], name);
            for unit in 1..5 {
                assert_eq!(s.bindings[&(0x84c0 + unit)], 0);
            }
        });
        device.unbind_surface().unwrap();
        GL.with(|s| assert_eq!(s.borrow().bindings[&0x84c0], 0));
    }

    #[test]
    fn frame_retention_evicts_old_textures_and_preserves_current_uses() {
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
        let mut device = unsafe { GlTextureDevice::new(api, 40) };
        let images: Vec<_> = (0..4)
            .map(|i| Texture::new(2, 2, vec![i; 16]).unwrap())
            .collect();
        let keys: Vec<_> = images
            .iter()
            .map(|image| SurfaceTextureKey {
                content: image.content_id(),
                usage: TextureUsage::Color,
            })
            .collect();
        device.begin_frame();
        device.ensure(keys[0], &images[0]).unwrap();
        device.ensure(keys[1], &images[1]).unwrap();
        device.begin_frame();
        device.ensure(keys[1], &images[1]).unwrap();
        device.ensure(keys[2], &images[2]).unwrap();
        assert!(device.name(keys[0]).is_none());
        assert!(device.ensure(keys[3], &images[3]).is_err());
        assert!(device.name(keys[1]).is_some() && device.name(keys[2]).is_some());
        assert_eq!(device.memory().evictions, 1);
        assert_eq!(device.memory().pressure_failures, 1);
        device.begin_frame();
        // A surface can protect a key even before it has been bound this frame.
        let protected = BTreeSet::from([keys[1]]);
        device
            .ensure_protected(keys[0], &images[0], &protected)
            .unwrap();
        assert!(device.name(keys[1]).is_some());
        assert!(device.name(keys[2]).is_none());
        assert_eq!(device.memory().resident_bytes, 40);
        assert_eq!(device.memory().evictions, 2);
        GL.with(|s| assert_eq!(s.borrow().live.len(), 2));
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
