//! OpenGL instance buffers. The caller supplies functions from its current context.
use crate::{
    gl_transfer::measure_transfer, GlTransferKind, InstanceBufferDevice, InstanceBufferKey,
    INSTANCE_FLOATS,
};
use std::{collections::BTreeMap, ffi::c_void, marker::PhantomData, rc::Rc};

const COPY_READ: u32 = 0x8f36;
const COPY_WRITE: u32 = 0x8f37;
const DYNAMIC_DRAW: u32 = 0x88e8;
const STRIDE: usize = INSTANCE_FLOATS * std::mem::size_of::<f32>();

/// OpenGL 3.1 buffer entry points from the same context as the device.
#[derive(Clone, Copy)]
pub struct GlInstanceApi {
    pub gen_buffers: unsafe extern "system" fn(i32, *mut u32),
    pub delete_buffers: unsafe extern "system" fn(i32, *const u32),
    pub bind_buffer: unsafe extern "system" fn(u32, u32),
    pub buffer_data: unsafe extern "system" fn(u32, isize, *const c_void, u32),
    pub buffer_sub_data: unsafe extern "system" fn(u32, isize, isize, *const c_void),
    pub copy_buffer_sub_data: unsafe extern "system" fn(u32, u32, isize, isize, isize),
    pub get_error: unsafe extern "system" fn() -> u32,
}

struct Buffer {
    revision: u64,
    name: u32,
    length: usize,
}

/// Thread-bound OpenGL device. Buffer bindings on COPY_READ and COPY_WRITE
/// are cleared after operations. Bind the desired buffer before drawing.
pub struct GlInstanceDevice {
    api: GlInstanceApi,
    buffers: BTreeMap<InstanceBufferKey, Buffer>,
    bytes: usize,
    max_bytes: usize,
    _thread: PhantomData<Rc<()>>,
}

impl GlInstanceDevice {
    /// # Safety
    /// All functions must be valid for the current OpenGL context. That
    /// context must remain current on this thread for every operation and drop.
    pub unsafe fn new(api: GlInstanceApi, max_bytes: usize) -> Self {
        Self {
            api,
            buffers: BTreeMap::new(),
            bytes: 0,
            max_bytes,
            _thread: PhantomData,
        }
    }

    pub fn buffer(&self, key: InstanceBufferKey) -> Option<u32> {
        self.buffers.get(&key).map(|b| b.name)
    }

    pub(crate) fn revision(&self, key: InstanceBufferKey) -> Option<u64> {
        self.buffers.get(&key).map(|b| b.revision)
    }

    pub fn length(&self, key: InstanceBufferKey) -> Option<usize> {
        self.buffers.get(&key).map(|b| b.length)
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    fn check(&self) -> Result<(), String> {
        let error = unsafe { (self.api.get_error)() };
        if error == 0 {
            Ok(())
        } else {
            Err(format!("OpenGL instance buffer error 0x{error:04x}"))
        }
    }

    fn delete(&self, name: u32) {
        if name != 0 {
            unsafe { (self.api.delete_buffers)(1, &name) };
        }
    }
}

impl InstanceBufferDevice for GlInstanceDevice {
    fn resize(&mut self, key: InstanceBufferKey, length: usize) -> Result<(), String> {
        self.check()?;
        let old = self.buffers.get(&key);
        if old.is_some_and(|b| b.length == length) {
            return Ok(());
        }
        let old_bytes = old.map_or(0, |b| b.length * STRIDE);
        let bytes = length
            .checked_mul(STRIDE)
            .filter(|n| *n <= isize::MAX as usize)
            .ok_or("Instance buffer size overflow")?;
        let total = (self.bytes - old_bytes)
            .checked_add(bytes)
            .filter(|n| *n <= self.max_bytes)
            .ok_or("Instance device budget exceeded")?;
        let old_name = old.map_or(0, |b| b.name);
        let mut name = 0;
        unsafe {
            (self.api.gen_buffers)(1, &mut name);
        }
        if name == 0 {
            self.check()?;
            return Err("OpenGL failed to create instance buffer".into());
        }
        unsafe {
            (self.api.bind_buffer)(COPY_WRITE, name);
            (self.api.buffer_data)(COPY_WRITE, bytes as isize, std::ptr::null(), DYNAMIC_DRAW);
        }
        let allocated = self.check();
        if allocated.is_ok() && old_name != 0 && old_bytes.min(bytes) > 0 {
            unsafe {
                (self.api.bind_buffer)(COPY_READ, old_name);
                (self.api.copy_buffer_sub_data)(
                    COPY_READ,
                    COPY_WRITE,
                    0,
                    0,
                    old_bytes.min(bytes) as isize,
                );
            }
        }
        let copied = self.check();
        unsafe {
            (self.api.bind_buffer)(COPY_READ, 0);
            (self.api.bind_buffer)(COPY_WRITE, 0);
        }
        if let Err(error) = allocated.and(copied) {
            self.delete(name);
            return Err(error);
        }
        self.delete(old_name);
        self.buffers.insert(
            key,
            Buffer {
                name,
                length,
                revision: crate::gl_resource_revision(),
            },
        );
        self.bytes = total;
        Ok(())
    }

