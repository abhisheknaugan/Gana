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
const ELEMENT_BUFFER: u32 = 0x8893;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub slot: Option<u32>,
    pub first: i32,
    pub count: i32,
}

fn stream(mesh: &Mesh) -> (Vec<[f32; 8]>, Vec<u32>, Vec<Run>) {
    // A complete vertex-normal stream needs no per-corner normal splitting.
    // Keep sparse meshes on the original path to avoid uploading unused vertices.
    let normals = mesh.vertex_normals();
    if normals.len() == mesh.vertices().len()
        && mesh.vertices().len() <= mesh.triangles().len().saturating_mul(3)
        && normals.iter().all(|n| *n != [0.; 3])
    {
        let vertices = mesh
            .vertices()
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let n = normals[i];
                let uv = mesh.texcoords().get(i).copied().unwrap_or([0.; 2]);
                [p[0], p[1], p[2], n[0], n[1], n[2], uv[0], uv[1]]
            })
            .collect();
        let mut indices = Vec::with_capacity(mesh.triangles().len() * 3);
        let mut runs: Vec<Run> = Vec::new();
        for (i, tri) in mesh.triangles().iter().enumerate() {
            let slot = mesh.triangle_materials().get(i).copied();
            if runs.last().is_none_or(|r| r.slot != slot) {
                runs.push(Run {
                    slot,
                    first: indices.len() as i32,
                    count: 0,
                });
            }
            runs.last_mut().unwrap().count += 3;
            indices.extend_from_slice(tri);
        }
        return (vertices, indices, runs);
    }
    stream_split_normals(mesh)
}

fn stream_split_normals(mesh: &Mesh) -> (Vec<[f32; 8]>, Vec<u32>, Vec<Run>) {
    let mut vertices = Vec::new();
    let mut indices = Vec::with_capacity(mesh.triangles().len() * 3);
    let mut lookup = HashMap::<(u32, [u32; 3]), u32>::new();
    let mut runs: Vec<Run> = Vec::new();
    for (i, tri) in mesh.triangles().iter().enumerate() {
        let slot = mesh.triangle_materials().get(i).copied();
        if runs.last().is_none_or(|r| r.slot != slot) {
            runs.push(Run {
                slot,
                first: indices.len() as i32,
                count: 0,
            });
        }
        runs.last_mut().unwrap().count += 3;
        for &index in tri {
            let source = index;
            let index = source as usize;
            let n = mesh
                .vertex_normals()
                .get(index)
                .copied()
                .filter(|n| *n != [0.; 3])
                .unwrap_or_else(|| mesh.face_normals()[i]);
            let key = (source, n.map(f32::to_bits));
            let vertex = *lookup.entry(key).or_insert_with(|| {
                let p = mesh.vertices()[index];
                let uv = mesh.texcoords().get(index).copied().unwrap_or([0.; 2]);
                let result = vertices.len() as u32;
                vertices.push([p[0], p[1], p[2], n[0], n[1], n[2], uv[0], uv[1]]);
                result
            });
            indices.push(vertex);
        }
    }
    (vertices, indices, runs)
}

