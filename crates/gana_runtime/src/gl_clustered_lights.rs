//! OpenGL texture buffers for the shared clustered material shader.
use crate::{ClusteredLightFrame, LightGridLayout};
use std::{ffi::c_void, marker::PhantomData, rc::Rc};

const TEXTURE_BUFFER: u32 = 0x8c2a;
const MAX_TEXTURE_BUFFER_SIZE: u32 = 0x8c2b;
const TEXTURE0: u32 = 0x84c0;
const ACTIVE_TEXTURE: u32 = 0x84e0;

#[derive(Clone, Copy)]
pub struct GlClusterApi {
    pub gen_buffers: unsafe extern "system" fn(i32, *mut u32),
    pub delete_buffers: unsafe extern "system" fn(i32, *const u32),
    pub bind_buffer: unsafe extern "system" fn(u32, u32),
    pub buffer_data: unsafe extern "system" fn(u32, isize, *const c_void, u32),
    pub gen_textures: unsafe extern "system" fn(i32, *mut u32),
    pub delete_textures: unsafe extern "system" fn(i32, *const u32),
    pub bind_texture: unsafe extern "system" fn(u32, u32),
    pub tex_buffer: unsafe extern "system" fn(u32, u32, u32),
    pub active_texture: unsafe extern "system" fn(u32),
    pub get_integer: unsafe extern "system" fn(u32, *mut i32),
    pub get_error: unsafe extern "system" fn() -> u32,
}

/// Immutable GPU snapshot. The creating context must be current for use and drop.
pub struct GlClusteredLights {
    api: GlClusterApi,
    buffers: [u32; 4],
    textures: [u32; 4],
    layout: LightGridLayout,
    bytes: usize,
    _thread: PhantomData<Rc<()>>,
}

impl GlClusteredLights {
    /// # Safety
    /// API functions must belong to the current context, which must remain
    /// available on this thread through destruction. Buffer bindings are reset.
    pub unsafe fn new(api: GlClusterApi, frame: &ClusteredLightFrame) -> Result<Self, String> {
        unsafe { Self::with_budget(api, frame, usize::MAX) }
    }

    /// Upload only when the complete snapshot fits the caller's payload budget.
    /// # Safety
    /// The same current-context requirements as `new` apply.
    pub unsafe fn with_budget(
        api: GlClusterApi,
        frame: &ClusteredLightFrame,
        budget: usize,
    ) -> Result<Self, String> {
        let bytes = frame.clusters().offsets.len() * 4
            + frame.clusters().indices.len().max(1) * 4
            + (frame.points().len() * 64).max(16)
            + (frame.spots().len() * 64).max(16);
        if bytes > budget {
            return Err(format!(
                "Cluster light payload needs {bytes} bytes, budget is {budget}"
            ));
        }
        let error = unsafe { (api.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        let mut limit = 0;
        unsafe {
            (api.get_integer)(MAX_TEXTURE_BUFFER_SIZE, &mut limit);
        }
        let clusters = frame.clusters();
        let sizes = [
            clusters.offsets.len(),
            clusters.indices.len(),
            frame.points().len() * 4,
            frame.spots().len() * 4,
        ];
        if limit <= 0 || sizes.iter().any(|&n| n.max(1) > limit as usize) {
            return Err(format!(
                "Cluster texture buffer exceeds device limit {limit}: {sizes:?}"
            ));
        }
        let mut result = Self {
            api,
            buffers: [0; 4],
            textures: [0; 4],
            layout: frame.layout(),
            bytes,
            _thread: PhantomData,
        };
        let zero_u32 = 0u32;
        let zero_vec = [0f32; 4];
        let data = [
            (
                clusters.offsets.as_ptr().cast::<c_void>(),
                clusters.offsets.len() * 4,
                0x8236,
            ),
            (
                if clusters.indices.is_empty() {
                    (&zero_u32 as *const u32).cast()
                } else {
                    clusters.indices.as_ptr().cast()
                },
                clusters.indices.len().max(1) * 4,
                0x8236,
            ),
            (
                if frame.points().is_empty() {
                    zero_vec.as_ptr().cast()
                } else {
                    frame.points().as_ptr().cast()
                },
                frame.points().len().max(1) * 64,
                0x8814,
            ),
            (
                if frame.spots().is_empty() {
                    zero_vec.as_ptr().cast()
                } else {
                    frame.spots().as_ptr().cast()
                },
                frame.spots().len().max(1) * 64,
                0x8814,
            ),
        ];
        // Empty light tables use one texel, since no index can address them.
        unsafe {
            (api.gen_buffers)(4, result.buffers.as_mut_ptr());
            (api.gen_textures)(4, result.textures.as_mut_ptr());
            for (i, &(ptr, bytes, format)) in data.iter().enumerate() {
                let bytes = if i >= 2 && sizes[i] == 0 { 16 } else { bytes };
                (api.bind_buffer)(TEXTURE_BUFFER, result.buffers[i]);
                (api.buffer_data)(TEXTURE_BUFFER, bytes as isize, ptr, 0x88e4);
                (api.bind_texture)(TEXTURE_BUFFER, result.textures[i]);
                (api.tex_buffer)(TEXTURE_BUFFER, format, result.buffers[i]);
            }
            (api.bind_buffer)(TEXTURE_BUFFER, 0);
            (api.bind_texture)(TEXTURE_BUFFER, 0);
        }
        let error = unsafe { (api.get_error)() };
        if error != 0 || result.buffers.contains(&0) || result.textures.contains(&0) {
            return Err(format!(
                "Cluster buffer upload failed, OpenGL error 0x{error:04x}"
            ));
        }
        Ok(result)
    }

    pub fn layout(&self) -> LightGridLayout {
        self.layout
    }

    /// Texture-buffer payload bytes, excluding driver overhead.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub(crate) fn bind(&self) -> Result<(), String> {
        let mut active = 0;
        unsafe {
            (self.api.get_integer)(ACTIVE_TEXTURE, &mut active);
            for (i, texture) in self.textures.iter().enumerate() {
                (self.api.active_texture)(TEXTURE0 + 5 + i as u32);
                (self.api.bind_texture)(TEXTURE_BUFFER, *texture);
            }
            (self.api.active_texture)(active as u32);
        }
        let error = unsafe { (self.api.get_error)() };
        if error == 0 {
            Ok(())
        } else {
            Err(format!("Cluster binding failed 0x{error:04x}"))
        }
    }
}

impl Drop for GlClusteredLights {
    fn drop(&mut self) {
        unsafe {
            (self.api.delete_textures)(4, self.textures.as_ptr());
            (self.api.delete_buffers)(4, self.buffers.as_ptr());
        }
    }
}
