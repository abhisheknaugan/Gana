//! OpenGL storage for indexed runtime meshes.
use crate::{
    gl_transfer::measure_transfer, GlInstanceApi, GlTransferKind, MeshDrawData, MeshDrawRange,
};
use std::{collections::BTreeMap, marker::PhantomData, rc::Rc};

const COPY_WRITE: u32 = 0x8f37;
const STATIC_DRAW: u32 = 0x88e4;

struct MeshBuffers {
    revision: u64,
    vertex: u32,
    index: u32,
    bytes: usize,
    ranges: Vec<MeshDrawRange>,
}

/// Owns mesh buffers on the context thread. Replace is transactional.
pub struct GlMeshDevice {
    api: GlInstanceApi,
    meshes: BTreeMap<u64, MeshBuffers>,
    bytes: usize,
    budget: usize,
    _thread: PhantomData<Rc<()>>,
}

impl GlMeshDevice {
    /// # Safety
    /// Functions must belong to the current context, which must remain current
    /// on this thread during operations and destruction.
    pub unsafe fn new(api: GlInstanceApi, budget: usize) -> Self {
        Self {
            api,
            meshes: BTreeMap::new(),
            bytes: 0,
            budget,
            _thread: PhantomData,
        }
    }

    pub(crate) fn revision(&self, mesh: u64) -> Option<u64> {
        self.meshes.get(&mesh).map(|m| m.revision)
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn budget(&self) -> usize {
        self.budget
    }

    /// Change the payload budget without evicting buffers implicitly.
    pub fn set_budget(&mut self, budget: usize) -> Result<(), String> {
        if self.bytes > budget {
            return Err("Resident mesh buffers exceed the new budget".into());
        }
        self.budget = budget;
        Ok(())
    }

    /// Names are valid until replacement or removal.
    pub fn buffers(&self, mesh: u64) -> Option<(u32, u32, &[MeshDrawRange])> {
        self.meshes
            .get(&mesh)
            .map(|m| (m.vertex, m.index, m.ranges.as_slice()))
    }

    fn check(&self) -> Result<(), String> {
        let error = unsafe { (self.api.get_error)() };
        if error == 0 {
            Ok(())
        } else {
            Err(format!("OpenGL mesh error 0x{error:04x}"))
        }
    }

    fn delete(&self, names: [u32; 2]) {
        for name in names {
            if name != 0 {
                unsafe { (self.api.delete_buffers)(1, &name) };
            }
        }
    }

    pub fn upload(&mut self, mesh: u64, data: &MeshDrawData) -> Result<(), String> {
        self.check()?;
        let vb = std::mem::size_of_val(data.vertices());
        let ib = std::mem::size_of_val(data.indices());
        let bytes = vb
            .checked_add(ib)
            .filter(|n| *n <= isize::MAX as usize)
            .ok_or("Mesh buffer size overflow")?;
        let old = self.meshes.get(&mesh).map_or(0, |m| m.bytes);
        let total = (self.bytes - old)
            .checked_add(bytes)
            .filter(|n| *n <= self.budget)
            .ok_or("Mesh device budget exceeded")?;
        let mut names = [0; 2];
        unsafe {
            (self.api.gen_buffers)(2, names.as_mut_ptr());
        }
        if names.contains(&0) {
            self.delete(names);
            return Err("OpenGL failed to create mesh buffers".into());
        }
        measure_transfer(GlTransferKind::Mesh, bytes, || unsafe {
            (self.api.bind_buffer)(COPY_WRITE, names[0]);
            (self.api.buffer_data)(
                COPY_WRITE,
                vb as isize,
                data.vertices().as_ptr().cast(),
                STATIC_DRAW,
            );
            (self.api.bind_buffer)(COPY_WRITE, names[1]);
            (self.api.buffer_data)(
                COPY_WRITE,
                ib as isize,
                data.indices().as_ptr().cast(),
                STATIC_DRAW,
            );
            (self.api.bind_buffer)(COPY_WRITE, 0);
        });
        if let Err(error) = self.check() {
            self.delete(names);
            return Err(error);
        }
        if let Some(old) = self.meshes.insert(
            mesh,
            MeshBuffers {
                revision: crate::gl_resource_revision(),
                vertex: names[0],
                index: names[1],
                bytes,
                ranges: data.ranges().to_vec(),
            },
        ) {
            self.delete([old.vertex, old.index]);
        }
        self.bytes = total;
        Ok(())
    }

    pub fn remove(&mut self, mesh: u64) {
        if let Some(old) = self.meshes.remove(&mesh) {
            self.delete([old.vertex, old.index]);
            self.bytes -= old.bytes;
        }
    }
}

impl Drop for GlMeshDevice {
    fn drop(&mut self) {
        for m in self.meshes.values() {
            self.delete([m.vertex, m.index]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::Mesh;
    use std::{cell::RefCell, ffi::c_void};

    #[derive(Default)]
    struct Mock {
        next: u32,
        error: u32,
        fail: bool,
        live: Vec<u32>,
    }
    thread_local! { static GL: RefCell<Mock> = RefCell::new(Mock::default()); }
    unsafe extern "system" fn gen(n: i32, p: *mut u32) {
        GL.with(|s| {
            let mut s = s.borrow_mut();
            for i in 0..n {
                s.next += 1;
                let name = s.next;
                s.live.push(name);
                unsafe {
                    *p.add(i as usize) = name;
                }
            }
        });
    }
    unsafe extern "system" fn delete(n: i32, p: *const u32) {
        GL.with(|s| {
            for i in 0..n {
                let name = unsafe { *p.add(i as usize) };
                s.borrow_mut().live.retain(|v| *v != name);
            }
        });
    }
    unsafe extern "system" fn bind(_: u32, _: u32) {}
    unsafe extern "system" fn data(_: u32, _: isize, _: *const c_void, _: u32) {
        GL.with(|s| {
            let mut s = s.borrow_mut();
            if s.fail {
                s.error = 0x0505;
            }
        });
    }
    unsafe extern "system" fn sub(_: u32, _: isize, _: isize, _: *const c_void) {}
    unsafe extern "system" fn copy(_: u32, _: u32, _: isize, _: isize, _: isize) {}
    unsafe extern "system" fn error() -> u32 {
        GL.with(|s| std::mem::take(&mut s.borrow_mut().error))
    }

    #[test]
    fn replacement_failure_retains_mesh_and_budget() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlInstanceApi {
            gen_buffers: gen,
            delete_buffers: delete,
            bind_buffer: bind,
            buffer_data: data,
            buffer_sub_data: sub,
            copy_buffer_sub_data: copy,
            get_error: error,
        };
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let data = MeshDrawData::from_mesh(&mesh).unwrap();
        let mut device = unsafe { GlMeshDevice::new(api, 1024) };
        let capture = crate::GlTransferCapture::start().unwrap();
        device.upload(1, &data).unwrap();
        let first = device.buffers(1).unwrap().0;
        let bytes = device.bytes();
        GL.with(|s| s.borrow_mut().fail = true);
        assert!(device.upload(1, &data).is_err());
        let stats = capture.finish();
        assert_eq!(stats.calls, [2, 0, 0, 0]);
        assert_eq!(stats.bytes[0], 2 * bytes as u64);
        assert_eq!(device.buffers(1).unwrap().0, first);
        assert_eq!(device.bytes(), bytes);
        GL.with(|s| assert_eq!(s.borrow().live.len(), 2));
        device.remove(1);
        device.remove(1);
        assert_eq!(device.bytes(), 0);
        GL.with(|s| assert!(s.borrow().live.is_empty()));
    }
}
