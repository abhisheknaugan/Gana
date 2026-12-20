//! Compatibility-profile vertex buffers for the Windows mesh preview.
use crate::native::*;
use gana_core::{Mesh, Scene};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ffi::c_void,
    sync::Arc,
};

const ARRAY_BUFFER: u32 = 0x8892;
const FLOAT: u32 = 0x1406;
const BUDGET: usize = 128 * 1024 * 1024;
type Gen = unsafe extern "system" fn(i32, *mut u32);
type Bind = unsafe extern "system" fn(u32, u32);
type Data = unsafe extern "system" fn(u32, isize, *const c_void, u32);
type Delete = unsafe extern "system" fn(i32, *const u32);
type Size = unsafe extern "system" fn(u32, u32, *mut i32);

#[derive(Clone, Copy)]
struct Api {
    gen: Gen,
    bind: Bind,
    data: Data,
    delete: Delete,
    size: Size,
}

unsafe fn load() -> Option<Api> {
    macro_rules! proc {
        ($name:literal, $ty:ty) => {{
            let p = wglGetProcAddress(concat!($name, "\0").as_ptr());
            if p.is_null() || p as usize <= 3 || p as usize == usize::MAX {
                return None;
            }
            std::mem::transmute::<*const c_void, $ty>(p)
        }};
    }
    Some(Api {
        gen: proc!("glGenBuffers", Gen),
        bind: proc!("glBindBuffer", Bind),
        data: proc!("glBufferData", Data),
        delete: proc!("glDeleteBuffers", Delete),
        size: proc!("glGetBufferParameteriv", Size),
    })
}

#[derive(Clone, Copy, Debug)]
pub struct Run {
    pub slot: Option<u32>,
    pub first: i32,
    pub count: i32,
}

fn stream(mesh: &Mesh) -> (Vec<[f32; 8]>, Vec<Run>) {
    let mut vertices = Vec::with_capacity(mesh.triangles().len() * 3);
    let mut runs: Vec<Run> = Vec::new();
    for (i, tri) in mesh.triangles().iter().enumerate() {
        let slot = mesh.triangle_materials().get(i).copied();
        if runs.last().is_none_or(|r| r.slot != slot) {
            runs.push(Run {
                slot,
                first: vertices.len() as i32,
                count: 0,
            });
        }
        runs.last_mut().unwrap().count += 3;
        for &index in tri {
            let index = index as usize;
            let p = mesh.vertices()[index];
            let n = mesh
                .vertex_normals()
                .get(index)
                .copied()
                .filter(|n| *n != [0.; 3])
                .unwrap_or_else(|| mesh.face_normals()[i]);
            let uv = mesh.texcoords().get(index).copied().unwrap_or([0.; 2]);
            vertices.push([p[0], p[1], p[2], n[0], n[1], n[2], uv[0], uv[1]]);
        }
    }
    (vertices, runs)
}

struct Buffer {
    name: u32,
    bytes: usize,
    used: u64,
    runs: Arc<[Run]>,
}

#[derive(Default)]
struct Cache {
    api: Option<Option<Api>>,
    buffers: HashMap<u64, Buffer>,
    failed: HashSet<u64>,
    clock: u64,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
    static IMMEDIATE: Cell<bool> = const { Cell::new(false) };
    static DRAWS: Cell<usize> = const { Cell::new(0) };
}

