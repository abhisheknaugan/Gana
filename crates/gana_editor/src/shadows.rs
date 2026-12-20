//! Cached directional depth map for the Windows viewport preview.
use crate::{
    math::{Camera, V3},
    native::*,
};
use gana_core::{Affine, Scene};
use std::{
    cell::{Cell, RefCell},
    collections::{hash_map::DefaultHasher, HashMap},
    ffi::c_void,
    hash::{Hash, Hasher},
};

const FRAMEBUFFER: u32 = 0x8d40;
const DEPTH_TEXTURE: u32 = 0x0de1;

type Gen = unsafe extern "system" fn(i32, *mut u32);
type Bind = unsafe extern "system" fn(u32, u32);
type Attach = unsafe extern "system" fn(u32, u32, u32, u32, i32);
type Check = unsafe extern "system" fn(u32) -> u32;
type Delete = unsafe extern "system" fn(i32, *const u32);

struct Map {
    size: i32,
    framebuffer: u32,
    texture: u32,
    bind: Bind,
    delete: Delete,
    key: Option<u64>,
    world_to_texture: [f32; 16],
}
thread_local! {
    static MAP: RefCell<Option<Option<Map>>> = const { RefCell::new(None) };
    static FAILED_SIZE: Cell<Option<i32>> = const { Cell::new(None) };
}

unsafe fn initialize(size: i32) -> Option<Map> {
    macro_rules! load {
        ($name:literal, $ty:ty) => {{
            let p = wglGetProcAddress(concat!($name, "\0").as_ptr());
            if p.is_null() || p as usize <= 3 || p as usize == usize::MAX {
                return None;
            }
            std::mem::transmute::<*const c_void, $ty>(p)
        }};
    }
    let gen = load!("glGenFramebuffers", Gen);
    let bind = load!("glBindFramebuffer", Bind);
    let attach = load!("glFramebufferTexture2D", Attach);
    let check = load!("glCheckFramebufferStatus", Check);
    let delete = load!("glDeleteFramebuffers", Delete);
    let (mut framebuffer, mut texture) = (0, 0);
    gen(1, &mut framebuffer);
    glGenTextures(1, &mut texture);
    if framebuffer == 0 || texture == 0 {
        if framebuffer != 0 {
            delete(1, &framebuffer);
        }
        if texture != 0 {
            glDeleteTextures(1, &texture);
        }
        return None;
    }
    glBindTexture(DEPTH_TEXTURE, texture);
    glTexParameteri(DEPTH_TEXTURE, 0x2801, 0x2600);
    glTexParameteri(DEPTH_TEXTURE, 0x2800, 0x2600);
    glTexParameteri(DEPTH_TEXTURE, 0x2802, 0x812f);
    glTexParameteri(DEPTH_TEXTURE, 0x2803, 0x812f);
    glTexImage2D(
        DEPTH_TEXTURE,
        0,
        0x81a6,
        size,
        size,
        0,
        0x1902,
        0x1405,
        std::ptr::null(),
    );
    bind(FRAMEBUFFER, framebuffer);
    attach(FRAMEBUFFER, 0x8d00, DEPTH_TEXTURE, texture, 0);
    glDrawBuffer(0);
    glReadBuffer(0);
    let complete = check(FRAMEBUFFER) == 0x8cd5;
    bind(FRAMEBUFFER, 0);
    glBindTexture(DEPTH_TEXTURE, 0);
    if !complete {
        delete(1, &framebuffer);
        glDeleteTextures(1, &texture);
        return None;
    }
    Some(Map {
        size,
        framebuffer,
        texture,
        bind,
        delete,
        key: None,
        world_to_texture: [0.; 16],
    })
}

fn multiply(a: [f32; 16], b: [f32; 16]) -> [f32; 16] {
    std::array::from_fn(|i| {
        let (row, col) = (i % 4, i / 4);
        (0..4).map(|k| a[k * 4 + row] * b[col * 4 + k]).sum()
    })
}

/// Project an affine-transformed local box onto the light axes.
fn projected_bounds(transform: Affine, [lo, hi]: [[f32; 3]; 2], axes: [V3; 3]) -> [[f32; 3]; 2] {
    let center = std::array::from_fn(|i| lo[i] * 0.5 + hi[i] * 0.5);
    let half: [f32; 3] = std::array::from_fn(|i| hi[i] * 0.5 - lo[i] * 0.5);
    let center = V3::from(transform.point(center));
    let basis = transform.basis.map(V3::from);
    let projected = axes.map(|axis| {
        let midpoint = axis.dot(center);
        let radius: f32 = (0..3).map(|i| axis.dot(basis[i]).abs() * half[i]).sum();
        [midpoint - radius, midpoint + radius]
    });
    [projected.map(|v| v[0]), projected.map(|v| v[1])]
}

