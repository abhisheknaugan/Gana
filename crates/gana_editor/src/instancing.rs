//! Optional instanced draws for the Windows compatibility preview.
use crate::{mesh_buffer::Run, native::*};
use gana_core::{Affine, Material, MeshAsset};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ffi::c_void,
};

const ARRAY: u32 = 0x8892;
const ELEMENT: u32 = 0x8893;
const STRIDE: i32 = 100;
const CACHE_BUDGET: usize = 32 * 1024 * 1024;
pub type BatchKey = (u64, Option<[u32; 9]>, usize, bool);
pub const MAX_INSTANCES: usize = 65_535;
type Gen = unsafe extern "system" fn(i32, *mut u32);
type Delete = unsafe extern "system" fn(i32, *const u32);
type Bind = unsafe extern "system" fn(u32, u32);
type Data = unsafe extern "system" fn(u32, isize, *const c_void, u32);
type SubData = unsafe extern "system" fn(u32, isize, isize, *const c_void);
type Size = unsafe extern "system" fn(u32, u32, *mut i32);
type Pointer = unsafe extern "system" fn(u32, i32, u32, u8, i32, *const c_void);
type Enable = unsafe extern "system" fn(u32);
type Divisor = unsafe extern "system" fn(u32, u32);
type Draw = unsafe extern "system" fn(u32, i32, u32, *const c_void, i32);

#[derive(Clone, Copy)]
struct Api {
    gen: Gen,
    delete: Delete,
    bind: Bind,
    data: Data,
    sub_data: SubData,
    size: Size,
    pointer: Pointer,
    enable: Enable,
    disable: Enable,
    divisor: Divisor,
    draw: Draw,
}

unsafe fn load() -> Option<Api> {
    let mut attributes = 0;
    glGetIntegerv(0x8869, &mut attributes);
    if attributes < 10 {
        return None;
    }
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
        delete: proc!("glDeleteBuffers", Delete),
        bind: proc!("glBindBuffer", Bind),
        data: proc!("glBufferData", Data),
        sub_data: proc!("glBufferSubData", SubData),
        size: proc!("glGetBufferParameteriv", Size),
        pointer: proc!("glVertexAttribPointer", Pointer),
        enable: proc!("glEnableVertexAttribArray", Enable),
        disable: proc!("glDisableVertexAttribArray", Enable),
        divisor: proc!("glVertexAttribDivisor", Divisor),
        draw: proc!("glDrawElementsInstanced", Draw),
    })
}

#[derive(Default)]
struct State {
    api: Option<Option<Api>>,
    batches: HashMap<BatchKey, Batch>,
    clock: u64,
}
struct Batch {
    buffer: u32,
    worlds: Vec<Affine>,
    used: u64,
}
thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    static OFF: Cell<bool> = const { Cell::new(false) };
    static DRAWS: Cell<usize> = const { Cell::new(0) };
    static SHADOW_DRAWS: Cell<usize> = const { Cell::new(0) };
    static STATS: Cell<(usize, usize, usize)> = const { Cell::new((0, 0, 0)) };
    static FRAME: Cell<FrameStats> = const { Cell::new(FrameStats {
        draws: 0, instances: 0, shadow_draws: 0, shadow_instances: 0,
    }) };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
    pub draws: usize,
    pub instances: usize,
    pub shadow_draws: usize,
    pub shadow_instances: usize,
}

pub fn begin_frame() {
    FRAME.set(FrameStats::default());
}

pub fn frame_stats() -> FrameStats {
    FRAME.get()
}
pub fn cached_buffers() -> usize {
    STATE.with(|state| state.borrow().batches.len())
}

/// Release instance buffers whose source meshes no longer belong to the scene.
pub fn retain(ids: &HashSet<u64>) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let api = state.api.flatten();
        state.batches.retain(|key, batch| {
            if ids.contains(&key.0) {
                true
            } else {
                if let Some(api) = api {
                    unsafe { (api.delete)(1, &batch.buffer) };
                }
                false
            }
        });
    });
}

pub fn force_off(off: bool) {
    OFF.set(off);
}
pub fn draw_count() -> usize {
    DRAWS.get()
}
pub fn cache_stats() -> (usize, usize, usize) {
    STATS.get()
}
pub fn shadow_draw_count() -> usize {
    SHADOW_DRAWS.get()
}
pub fn begin_shadow_pass() {
    SHADOW_DRAWS.set(0);
}
pub fn draw_shadow(mesh: [u32; 2], instances: u32, run: Run, count: usize) {
    draw(mesh, instances, run, count);
    SHADOW_DRAWS.set(SHADOW_DRAWS.get() + 1);
    let mut frame = FRAME.get();
    frame.shadow_draws += 1;
    frame.shadow_instances += count;
    FRAME.set(frame);
}