pub fn prepare(id: u64, mesh: &Mesh) -> Option<(u32, Arc<[Run]>)> {
    if IMMEDIATE.get() {
        return None;
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let api = (*cache.api.get_or_insert_with(|| unsafe { load() }))?;
        cache.clock = cache.clock.wrapping_add(1);
        let now = cache.clock;
        if let Some(buffer) = cache.buffers.get_mut(&id) {
            buffer.used = now;
            return Some((buffer.name, buffer.runs.clone()));
        }
        if cache.failed.contains(&id) {
            return None;
        }
        let (vertices, runs) = stream(mesh);
        let bytes = std::mem::size_of_val(vertices.as_slice());
        if bytes > BUDGET {
            cache.failed.insert(id);
            return None;
        }
        let mut name = 0;
        let mut size = 0;
        unsafe {
            (api.gen)(1, &mut name);
            if name != 0 {
                (api.bind)(ARRAY_BUFFER, name);
                (api.data)(
                    ARRAY_BUFFER,
                    bytes as isize,
                    vertices.as_ptr().cast(),
                    0x88e4,
                );
                (api.size)(ARRAY_BUFFER, 0x8764, &mut size);
                (api.bind)(ARRAY_BUFFER, 0);
            }
        }
        if name == 0 || size != bytes as i32 {
            if name != 0 {
                unsafe {
                    (api.delete)(1, &name);
                }
            }
            cache.failed.insert(id);
            return None;
        }
        while cache.buffers.values().map(|b| b.bytes).sum::<usize>() + bytes > BUDGET {
            let oldest = *cache.buffers.iter().min_by_key(|(_, b)| b.used).unwrap().0;
            let buffer = cache.buffers.remove(&oldest).unwrap();
            unsafe {
                (api.delete)(1, &buffer.name);
            }
        }
        let runs: Arc<[Run]> = runs.into();
        cache.buffers.insert(
            id,
            Buffer {
                name,
                bytes,
                used: now,
                runs: runs.clone(),
            },
        );
        Some((name, runs))
    })
}

/// Draw one material run with the compatibility shader already bound.
pub fn draw(name: u32, run: Run) {
    DRAWS.set(DRAWS.get() + 1);
    CACHE.with(|cache| {
        let cache = cache.borrow();
        let api = cache.api.flatten().unwrap();
        unsafe {
            (api.bind)(ARRAY_BUFFER, name);
            glEnableClientState(0x8074);
            glEnableClientState(0x8075);
            glEnableClientState(0x8078);
            glVertexPointer(3, FLOAT, 32, std::ptr::null());
            glNormalPointer(FLOAT, 32, 12usize as *const c_void);
            glTexCoordPointer(2, FLOAT, 32, 24usize as *const c_void);
            glDrawArrays(0x0004, run.first, run.count);
            glDisableClientState(0x8078);
            glDisableClientState(0x8075);
            glDisableClientState(0x8074);
            (api.bind)(ARRAY_BUFFER, 0);
        }
    });
}

pub fn force_immediate(value: bool) {
    IMMEDIATE.set(value);
}

pub fn draw_count() -> usize {
    DRAWS.get()
}

pub fn retain(scene: &Scene) {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let ids: HashSet<_> = scene.assets.iter().map(|a| a.id).collect();
        let api = cache.api.flatten();
        cache.buffers.retain(|id, b| {
            if ids.contains(id) {
                true
            } else {
                if let Some(api) = api {
                    unsafe {
                        (api.delete)(1, &b.name);
                    }
                }
                false
            }
        });
        cache.failed.retain(|id| ids.contains(id));
    });
}

pub fn shutdown() {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(api) = cache.api.flatten() {
            for buffer in cache.buffers.values() {
                unsafe {
                    (api.delete)(1, &buffer.name);
                }
            }
        }
        *cache = Cache::default();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stream_preserves_flat_normals_and_material_runs() {
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            vec![[0, 1, 2], [0, 3, 1]],
        )
        .unwrap()
        .with_materials(vec![Default::default(), Default::default()], vec![0, 1])
        .unwrap();
        let (vertices, runs) = stream(&mesh);
        assert_eq!(vertices.len(), 6);
        assert_eq!(runs.len(), 2);
        assert_eq!(
            (runs[1].slot, runs[1].first, runs[1].count),
            (Some(1), 3, 3)
        );
        assert_eq!(&vertices[0][3..6], &mesh.face_normals()[0]);
        assert_eq!(&vertices[3][3..6], &mesh.face_normals()[1]);
    }
}
