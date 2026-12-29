//! OpenGL storage for individually resident texture mips.
use super::{GlTextureApi, RGBA, RGBA8, SRGB8_ALPHA8, TEXTURE_2D, UNSIGNED_BYTE};
use crate::{gl_transfer::measure_transfer, GlTransferKind};
use crate::{MipUpload, RenderSurface, SurfaceMipStream, SurfaceTextureSet, TextureMip};
use gana_core::{Mesh, Texture, TextureUsage};
use std::{
    collections::{BTreeMap, BTreeSet},
    marker::PhantomData,
    rc::Rc,
};

struct Entry {
    name: u32,
    image: Texture,
    usage: TextureUsage,
}

/// One GL texture per resident mip. Use with a single SurfaceMipStream.
/// The budget covers steady-state RGBA payload, excluding driver overhead.
pub struct GlMipTextureDevice {
    api: GlTextureApi,
    anisotropy: crate::GlAnisotropy,
    entries: BTreeMap<TextureMip, Entry>,
    bytes: usize,
    budget: usize,
    _thread: PhantomData<Rc<()>>,
}

impl GlMipTextureDevice {
    /// # Safety
    /// The API and current context must remain valid on this thread through
    /// destruction. Pixel unpack state must be default.
    pub unsafe fn new(api: GlTextureApi, budget: usize) -> Self {
        Self {
            api,
            anisotropy: Default::default(),
            entries: BTreeMap::new(),
            bytes: 0,
            budget,
            _thread: PhantomData,
        }
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }
    pub fn name(&self, key: TextureMip) -> Option<u32> {
        self.entries.get(&key).map(|e| e.name)
    }

    /// Change the budget after releasing any excess entries.
    pub fn set_budget(&mut self, budget: usize) -> Result<(), String> {
        if self.bytes > budget {
            return Err("GPU mip payload exceeds the new budget".into());
        }
        self.budget = budget;
        Ok(())
    }

    /// Install an upload in stream order. Failed GL uploads leave existing
    /// entries intact so the caller can retry. Allocation may temporarily
    /// exceed the steady-state budget by the size of one upload.
    pub fn install(&mut self, upload: &MipUpload) -> Result<(), String> {
        let removed: BTreeSet<_> = upload.evicted.iter().copied().chain([upload.key]).collect();
        let freed: usize = removed
            .iter()
            .filter_map(|k| self.entries.get(k))
            .map(|e| e.image.pixels().len())
            .sum();
        let total = (self.bytes - freed)
            .checked_add(upload.image.pixels().len())
            .filter(|n| *n <= self.budget)
            .ok_or("GPU mip budget exceeded")?;
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        let mut name = 0;
        unsafe {
            (self.api.gen_textures)(1, &mut name);
        }
        if name == 0 {
            return Err("OpenGL failed to create mip texture".into());
        }
        let format = if upload.usage == TextureUsage::Color {
            SRGB8_ALPHA8
        } else {
            RGBA8
        };
        measure_transfer(
            GlTransferKind::Texture,
            upload.image.pixels().len(),
            || unsafe {
                (self.api.bind_texture)(TEXTURE_2D, name);
                (self.api.tex_image_2d)(
                    TEXTURE_2D,
                    0,
                    format,
                    upload.image.width() as i32,
                    upload.image.height() as i32,
                    0,
                    RGBA,
                    UNSIGNED_BYTE,
                    upload.image.pixels().as_ptr().cast(),
                );
                // Each resident mip is a complete single-level texture.
                (self.api.tex_parameter_i)(TEXTURE_2D, 0x2801, 0x2601);
                (self.api.tex_parameter_i)(TEXTURE_2D, 0x2800, 0x2601);
                (self.api.tex_parameter_i)(TEXTURE_2D, 0x2802, 0x2901);
                (self.api.tex_parameter_i)(TEXTURE_2D, 0x2803, 0x2901);
            },
        );
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            unsafe {
                (self.api.delete_textures)(1, &name);
            }
            return Err(format!("OpenGL mip upload error 0x{error:04x}"));
        }
        let filtering = unsafe {
            self.anisotropy
                .apply(self.api.tex_parameter_i, self.api.get_error)
        };
        unsafe {
            (self.api.bind_texture)(TEXTURE_2D, 0);
        }
        if let Err(error) = filtering {
            unsafe {
                (self.api.delete_textures)(1, &name);
            }
            return Err(error);
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            unsafe {
                (self.api.delete_textures)(1, &name);
            }
            return Err(format!("OpenGL mip filtering error 0x{error:04x}"));
        }
        for key in removed {
            self.remove(key);
        }
        self.entries.insert(
            upload.key,
            Entry {
                name,
                image: upload.image.clone(),
                usage: upload.usage,
            },
        );
        self.bytes = total;
        Ok(())
    }

    pub fn remove(&mut self, key: TextureMip) {
        if let Some(entry) = self.entries.remove(&key) {
            unsafe {
                (self.api.delete_textures)(1, &entry.name);
            }
            self.bytes -= entry.image.pixels().len();
        }
    }

    /// Bind the nearest uploaded mip at or coarser than each requested level.
    /// Missing material maps bind zero. The active texture unit returns to zero.
    pub fn bind_surface(
        &self,
        stream: &SurfaceMipStream,
        mesh: &Mesh,
        surface: RenderSurface,
        levels: [u8; 5],
    ) -> Result<SurfaceTextureSet, String> {
        let (keys, names) = self.resolve_surface(stream, mesh, surface, levels)?;
        self.bind_units(names)?;
        Ok(keys)
    }

    /// Check that every requested texture has an uploaded matching fallback.
    /// This performs no OpenGL calls.
    pub fn validate_surface(
        &self,
        stream: &SurfaceMipStream,
        mesh: &Mesh,
        surface: RenderSurface,
        levels: [u8; 5],
    ) -> Result<(), String> {
        self.resolve_surface(stream, mesh, surface, levels)
            .map(|_| ())
    }

    fn resolve_surface(
        &self,
        stream: &SurfaceMipStream,
        mesh: &Mesh,
        surface: RenderSurface,
        levels: [u8; 5],
    ) -> Result<(SurfaceTextureSet, [u32; 5]), String> {
        let keys = SurfaceTextureSet::resolve(mesh, surface)?;
        let mut names = [0; 5];
        for ((name, key), level) in names.iter_mut().zip(keys.units()).zip(levels) {
            if let Some(key) = key {
                let mut level = level;
                loop {
                    let (mip, image) = stream
                        .resolve(key, level)
                        .ok_or("No matching GPU fallback mip")?;
                    if let Some(entry) = self.entries.get(&mip) {
                        if entry.usage == key.usage && entry.image == *image {
                            *name = entry.name;
                            break;
                        }
                    }
                    level = mip.level.checked_add(1).ok_or("Missing GPU fallback mip")?;
                }
            }
        }
        Ok((keys, names))
    }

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
            Err(format!("OpenGL mip binding error 0x{error:04x}"))
        }
    }
}

impl Drop for GlMipTextureDevice {
    fn drop(&mut self) {
        for entry in self.entries.values() {
            unsafe {
                (self.api.delete_textures)(1, &entry.name);
            }
        }
    }
}