struct Buffer {
    names: [u32; 2],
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

pub fn prepare(id: u64, mesh: &Mesh) -> Option<([u32; 2], Arc<[Run]>)> {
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
            return Some((buffer.names, buffer.runs.clone()));
        }
        if cache.failed.contains(&id) {
            return None;
        }
        let (vertices, indices, runs) = stream(mesh);
        let vertex_bytes = std::mem::size_of_val(vertices.as_slice());
        let index_bytes = std::mem::size_of_val(indices.as_slice());
        let bytes = vertex_bytes + index_bytes;
        if bytes > BUDGET {
            cache.failed.insert(id);
            return None;
        }
        let mut names = [0; 2];
        let mut sizes = [0; 2];
        unsafe {
            (api.gen)(2, names.as_mut_ptr());
            if !names.contains(&0) {
                for (i, (target, bytes, data)) in [
                    (ARRAY_BUFFER, vertex_bytes, vertices.as_ptr().cast()),
                    (ELEMENT_BUFFER, index_bytes, indices.as_ptr().cast()),
                ]
                .into_iter()
                .enumerate()
                {
                    (api.bind)(target, names[i]);
                    (api.data)(target, bytes as isize, data, 0x88e4);
                    (api.size)(target, 0x8764, &mut sizes[i]);
                    (api.bind)(target, 0);
                }
            }
        }
        if names.contains(&0) || sizes != [vertex_bytes as i32, index_bytes as i32] {
            unsafe {
                (api.delete)(2, names.as_ptr());
            }
            cache.failed.insert(id);
            return None;
        }
        while cache.buffers.values().map(|b| b.bytes).sum::<usize>() + bytes > BUDGET {
            let oldest = *cache.buffers.iter().min_by_key(|(_, b)| b.used).unwrap().0;
            let buffer = cache.buffers.remove(&oldest).unwrap();
            unsafe {
                (api.delete)(2, buffer.names.as_ptr());
            }
        }
        let runs: Arc<[Run]> = runs.into();
        cache.buffers.insert(
            id,
            Buffer {
                names,
                bytes,
                used: now,
                runs: runs.clone(),
            },
        );
        Some((names, runs))
    })
}

/// Refresh an existing preview buffer in place. Static assets keep their
/// content-addressed buffers and never use this path.
pub fn update_dynamic(id: u64, mesh: &Mesh) {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let Some(api) = cache.api.flatten() else {
            return;
        };
        let Some(buffer) = cache.buffers.get(&id) else {
            return;
        };
        let names = buffer.names;
        let old_bytes = buffer.bytes;
        let (vertices, indices, runs) = stream(mesh);
        let vertex_bytes = std::mem::size_of_val(vertices.as_slice());
        let index_bytes = std::mem::size_of_val(indices.as_slice());
        let bytes = vertex_bytes + index_bytes;
        let total = cache.buffers.values().map(|b| b.bytes).sum::<usize>();
        if total - old_bytes + bytes > BUDGET {
            cache.buffers.remove(&id);
            unsafe {
                (api.delete)(2, names.as_ptr());
            }
            return;
        }
        let mut sizes = [0; 2];
        unsafe {
            for (i, (target, size, data)) in [
                (ARRAY_BUFFER, vertex_bytes, vertices.as_ptr().cast()),
                (ELEMENT_BUFFER, index_bytes, indices.as_ptr().cast()),
            ]
            .into_iter()
            .enumerate()
            {
                (api.bind)(target, names[i]);
                (api.data)(target, size as isize, data, 0x88e8);
                (api.size)(target, 0x8764, &mut sizes[i]);
                (api.bind)(target, 0);
            }
        }
        if sizes != [vertex_bytes as i32, index_bytes as i32] {
            cache.buffers.remove(&id);
            unsafe {
                (api.delete)(2, names.as_ptr());
            }
        } else if let Some(buffer) = cache.buffers.get_mut(&id) {
            buffer.bytes = bytes;
            buffer.runs = runs.into();
        }
    });
}

/// Draw one material run with the compatibility shader already bound.
pub fn draw(names: [u32; 2], run: Run) {
    DRAWS.set(DRAWS.get() + 1);
    CACHE.with(|cache| {
        let cache = cache.borrow();
        let api = cache.api.flatten().unwrap();
        unsafe {
            (api.bind)(ARRAY_BUFFER, names[0]);
            (api.bind)(ELEMENT_BUFFER, names[1]);
            glEnableClientState(0x8074);
            glEnableClientState(0x8075);
            glEnableClientState(0x8078);
            glVertexPointer(3, FLOAT, 32, std::ptr::null());
            glNormalPointer(FLOAT, 32, 12usize as *const c_void);
            glTexCoordPointer(2, FLOAT, 32, 24usize as *const c_void);
            glDrawElements(
                0x0004,
                run.count,
                0x1405,
                (run.first as usize * 4) as *const c_void,
            );
            glDisableClientState(0x8078);
            glDisableClientState(0x8075);
            glDisableClientState(0x8074);
            (api.bind)(ARRAY_BUFFER, 0);
            (api.bind)(ELEMENT_BUFFER, 0);
        }
    });
}