fn changed_ranges(old: &[Affine], new: &[Affine]) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut i = 0;
    while i < old.len().min(new.len()) {
        if old[i] == new[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < old.len().min(new.len()) && old[i] != new[i] {
            i += 1;
        }
        ranges.push(start..i);
    }
    ranges
}

fn pack(worlds: &[Affine]) -> Option<Vec<f32>> {
    let mut data = Vec::with_capacity(worlds.len() * 25);
    for &world in worlds {
        let normal = world.normal_transform()?;
        data.extend(world.matrix());
        data.extend(normal.basis.into_iter().flatten());
    }
    Some(data)
}

/// Preserve first-seen order and allocate member lists only for repeated meshes.
#[cfg(test)]
pub fn groups<'a>(
    objects: impl Iterator<Item = (usize, &'a MeshAsset)>,
) -> Vec<(&'a MeshAsset, Vec<usize>)> {
    material_groups(objects.map(|(index, asset)| (index, asset, None)))
}

/// Group only instances sharing both a mesh and the same material override.
pub fn material_groups<'a>(
    objects: impl Iterator<Item = (usize, &'a MeshAsset, Option<Material>)>,
) -> Vec<(&'a MeshAsset, Vec<usize>)> {
    let mut lookup = HashMap::<(u64, Option<[u32; 9]>), usize>::new();
    let mut groups: Vec<(&MeshAsset, usize, Vec<usize>)> = Vec::new();
    for (index, asset, material) in objects {
        let key = (
            asset.id,
            material.map(|m| m.all_factors().map(f32::to_bits)),
        );
        if let Some(&group) = lookup.get(&key) {
            let (_, first, members): &mut (&MeshAsset, usize, Vec<usize>) = &mut groups[group];
            if members.is_empty() {
                members.push(*first);
            }
            members.push(index);
        } else {
            lookup.insert(key, groups.len());
            groups.push((asset, index, Vec::new()));
        }
    }
    groups
        .into_iter()
        .filter_map(|(asset, _, members)| (!members.is_empty()).then_some((asset, members)))
        .collect()
}

/// Reuse unchanged instance data, or upload model and normal matrices.
pub fn upload(key: BatchKey, worlds: &[Affine]) -> Option<u32> {
    if OFF.get() || worlds.len() < 2 || worlds.len() > MAX_INSTANCES {
        return None;
    }
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let api = (*state.api.get_or_insert_with(|| unsafe { load() }))?;
        state.clock = state.clock.wrapping_add(1);
        let now = state.clock;
        if let Some(batch) = state.batches.get_mut(&key) {
            if batch.worlds == worlds {
                batch.used = now;
                let (uploads, hits, partial) = STATS.get();
                STATS.set((uploads, hits + 1, partial));
                return Some(batch.buffer);
            }
            if batch.worlds.len() == worlds.len() {
                let ranges = changed_ranges(&batch.worlds, worlds);
                let count: usize = ranges.iter().map(|r| r.len()).sum();
                if ranges.len() <= 16 && count <= (worlds.len() / 4).max(1) {
                    let updates: Option<Vec<_>> = ranges
                        .iter()
                        .map(|r| Some((r.start, pack(&worlds[r.clone()])?)))
                        .collect();
                    let updates = updates?;
                    unsafe {
                        (api.bind)(ARRAY, batch.buffer);
                        for (start, data) in &updates {
                            (api.sub_data)(
                                ARRAY,
                                (start * STRIDE as usize) as isize,
                                std::mem::size_of_val(data.as_slice()) as isize,
                                data.as_ptr().cast(),
                            );
                        }
                        (api.bind)(ARRAY, 0);
                    }
                    batch.worlds.copy_from_slice(worlds);
                    let (uploads, hits, partial) = STATS.get();
                    STATS.set((uploads, hits, partial + 1));
                    return Some(batch.buffer);
                }
            }
        }
        let data = pack(worlds)?;
        let bytes = data.len() * std::mem::size_of::<f32>();
        let mut size = 0;
        let mut buffer = state.batches.remove(&key).map_or(0, |batch| batch.buffer);
        while state
            .batches
            .values()
            .map(|b| b.worlds.len() * STRIDE as usize)
            .sum::<usize>()
            + bytes
            > CACHE_BUDGET
        {
            let oldest = *state.batches.iter().min_by_key(|(_, b)| b.used)?.0;
            let old = state.batches.remove(&oldest)?;
            unsafe {
                (api.delete)(1, &old.buffer);
            }
        }
        unsafe {
            if buffer == 0 {
                (api.gen)(1, &mut buffer);
            }
            if buffer == 0 {
                return None;
            }
            (api.bind)(ARRAY, buffer);
            (api.data)(ARRAY, bytes as isize, data.as_ptr().cast(), 0x88e8);
            (api.size)(ARRAY, 0x8764, &mut size);
            (api.bind)(ARRAY, 0);
        }
        if size != bytes as i32 {
            unsafe {
                (api.delete)(1, &buffer);
            }
            return None;
        }
        state.batches.insert(
            key,
            Batch {
                buffer,
                worlds: worlds.to_vec(),
                used: now,
            },
        );
        let (uploads, hits, partial) = STATS.get();
        STATS.set((uploads + 1, hits, partial));
        Some(buffer)
    })
}

