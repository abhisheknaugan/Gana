//! Optional instanced draws for the Windows compatibility preview.
use crate::{mesh_buffer::Run, native::*};
use gana_core::{Affine, MeshAsset};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::c_void,
};

const ARRAY: u32 = 0x8892;
const ELEMENT: u32 = 0x8893;
const STRIDE: i32 = 100;
pub const MAX_INSTANCES: usize = 65_535;
type Gen = unsafe extern "system" fn(i32, *mut u32);
type Delete = unsafe extern "system" fn(i32, *const u32);
type Bind = unsafe extern "system" fn(u32, u32);
type Data = unsafe extern "system" fn(u32, isize, *const c_void, u32);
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
    buffer: u32,
}
thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    static OFF: Cell<bool> = const { Cell::new(false) };
    static DRAWS: Cell<usize> = const { Cell::new(0) };
}

pub fn force_off(off: bool) {
    OFF.set(off);
}
pub fn draw_count() -> usize {
    DRAWS.get()
}

/// Preserve first-seen order and allocate member lists only for repeated meshes.
pub fn groups<'a>(
    objects: impl Iterator<Item = (usize, &'a MeshAsset)>,
) -> Vec<(&'a MeshAsset, Vec<usize>)> {
    let mut lookup = HashMap::<u64, usize>::new();
    let mut groups: Vec<(&MeshAsset, usize, Vec<usize>)> = Vec::new();
    for (index, asset) in objects {
        if let Some(&group) = lookup.get(&asset.id) {
            let (_, first, members): &mut (&MeshAsset, usize, Vec<usize>) = &mut groups[group];
            if members.is_empty() {
                members.push(*first);
            }
            members.push(index);
        } else {
            lookup.insert(asset.id, groups.len());
            groups.push((asset, index, Vec::new()));
        }
    }
    groups
        .into_iter()
        .filter_map(|(asset, _, members)| (!members.is_empty()).then_some((asset, members)))
        .collect()
}

/// Upload model and inverse-transpose normal matrices for one batch.
pub fn upload(worlds: &[Affine]) -> bool {
    if OFF.get() || worlds.len() < 2 || worlds.len() > MAX_INSTANCES {
        return false;
    }
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let Some(api) = *state.api.get_or_insert_with(|| unsafe { load() }) else {
            return false;
        };
        let mut data = Vec::<f32>::with_capacity(worlds.len() * 25);
        for &world in worlds {
            let Some(normal) = world.normal_transform() else {
                return false;
            };
            data.extend(world.matrix());
            data.extend(normal.basis.into_iter().flatten());
        }
        let bytes = data.len() * std::mem::size_of::<f32>();
        let mut size = 0;
        unsafe {
            if state.buffer == 0 {
                (api.gen)(1, &mut state.buffer);
            }
            if state.buffer == 0 {
                return false;
            }
            (api.bind)(ARRAY, state.buffer);
            (api.data)(ARRAY, bytes as isize, data.as_ptr().cast(), 0x88e8);
            (api.size)(ARRAY, 0x8764, &mut size);
            (api.bind)(ARRAY, 0);
        }
        size == bytes as i32
    })
}

/// The instanced preview shader must be bound before drawing.
pub fn draw(mesh: [u32; 2], run: Run, count: usize) {
    STATE.with(|state| {
        let state = state.borrow();
        let api = state.api.flatten().unwrap();
        unsafe {
            (api.bind)(ARRAY, mesh[0]);
            for (index, size, offset) in [(0, 3, 0usize), (1, 3, 12), (2, 2, 24)] {
                (api.enable)(index);
                (api.pointer)(index, size, 0x1406, 0, 32, offset as *const c_void);
            }
            (api.bind)(ARRAY, state.buffer);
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
    });
}

pub fn shutdown() {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        if let Some(api) = state.api.flatten() {
            if state.buffer != 0 {
                unsafe {
                    (api.delete)(1, &state.buffer);
                }
            }
        }
        *state = State::default();
        DRAWS.set(0);
        OFF.set(false);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::Mesh;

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