pub fn force_immediate(value: bool) {
    IMMEDIATE.set(value);
}

pub fn draw_count() -> usize {
    DRAWS.get()
}

pub fn retain(scene: &Scene, extra: impl IntoIterator<Item = u64>) {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let ids: HashSet<_> = scene.assets.iter().map(|a| a.id).chain(extra).collect();
        let api = cache.api.flatten();
        cache.buffers.retain(|id, b| {
            if ids.contains(id) {
                true
            } else {
                if let Some(api) = api {
                    unsafe {
                        (api.delete)(2, b.names.as_ptr());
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
                    (api.delete)(2, buffer.names.as_ptr());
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
    fn indexed_stream_preserves_corner_attributes_and_material_runs() {
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [1., 1., 0.]],
            vec![[2, 0, 1], [2, 1, 3]],
        )
        .unwrap()
        .with_vertex_normals(vec![[0., 0., 1.]; 4])
        .unwrap()
        .with_materials(vec![gana_core::Material::default(); 2], vec![1, 0])
        .unwrap();
        let (vertices, indices, runs) = stream(&mesh);
        let (reference, reference_indices, reference_runs) = stream_split_normals(&mesh);
        let corners: Vec<_> = indices.iter().map(|&i| vertices[i as usize]).collect();
        let expected: Vec<_> = reference_indices
            .iter()
            .map(|&i| reference[i as usize])
            .collect();
        assert_eq!(corners, expected);
        assert_eq!(runs, reference_runs);

        let flat = Mesh::new(mesh.vertices().to_vec(), mesh.triangles().to_vec()).unwrap();
        assert_eq!(stream(&flat), stream_split_normals(&flat));
    }

    #[test]
    #[ignore = "manual CPU mesh stream benchmark"]
    fn benchmark_indexed_terrain_stream() {
        use std::{hint::black_box, time::Instant};
        let mesh = gana_core::HeightField::flat(257, 257, 1., 0.)
            .unwrap()
            .to_mesh()
            .unwrap();
        let start = Instant::now();
        for _ in 0..3 {
            black_box(stream_split_normals(black_box(&mesh)));
        }
        let split = start.elapsed();
        let start = Instant::now();
        for _ in 0..3 {
            black_box(stream(black_box(&mesh)));
        }
        eprintln!(
            "257 by 257 terrain, three CPU streams: split {split:?}, indexed {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn stream_preserves_flat_normals_and_material_runs() {
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            vec![[0, 1, 2], [0, 3, 1]],
        )
        .unwrap()
        .with_materials(vec![Default::default(), Default::default()], vec![0, 1])
        .unwrap();
        let (vertices, indices, runs) = stream(&mesh);
        assert_eq!(vertices.len(), 6);
        assert_eq!(indices, vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(runs.len(), 2);
        assert_eq!(
            (runs[1].slot, runs[1].first, runs[1].count),
            (Some(1), 3, 3)
        );
        assert_eq!(&vertices[0][3..6], &mesh.face_normals()[0]);
        assert_eq!(&vertices[3][3..6], &mesh.face_normals()[1]);
    }

    #[test]
    fn stream_reuses_smooth_vertices() {
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [1., 1., 0.]],
            vec![[0, 1, 2], [1, 3, 2]],
        )
        .unwrap()
        .with_vertex_normals(vec![[0., 0., 1.]; 4])
        .unwrap();
        let (vertices, indices, runs) = stream(&mesh);
        assert_eq!(vertices.len(), 4);
        assert_eq!(indices, vec![0, 1, 2, 1, 3, 2]);
        assert_eq!(runs[0].count, 6);
    }
}
