//! OpenGL texture buffers for the shared clustered material shader.
use crate::{gl_transfer::measure_transfer, ClusteredLightFrame, GlTransferKind, LightGridLayout};
use std::{ffi::c_void, marker::PhantomData, rc::Rc};

const TEXTURE_BUFFER: u32 = 0x8c2a;
const MAX_TEXTURE_BUFFER_SIZE: u32 = 0x8c2b;
const TEXTURE0: u32 = 0x84c0;
const ACTIVE_TEXTURE: u32 = 0x84e0;

fn payloads(frame: &ClusteredLightFrame) -> [(*const c_void, usize, u32); 4] {
    static ZERO_INDEX: u32 = 0;
    static ZERO_TEXEL: [f32; 4] = [0.; 4];
    let clusters = frame.clusters();
    [
        (
            clusters.offsets.as_ptr().cast(),
            clusters.offsets.len() * 4,
            0x8236,
        ),
        (
            if clusters.indices.is_empty() {
                (&ZERO_INDEX as *const u32).cast()
            } else {
                clusters.indices.as_ptr().cast()
            },
            clusters.indices.len().max(1) * 4,
            0x8236,
        ),
        (
            if frame.points().is_empty() {
                ZERO_TEXEL.as_ptr().cast()
            } else {
                frame.points().as_ptr().cast()
            },
            (frame.points().len() * 64).max(16),
            0x8814,
        ),
        (
            if frame.spots().is_empty() {
                ZERO_TEXEL.as_ptr().cast()
            } else {
                frame.spots().as_ptr().cast()
            },
            (frame.spots().len() * 64).max(16),
            0x8814,
        ),
    ]
}

#[derive(Clone, Copy)]
pub struct GlClusterApi {
    pub gen_buffers: unsafe extern "system" fn(i32, *mut u32),
    pub delete_buffers: unsafe extern "system" fn(i32, *const u32),
    pub bind_buffer: unsafe extern "system" fn(u32, u32),
    pub buffer_data: unsafe extern "system" fn(u32, isize, *const c_void, u32),
    pub buffer_sub_data: unsafe extern "system" fn(u32, isize, isize, *const c_void),
    pub gen_textures: unsafe extern "system" fn(i32, *mut u32),
    pub delete_textures: unsafe extern "system" fn(i32, *const u32),
    pub bind_texture: unsafe extern "system" fn(u32, u32),
    pub tex_buffer: unsafe extern "system" fn(u32, u32, u32),
    pub active_texture: unsafe extern "system" fn(u32),
    pub get_integer: unsafe extern "system" fn(u32, *mut i32),
    pub get_error: unsafe extern "system" fn() -> u32,
}