fn fit(scene: &Scene, transforms: &[Affine]) -> Option<[f32; 16]> {
    let direction = V3::from(scene.lighting.direction).unit();
    if direction.length() < 0.5 {
        return None;
    }
    let helper = if direction.1.abs() > 0.95 {
        V3(1., 0., 0.)
    } else {
        V3(0., 1., 0.)
    };
    let right = helper.cross(direction).unit();
    let up = direction.cross(right).unit();
    let axes = [right, up, -direction];
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    let assets: HashMap<_, _> = scene
        .assets
        .iter()
        .map(|a| (a.id, a.mesh.bounds()))
        .collect();
    for (object, transform) in scene.objects.iter().zip(transforms) {
        let bounds = object
            .mesh
            .and_then(|id| assets.get(&id).copied())
            .unwrap_or([[-0.5; 3], [0.5; 3]]);
        let [lo, hi] = projected_bounds(*transform, bounds, axes);
        for i in 0..3 {
            min[i] = min[i].min(lo[i]);
            max[i] = max[i].max(hi[i]);
        }
    }
    if !min.iter().chain(&max).all(|v| v.is_finite()) {
        return None;
    }
    let scale: [f32; 3] = std::array::from_fn(|i| 2. / ((max[i] - min[i]).max(0.1) * 1.05));
    let rows: [[f32; 4]; 3] = std::array::from_fn(|i| {
        let v = axes[i] * scale[i];
        [v.0, v.1, v.2, -(min[i] * 0.5 + max[i] * 0.5) * scale[i]]
    });
    let matrix = std::array::from_fn(|i| {
        let (r, c) = (i % 4, i / 4);
        if r == 3 {
            if c == 3 {
                1.
            } else {
                0.
            }
        } else {
            rows[r][c]
        }
    });
    matrix.iter().all(|v| v.is_finite()).then_some(matrix)
}

/// Render only when geometry or the light direction changes.
pub fn update(scene: &Scene, transforms: &[Affine], draw: impl FnOnce()) {
    MAP.with(|cell| {
        let mut state = cell.borrow_mut();
        let size = scene.lighting.shadow_quality.resolution();
        if matches!(*state, Some(None)) && FAILED_SIZE.with(|failed| failed.get()) != Some(size) {
            *state = None;
        }
        if let Some(Some(map)) = state.as_ref() {
            if map.size != size {
                unsafe {
                    (map.delete)(1, &map.framebuffer);
                    glDeleteTextures(1, &map.texture);
                }
                *state = None;
            }
        }
        let Some(map) = state.get_or_insert_with(|| unsafe {
            let result = initialize(size);
            if result.is_none() {
                FAILED_SIZE.with(|failed| failed.set(Some(size)));
                eprintln!(
                    "Directional shadows unavailable -- depth framebuffer initialization failed"
                );
            }
            result
        }) else {
            return;
        };
        let mut hash = DefaultHasher::new();
        for v in scene.lighting.direction {
            v.to_bits().hash(&mut hash);
        }
        for (object, transform) in scene.objects.iter().zip(transforms) {
            object.mesh.hash(&mut hash);
            for v in transform.matrix() {
                v.to_bits().hash(&mut hash);
            }
        }
        let key = hash.finish();
        if map.key == Some(key) {
            return;
        }
        let Some(clip) = fit(scene, transforms) else {
            map.key = None;
            return;
        };
        let bias = [
            0.5, 0., 0., 0., 0., 0.5, 0., 0., 0., 0., 0.5, 0., 0.5, 0.5, 0.5, 1.,
        ];
        map.world_to_texture = multiply(bias, clip);
        unsafe {
            (map.bind)(FRAMEBUFFER, map.framebuffer);
            glViewport(0, 0, map.size, map.size);
            glClear(0x0100);
            glMatrixMode(0x1701);
            glPushMatrix();
            glLoadIdentity();
            glMultMatrixf(clip.as_ptr());
            glMatrixMode(0x1700);
            glPushMatrix();
            glLoadIdentity();
            glEnable(0x8037);
            glPolygonOffset(2., 4.);
            draw();
            glDisable(0x8037);
            glPopMatrix();
            glMatrixMode(0x1701);
            glPopMatrix();
            glMatrixMode(0x1700);
            (map.bind)(FRAMEBUFFER, 0);
        }
        map.key = Some(key);
    });
}