/// The instanced preview shader must be bound before drawing.
pub fn draw(mesh: [u32; 2], instances: u32, run: Run, count: usize) {
    STATE.with(|state| {
        let state = state.borrow();
        let api = state.api.flatten().unwrap();
        unsafe {
            (api.bind)(ARRAY, mesh[0]);
            for (index, size, offset) in [(0, 3, 0usize), (1, 3, 12), (2, 2, 24)] {
                (api.enable)(index);
                (api.pointer)(index, size, 0x1406, 0, 32, offset as *const c_void);
            }
            (api.bind)(ARRAY, instances);
            for (index, size, offset) in [
                (3, 4, 0usize),
                (4, 4, 16),
                (5, 4, 32),
                (6, 4, 48),
                (7, 3, 64),
                (8, 3, 76),
                (9, 3, 88),
            ] {
                (api.enable)(index);
                (api.pointer)(index, size, 0x1406, 0, STRIDE, offset as *const c_void);
                (api.divisor)(index, 1);
            }
            (api.bind)(ELEMENT, mesh[1]);
            (api.draw)(
                0x0004,
                run.count,
                0x1405,
                (run.first as usize * 4) as *const c_void,
                count as i32,
            );
            for index in 0..10 {
                if index >= 3 {
                    (api.divisor)(index, 0);
                }
                (api.disable)(index);
            }
            (api.bind)(ARRAY, 0);
            (api.bind)(ELEMENT, 0);
        }
        DRAWS.set(DRAWS.get() + 1);
        let mut frame = FRAME.get();
        frame.draws += 1;
        frame.instances += count;
        FRAME.set(frame);
    });
}

pub fn shutdown() {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        if let Some(api) = state.api.flatten() {
            for batch in state.batches.values() {
                unsafe {
                    (api.delete)(1, &batch.buffer);
                }
            }
        }
        *state = State::default();
        DRAWS.set(0);
        SHADOW_DRAWS.set(0);
        STATS.set((0, 0, 0));
        begin_frame();
        OFF.set(false);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::Mesh;

    #[test]
    fn material_overrides_split_instance_groups_and_cache_keys() {
        let asset = MeshAsset::new(
            "Triangle".into(),
            Mesh::new(
                vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
                vec![[0, 1, 2]],
            )
            .unwrap(),
        )
        .unwrap();
        let red = Material {
            base_color: [1., 0., 0., 1.],
            ..Default::default()
        };
        let blue = Material {
            base_color: [0., 0., 1., 1.],
            ..Default::default()
        };
        let groups = material_groups(
            [
                (0, &asset, Some(red)),
                (1, &asset, Some(blue)),
                (2, &asset, Some(red)),
                (3, &asset, None),
                (4, &asset, Some(blue)),
            ]
            .into_iter(),
        );
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].1, [0, 2]);
        assert_eq!(groups[1].1, [1, 4]);
        assert_ne!(
            Some(red.all_factors().map(f32::to_bits)),
            Some(blue.all_factors().map(f32::to_bits))
        );
    }

    #[test]
    fn changed_ranges_coalesce_adjacent_transforms() {
        let old = vec![Affine::default(); 8];
        let mut new = old.clone();
        for i in [1, 2, 5, 7] {
            new[i].translation[0] = 1.;
        }
        assert_eq!(changed_ranges(&old, &new), vec![1..3, 5..6, 7..8]);
        assert!(pack(&new).is_some());
        new[0].basis[0] = [0.; 3];
        assert!(pack(&new).is_none());
    }

    #[test]
    fn groups_only_repeated_assets_in_first_seen_order() {
        let asset = |size| {
            MeshAsset::new(
                "Triangle".into(),
                Mesh::new(
                    vec![[0., 0., 0.], [size, 0., 0.], [0., 1., 0.]],
                    vec![[0, 1, 2]],
                )
                .unwrap(),
            )
            .unwrap()
        };
        let a = asset(1.);
        let b = asset(2.);
        let c = asset(3.);
        let groups = groups([(0, &a), (1, &b), (2, &c), (3, &b), (4, &a)].into_iter());
        assert_eq!(groups.len(), 2);
        assert_eq!(
            (groups[0].0.id, groups[0].1.as_slice()),
            (a.id, &[0, 4][..])
        );
        assert_eq!(
            (groups[1].0.id, groups[1].1.as_slice()),
            (b.id, &[1, 3][..])
        );
    }
}