/// GPU snapshot. The creating context must be current for use and drop.
pub struct GlClusteredLights {
    api: GlClusterApi,
    buffers: [u32; 4],
    textures: [u32; 4],
    layout: LightGridLayout,
    bytes: usize,
    lengths: [usize; 4],
    valid: bool,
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
        let data = payloads(frame);
        let lengths = data.map(|(_, bytes, _)| bytes);
        let bytes = lengths.iter().sum();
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
            lengths,
            valid: true,
            _thread: PhantomData,
        };
        measure_transfer(GlTransferKind::Cluster, bytes, || unsafe {
            (api.gen_buffers)(4, result.buffers.as_mut_ptr());
            (api.gen_textures)(4, result.textures.as_mut_ptr());
            for (i, &(ptr, bytes, format)) in data.iter().enumerate() {
                (api.bind_buffer)(TEXTURE_BUFFER, result.buffers[i]);
                (api.buffer_data)(TEXTURE_BUFFER, bytes as isize, ptr, 0x88e4);
                (api.bind_texture)(TEXTURE_BUFFER, result.textures[i]);
                (api.tex_buffer)(TEXTURE_BUFFER, format, result.buffers[i]);
            }
            (api.bind_buffer)(TEXTURE_BUFFER, 0);
            (api.bind_texture)(TEXTURE_BUFFER, 0);
        });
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

    pub(crate) fn can_update(&self, frame: &ClusteredLightFrame) -> bool {
        payloads(frame).map(|(_, bytes, _)| bytes) == self.lengths
    }

    /// Update existing buffers when the four payload sizes are unchanged.
    /// A device error invalidates the snapshot until a successful retry.
    pub fn update(&mut self, frame: &ClusteredLightFrame) -> Result<(), String> {
        self.upload(frame, false)
    }

    /// Update only light records after the caller has preserved grid membership.
    pub(crate) fn update_shading(&mut self, frame: &ClusteredLightFrame) -> Result<(), String> {
        if !self.valid || self.layout != frame.layout() {
            return Err("Cluster grid must be valid and unchanged".into());
        }
        self.upload(frame, true)
    }

    fn upload(&mut self, frame: &ClusteredLightFrame, shading_only: bool) -> Result<(), String> {
        let data = payloads(frame);
        if !self.can_update(frame) {
            return Err("Cluster payload sizes changed, create a new snapshot".into());
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        self.valid = false;
        let skip = if shading_only { 2 } else { 0 };
        let bytes = data.iter().skip(skip).map(|(_, bytes, _)| *bytes).sum();
        measure_transfer(GlTransferKind::Cluster, bytes, || unsafe {
            for (i, &(ptr, bytes, _)) in data.iter().enumerate().skip(skip) {
                (self.api.bind_buffer)(TEXTURE_BUFFER, self.buffers[i]);
                (self.api.buffer_sub_data)(TEXTURE_BUFFER, 0, bytes as isize, ptr);
            }
            (self.api.bind_buffer)(TEXTURE_BUFFER, 0);
        });
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("Cluster buffer update failed 0x{error:04x}"));
        }
        self.layout = frame.layout();
        self.valid = true;
        Ok(())
    }

    pub(crate) fn bind(&self) -> Result<(), String> {
        if !self.valid {
            return Err("Cluster light snapshot requires a successful update".into());
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        static ERROR: Cell<u32> = const { Cell::new(0) };
        static FAIL_UPDATE: Cell<bool> = const { Cell::new(false) };
        static UPDATES: Cell<usize> = const { Cell::new(0) };
    }

    unsafe extern "system" fn generate(count: i32, ids: *mut u32) {
        for i in 0..count {
            unsafe {
                *ids.add(i as usize) = i as u32 + 1;
            }
        }
    }
    unsafe extern "system" fn delete(_: i32, _: *const u32) {}
    unsafe extern "system" fn bind(_: u32, _: u32) {}
    unsafe extern "system" fn allocate(_: u32, _: isize, _: *const c_void, _: u32) {}
    unsafe extern "system" fn sub_data(_: u32, _: isize, _: isize, _: *const c_void) {
        UPDATES.with(|n| n.set(n.get() + 1));
        if FAIL_UPDATE.with(Cell::get) {
            ERROR.with(|e| e.set(0x0505));
        }
    }
    unsafe extern "system" fn attach(_: u32, _: u32, _: u32) {}
    unsafe extern "system" fn active(_: u32) {}
    unsafe extern "system" fn integer(key: u32, value: *mut i32) {
        unsafe {
            *value = if key == MAX_TEXTURE_BUFFER_SIZE {
                65536
            } else {
                TEXTURE0 as i32
            };
        }
    }
    unsafe extern "system" fn error() -> u32 {
        ERROR.with(|e| e.replace(0))
    }

    #[test]
    fn cluster_update_rejects_size_changes_and_recovers_from_device_failure() {
        let api = GlClusterApi {
            gen_buffers: generate,
            delete_buffers: delete,
            bind_buffer: bind,
            buffer_data: allocate,
            buffer_sub_data: sub_data,
            gen_textures: generate,
            delete_textures: delete,
            bind_texture: bind,
            tex_buffer: attach,
            active_texture: active,
            get_integer: integer,
            get_error: error,
        };
        let frame = ClusteredLightFrame::build([0.; 3], 1., [1; 3], &[], &[]).unwrap();
        let moved = ClusteredLightFrame::build([2.; 3], 1., [1; 3], &[], &[]).unwrap();
        let bigger = ClusteredLightFrame::build([0.; 3], 1., [2; 3], &[], &[]).unwrap();
        assert!(unsafe { GlClusteredLights::with_budget(api, &frame, 1) }.is_err());
        let capture = crate::GlTransferCapture::start().unwrap();
        let mut gpu = unsafe { GlClusteredLights::new(api, &frame).unwrap() };
        let stats = capture.finish();
        assert_eq!(stats.calls, [0, 0, 0, 1]);
        assert_eq!(stats.bytes[3], gpu.bytes() as u64);
        UPDATES.with(|n| n.set(0));
        assert!(gpu.update(&bigger).is_err());
        assert_eq!(UPDATES.with(Cell::get), 0);
        assert!(gpu.bind().is_ok());
        FAIL_UPDATE.with(|f| f.set(true));
        assert!(gpu.update(&moved).is_err());
        assert!(gpu.bind().is_err());
        assert_eq!(gpu.layout(), frame.layout());
        FAIL_UPDATE.with(|f| f.set(false));
        gpu.update(&moved).unwrap();
        assert!(gpu.bind().is_ok());
        assert_eq!(gpu.layout(), moved.layout());
    }
}
