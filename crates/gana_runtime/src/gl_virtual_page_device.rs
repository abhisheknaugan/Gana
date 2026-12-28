//! Physical OpenGL textures for virtual pages. Shader page selection is caller owned.
use super::{GlTextureApi, RGBA, RGBA8, SRGB8_ALPHA8, TEXTURE_2D, UNSIGNED_BYTE};
use crate::{gl_transfer::measure_transfer, GlTransferKind, TexturePage, VirtualPageUpload};
use gana_core::TextureUsage;
use std::{collections::BTreeMap, marker::PhantomData, rc::Rc};

/// One GL texture per physical slot. Use with one VirtualTextureStreamer.
pub struct GlVirtualPageDevice {
    api: GlTextureApi,
    slots: BTreeMap<usize, (TexturePage, u32)>,
    _thread: PhantomData<Rc<()>>,
}

impl GlVirtualPageDevice {
    /// # Safety
    /// The API and context must remain valid on this thread through destruction.
    /// Pixel unpack state must be default.
    pub unsafe fn new(api: GlTextureApi) -> Self {
        Self {
            api,
            slots: BTreeMap::new(),
            _thread: PhantomData,
        }
    }

    /// Upload before replacing the previous slot. A GL failure preserves it.
    pub fn install(&mut self, upload: &VirtualPageUpload) -> Result<(), String> {
        let slot = upload.install.slot;
        if self.slots.get(&slot).map(|entry| entry.0) != upload.install.evicted {
            return Err("Virtual page slot does not match the eviction".into());
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        let mut name = 0;
        unsafe {
            (self.api.gen_textures)(1, &mut name);
        }
        if name == 0 {
            return Err("OpenGL failed to create virtual page texture".into());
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
                (self.api.tex_parameter_i)(TEXTURE_2D, 0x2801, 0x2601);
                (self.api.tex_parameter_i)(TEXTURE_2D, 0x2800, 0x2601);
                (self.api.tex_parameter_i)(TEXTURE_2D, 0x2802, 0x812f);
                (self.api.tex_parameter_i)(TEXTURE_2D, 0x2803, 0x812f);
                (self.api.bind_texture)(TEXTURE_2D, 0);
            },
        );
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            unsafe {
                (self.api.delete_textures)(1, &name);
            }
            return Err(format!("OpenGL virtual page upload error 0x{error:04x}"));
        }
        self.remove(slot);
        self.slots.insert(slot, (upload.page, name));
        Ok(())
    }

    /// Check both slot and page to avoid using a stale page table entry.
    pub fn name(&self, slot: usize, page: TexturePage) -> Option<u32> {
        self.slots
            .get(&slot)
            .filter(|entry| entry.0 == page)
            .map(|entry| entry.1)
    }

    pub fn remove(&mut self, slot: usize) {
        if let Some((_, name)) = self.slots.remove(&slot) {
            unsafe {
                (self.api.delete_textures)(1, &name);
            }
        }
    }
}

impl Drop for GlVirtualPageDevice {
    fn drop(&mut self) {
        for (_, name) in self.slots.values() {
            unsafe {
                (self.api.delete_textures)(1, name);
            }
        }
    }
}