pub fn binding(camera: Camera) -> Option<(u32, [f32; 16], f32)> {
    MAP.with(|cell| {
        let state = cell.borrow();
        let map = state.as_ref()?.as_ref()?;
        map.key?;
        let (r, u, f) = camera.basis();
        let p = camera.position;
        let eye_to_world = [
            r.0, r.1, r.2, 0., u.0, u.1, u.2, 0., -f.0, -f.1, -f.2, 0., p.0, p.1, p.2, 1.,
        ];
        Some((
            map.texture,
            multiply(map.world_to_texture, eye_to_world),
            1. / map.size as f32,
        ))
    })
}

pub fn invalidate() {
    MAP.with(|cell| {
        if let Some(Some(map)) = cell.borrow_mut().as_mut() {
            map.key = None;
        }
    });
}

pub fn shutdown() {
    MAP.with(|cell| {
        if let Some(Some(map)) = cell.borrow_mut().take() {
            unsafe {
                (map.delete)(1, &map.framebuffer);
                glDeleteTextures(1, &map.texture);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{SceneObject, Transform};

    fn point(m: [f32; 16], p: V3) -> V3 {
        V3(
            m[0] * p.0 + m[4] * p.1 + m[8] * p.2 + m[12],
            m[1] * p.0 + m[5] * p.1 + m[9] * p.2 + m[13],
            m[2] * p.0 + m[6] * p.1 + m[10] * p.2 + m[14],
        )
    }

    #[test]
    fn fitted_bounds_contain_transformed_corners() {
        let mut scene = Scene::default();
        assert!(fit(&scene, &[]).is_none());
        let transform = Affine::from_transform(&Transform {
            position: [12., 3., -5.],
            rotation: [15., 40., 20.],
            scale: [2., 4., 1.],
        });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Cube".into(),
            transform: Transform::default(),
        });
        for direction in [[0., 1., 0.], [1., 0., 0.], [0.3, 0.8, 0.5]] {
            scene.lighting.direction = direction;
            let clip = fit(&scene, &[transform]).unwrap();
            for corner in 0..8 {
                let p = transform.point(std::array::from_fn(|i| {
                    if corner & (1 << i) == 0 {
                        -0.5
                    } else {
                        0.5
                    }
                }));
                assert!(point(clip, V3::from(p))
                    .array()
                    .iter()
                    .all(|v| v.abs() <= 1.001));
            }
            let d = V3::from(direction).unit();
            assert!(point(clip, d).2 < point(clip, V3::default()).2);
        }
    }

    #[test]
    fn projected_bounds_match_all_transformed_corners() {
        let axes = [V3(0.6, 0., 0.8), V3(0., 1., 0.), V3(-0.8, 0., 0.6)];
        let bounds = [[-2., -0.5, 1.], [0.7, 3., 4.]];
        for i in 0..100 {
            let t = i as f32 * 0.17;
            // Include shear and reflections as can occur in parented transforms.
            let transform = Affine {
                basis: [[t.cos(), 0.2, 0.3], [0.4, -1.5, t.sin()], [0.1, 0.3, 2.]],
                translation: [t, -t, 3.],
            };
            let [lo, hi] = projected_bounds(transform, bounds, axes);
            let mut reference_lo = [f32::INFINITY; 3];
            let mut reference_hi = [f32::NEG_INFINITY; 3];
            for corner in 0..8 {
                let p = V3::from(
                    transform.point(std::array::from_fn(|j| bounds[(corner >> j) & 1][j])),
                );
                for j in 0..3 {
                    let d = axes[j].dot(p);
                    reference_lo[j] = reference_lo[j].min(d);
                    reference_hi[j] = reference_hi[j].max(d);
                }
            }
            for j in 0..3 {
                assert!((lo[j] - reference_lo[j]).abs() < 0.0001);
                assert!((hi[j] - reference_hi[j]).abs() < 0.0001);
            }
        }
    }

    #[test]
    fn camera_motion_preserves_shadow_coordinates() {
        let camera = Camera::default();
        let (r, u, f) = camera.basis();
        let p = camera.position;
        let eye_to_world = [
            r.0, r.1, r.2, 0., u.0, u.1, u.2, 0., -f.0, -f.1, -f.2, 0., p.0, p.1, p.2, 1.,
        ];
        let world = V3(2., 1., -3.);
        let delta = world - p;
        let eye = V3(delta.dot(r), delta.dot(u), -delta.dot(f));
        assert!((point(eye_to_world, eye) - world).length() < 0.0001);
    }
}