    fn write(&mut self, key: InstanceBufferKey, start: usize, data: &[f32]) -> Result<(), String> {
        self.check()?;
        if !data.len().is_multiple_of(INSTANCE_FLOATS) || !data.iter().all(|v| v.is_finite()) {
            return Err("Invalid instance data".into());
        }
        let buffer = self.buffers.get(&key).ok_or("Missing instance buffer")?;
        let end = start
            .checked_add(data.len() / INSTANCE_FLOATS)
            .ok_or("Instance offset overflow")?;
        if end > buffer.length {
            return Err("Instance write exceeds buffer".into());
        }
        let offset = start * STRIDE;
        let bytes = std::mem::size_of_val(data);
        measure_transfer(GlTransferKind::Instance, bytes, || unsafe {
            (self.api.bind_buffer)(COPY_WRITE, buffer.name);
            (self.api.buffer_sub_data)(
                COPY_WRITE,
                offset as isize,
                bytes as isize,
                data.as_ptr().cast(),
            );
            (self.api.bind_buffer)(COPY_WRITE, 0);
        });
        self.check()
    }

    fn remove(&mut self, key: InstanceBufferKey) -> Result<(), String> {
        self.check()?;
        if let Some(buffer) = self.buffers.remove(&key) {
            self.delete(buffer.name);
            self.bytes -= buffer.length * STRIDE;
            self.check()?;
        }
        Ok(())
    }
}

impl Drop for GlInstanceDevice {
    fn drop(&mut self) {
        for buffer in self.buffers.values() {
            self.delete(buffer.name);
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
        read: u32,
        write: u32,
        error: u32,
        fail_alloc: bool,
        buffers: BTreeMap<u32, Vec<u8>>,
    }
    thread_local! { static GL: RefCell<Mock> = RefCell::new(Mock::default()); }

    unsafe extern "system" fn gen(n: i32, out: *mut u32) {
        assert_eq!(n, 1);
        GL.with(|gl| {
            let mut gl = gl.borrow_mut();
            gl.next += 1;
            let name = gl.next;
            gl.buffers.insert(name, Vec::new());
            unsafe {
                *out = name;
            }
        });
    }
    unsafe extern "system" fn delete(n: i32, names: *const u32) {
        assert_eq!(n, 1);
        GL.with(|gl| {
            gl.borrow_mut().buffers.remove(&unsafe { *names });
        });
    }
    unsafe extern "system" fn bind(target: u32, name: u32) {
        GL.with(|gl| {
            let mut gl = gl.borrow_mut();
            if target == COPY_READ {
                gl.read = name;
            } else {
                gl.write = name;
            }
        });
    }
    unsafe extern "system" fn data(_: u32, size: isize, _: *const c_void, _: u32) {
        GL.with(|gl| {
            let mut gl = gl.borrow_mut();
            if gl.fail_alloc {
                gl.error = 0x0505;
                return;
            }
            let name = gl.write;
            gl.buffers.insert(name, vec![0; size as usize]);
        });
    }
    unsafe extern "system" fn sub(_: u32, offset: isize, size: isize, data: *const c_void) {
        GL.with(|gl| {
            let mut gl = gl.borrow_mut();
            let name = gl.write;
            let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size as usize) };
            gl.buffers.get_mut(&name).unwrap()[offset as usize..(offset + size) as usize]
                .copy_from_slice(bytes);
        });
    }
    unsafe extern "system" fn copy(_: u32, _: u32, from: isize, to: isize, size: isize) {
        GL.with(|gl| {
            let mut gl = gl.borrow_mut();
            let bytes = gl.buffers[&gl.read][from as usize..(from + size) as usize].to_vec();
            let name = gl.write;
            gl.buffers.get_mut(&name).unwrap()[to as usize..(to + size) as usize]
                .copy_from_slice(&bytes);
        });
    }
    unsafe extern "system" fn error() -> u32 {
        GL.with(|gl| std::mem::take(&mut gl.borrow_mut().error))
    }

    #[test]
    fn gl_device_preserves_buffers_on_resize_and_allocation_failure() {
        GL.with(|gl| *gl.borrow_mut() = Mock::default());
        let api = GlInstanceApi {
            gen_buffers: gen,
            delete_buffers: delete,
            bind_buffer: bind,
            buffer_data: data,
            buffer_sub_data: sub,
            copy_buffer_sub_data: copy,
            get_error: error,
        };
        let key = InstanceBufferKey {
            mesh: 1,
            material: None,
            mirrored: false,
            chunk: 0,
        };
        let mut device = unsafe { GlInstanceDevice::new(api, 400) };
        device.resize(key, 2).unwrap();
        let capture = crate::GlTransferCapture::start().unwrap();
        device.write(key, 1, &[3.; INSTANCE_FLOATS]).unwrap();
        device.resize(key, 3).unwrap();
        let stats = capture.finish();
        assert_eq!(stats.calls, [0, 1, 0, 0]);
        assert_eq!(stats.bytes[1], STRIDE as u64);
        let name = device.buffer(key).unwrap();
        GL.with(|gl| {
            let gl = gl.borrow();
            let bytes = &gl.buffers[&name][STRIDE..2 * STRIDE];
            assert!(bytes
                .as_chunks::<4>()
                .0
                .iter()
                .all(|v| *v == 3f32.to_ne_bytes()));
        });
        GL.with(|gl| gl.borrow_mut().fail_alloc = true);
        assert!(device.resize(key, 4).is_err());
        assert_eq!(device.buffer(key), Some(name));
        assert_eq!(device.bytes(), 3 * STRIDE);
        device.remove(key).unwrap();
        drop(device);
        GL.with(|gl| assert!(gl.borrow().buffers.is_empty()));
    }
}
