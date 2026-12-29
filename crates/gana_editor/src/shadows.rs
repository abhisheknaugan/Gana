//! Cached directional depth map for the Windows viewport preview.
use crate::{
    math::{Camera, Frustum, V3},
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
    input_key: Option<u64>,
    world_to_texture: [f32; 16],
    bias_scale: f32,
}
thread_local! {
    static LIGHT_FRAME: RefCell<gana_core::DirectionalLightFrame> = RefCell::new(Default::default());
    static MAPS: RefCell<Option<Vec<Map>>> = const { RefCell::new(None) };
    static FAILED_SIZE: Cell<Option<i32>> = const { Cell::new(None) };
    static STATS: Cell<Stats> = const { Cell::new(Stats { input_hits: 0, fits: 0, rebuilds: 0 }) };
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub input_hits: usize,
    pub fits: usize,
    pub rebuilds: usize,
}

pub fn stats() -> Stats {
    STATS.get()
}

fn record(update: impl FnOnce(&mut Stats)) {
    let mut stats = STATS.get();
    update(&mut stats);
    STATS.set(stats);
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
        input_key: None,
        world_to_texture: [0.; 16],
        bias_scale: 0.,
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

type Caster = ([[f32; 3]; 2], Affine);

/// Mixed-material meshes can contain both opaque and blended runs.
/// The depth shader rejects blended runs individually.
pub(crate) fn shadow_caster(object: &gana_core::SceneObject) -> bool {
    object.material.map_or(
        object.mesh != Some(gana_core::water_mesh_id()),
        |material| material.base_color[3] >= 1.,
    )
}

fn fit_with_axes(
    scene: &Scene,
    transforms: &[Affine],
    vegetation: &[Caster],
    axes: [V3; 3],
) -> Option<[f32; 16]> {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    let assets: HashMap<_, _> = scene.assets.iter().map(|a| (a.id, a)).collect();
    for (object, transform) in scene.objects.iter().zip(transforms) {
        let asset = object.mesh.and_then(|id| assets.get(&id).copied());
        if !shadow_caster(object) {
            continue;
        }
        let bounds = asset
            .map(|a| a.mesh.bounds())
            .unwrap_or([[-0.5; 3], [0.5; 3]]);
        let [lo, hi] = projected_bounds(*transform, bounds, axes);
        for i in 0..3 {
            min[i] = min[i].min(lo[i]);
            max[i] = max[i].max(hi[i]);
        }
    }
    for &(bounds, transform) in vegetation {
        let [lo, hi] = projected_bounds(transform, bounds, axes);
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

/// Conservative light-space box test. Casters outside the camera can still pass.
pub fn intersects(clip: [f32; 16], bounds: [[f32; 3]; 2], transform: Affine) -> bool {
    let center = V3::from(transform.point(std::array::from_fn(|i| {
        bounds[0][i] * 0.5 + bounds[1][i] * 0.5
    })));
    let half: [f32; 3] = std::array::from_fn(|i| bounds[1][i] * 0.5 - bounds[0][i] * 0.5);
    for row in 0..3 {
        let axis = V3(clip[row], clip[4 + row], clip[8 + row]);
        let distance = axis.dot(center) + clip[12 + row];
        let radius: f32 = (0..3)
            .map(|i| axis.dot(V3::from(transform.basis[i])).abs() * half[i])
            .sum();
        if distance.is_finite()
            && radius.is_finite()
            && distance.abs() - radius > 1. + 0.001 * (1. + distance.abs() + radius)
        {
            return false;
        }
    }
    true
}

/// Maximum shadow distances in camera space. The last cascade fades to unshadowed.
const SPLITS: [f32; 3] = [12., 45., 180.];

#[derive(Clone, Copy, PartialEq)]
pub struct Binding {
    pub textures: [u32; 3],
    pub matrices: [[f32; 16]; 3],
    pub texel: f32,
    pub bias_scales: [f32; 3],
    pub splits: [f32; 3],
    pub count: i32,
}

#[cfg(test)]
fn light_axes(direction: V3) -> Option<[V3; 3]> {
    gana_core::directional_light_basis(direction.array()).map(|axes| axes.map(V3::from))
}

#[derive(Clone, Copy)]
struct CascadeView {
    camera: Camera,
    aspect: f32,
}

/// Expand the depth interval to a stable light-space grid. Camera motion
/// along the light axis can otherwise change the projection every frame
/// even when the XY texel anchor and all casters remain unchanged.
fn snapped_depth_bounds(lo: f32, hi: f32, step: f32) -> [f32; 2] {
    if !lo.is_finite() || !hi.is_finite() || !step.is_finite() || step <= 0. {
        return [lo, hi];
    }
    [(lo / step).floor() * step, (hi / step).ceil() * step]
}

fn cascade_clip_with_axes(
    scene: &Scene,
    transforms: &[Affine],
    vegetation: &[Caster],
    view: CascadeView,
    range: [f32; 2],
    size: i32,
    axes: [V3; 3],
) -> Option<[f32; 16]> {
    let CascadeView { camera, aspect } = view;
    let [near, far] = range;
    if !aspect.is_finite() || aspect <= 0. || size <= 0 || far <= near {
        return None;
    }
    let tangent = camera.tangent();
    let midpoint = (near + far) * 0.5;
    let center = camera.position + camera.forward() * midpoint;
    // A sphere around the slice keeps the projection size stable as the camera rotates.
    let radius = (((far - midpoint).powi(2) + (far * tangent).powi(2) * (1. + aspect * aspect))
        .sqrt()
        * 1.02)
        .max(0.1);
    let texel = 2. * radius / size as f32;
    let snap = |v: f32| (v / texel).round() * texel;
    let cx = snap(axes[0].dot(center));
    let cy = snap(axes[1].dot(center));
    // Include overlapping light-space casters, even when behind the camera.
    let assets: HashMap<_, _> = scene.assets.iter().map(|a| (a.id, a)).collect();
    let mut zlo = axes[2].dot(center) - radius;
    let mut zhi = axes[2].dot(center) + radius;
    for (object, transform) in scene.objects.iter().zip(transforms) {
        let asset = object.mesh.and_then(|id| assets.get(&id).copied());
        if !shadow_caster(object) {
            continue;
        }
        let bounds = asset
            .map(|a| a.mesh.bounds())
            .unwrap_or([[-0.5; 3], [0.5; 3]]);
        let [lo, hi] = projected_bounds(*transform, bounds, axes);
        let margin = radius + 2. * texel;
        if hi[0] < cx - margin || lo[0] > cx + margin || hi[1] < cy - margin || lo[1] > cy + margin
        {
            continue;
        }
        zlo = zlo.min(lo[2]);
        zhi = zhi.max(hi[2]);
    }
    for &(bounds, transform) in vegetation {
        let [lo, hi] = projected_bounds(transform, bounds, axes);
        let margin = radius + 2. * texel;
        if hi[0] < cx - margin || lo[0] > cx + margin || hi[1] < cy - margin || lo[1] > cy + margin
        {
            continue;
        }
        zlo = zlo.min(lo[2]);
        zhi = zhi.max(hi[2]);
    }
    let [zlo, zhi] = snapped_depth_bounds(zlo, zhi, texel * 16.);
    let zscale = 2. / ((zhi - zlo).max(0.1) * 1.05);
    let rows = [
        [
            axes[0].0 / radius,
            axes[0].1 / radius,
            axes[0].2 / radius,
            -cx / radius,
        ],
        [
            axes[1].0 / radius,
            axes[1].1 / radius,
            axes[1].2 / radius,
            -cy / radius,
        ],
        [
            axes[2].0 * zscale,
            axes[2].1 * zscale,
            axes[2].2 * zscale,
            -(zlo * 0.5 + zhi * 0.5) * zscale,
        ],
    ];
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

#[cfg(test)]
fn fit(scene: &Scene, transforms: &[Affine], vegetation: &[Caster]) -> Option<[f32; 16]> {
    fit_with_axes(
        scene,
        transforms,
        vegetation,
        light_axes(V3::from(scene.lighting.direction))?,
    )
}

#[cfg(test)]
fn cascade_clip(
    scene: &Scene,
    transforms: &[Affine],
    vegetation: &[Caster],
    camera: Camera,
    aspect: f32,
    range: [f32; 2],
    size: i32,
) -> Option<[f32; 16]> {
    cascade_clip_with_axes(
        scene,
        transforms,
        vegetation,
        CascadeView { camera, aspect },
        range,
        size,
        light_axes(V3::from(scene.lighting.direction))?,
    )
}

/// Normalized depth change for one light-space texel.
fn depth_per_texel(clip: [f32; 16], size: i32) -> f32 {
    let row_length = |row: usize| V3(clip[row], clip[4 + row], clip[8 + row]).length();
    let xy = row_length(0).max(row_length(1));
    if xy > 0. && size > 0 {
        (row_length(2) / (size as f32 * xy)).max(0.000001)
    } else {
        0.000001
    }
}

fn release(map: Map) {
    crate::normal_preview::invalidate_shadow_bindings();
    unsafe {
        (map.delete)(1, &map.framebuffer);
        glDeleteTextures(1, &map.texture);
    }
}

/// Rebuild only when geometry, light or the fitted cascade projection changes.
pub fn update(
    scene: &Scene,
    transforms: &[Affine],
    vegetation: &[Caster],
    camera: Camera,
    aspect: f32,
    visibility_key: u64,
    mut draw: impl FnMut([f32; 16]),
) {
    MAPS.with(|cell| {
        let mut state = cell.borrow_mut();
        let size = scene.lighting.shadow_quality.resolution();
        if state.as_ref().is_some_and(|maps| maps[0].size != size) {
            for map in state.take().unwrap() { release(map); }
        }
        if state.is_none() {
            if FAILED_SIZE.with(|failed| failed.get()) == Some(size) { return; }
            let mut maps = Vec::new();
            for _ in 0..3 {
                if let Some(map) = unsafe { initialize(size) } { maps.push(map); } else { break; }
            }
            if maps.len() != 3 {
                for map in maps.drain(..) { release(map); }
                if let Some(map) = unsafe { initialize(size) } {
                    maps.push(map);
                    eprintln!("Cascaded shadows unavailable -- using a single shadow map");
                } else {
                    FAILED_SIZE.with(|failed| failed.set(Some(size)));
                    eprintln!("Directional shadows unavailable -- depth framebuffer initialization failed");
                    return;
                }
            }
            *state = Some(maps);
        }
        let maps = state.as_mut().unwrap();
        let Some(axes) = LIGHT_FRAME.with(|frame| frame.borrow_mut().update(scene.lighting.direction)) else {
            for map in maps { map.key = None; map.input_key = None; }
            return;
        };
        let axes = axes.map(V3::from);
        let mut hash = DefaultHasher::new();
        visibility_key.hash(&mut hash);
        for v in scene.lighting.direction { v.to_bits().hash(&mut hash); }
        for v in axes.into_iter().flat_map(V3::array) { v.to_bits().hash(&mut hash); }
        for (object, transform) in scene.objects.iter().zip(transforms) {
            object.mesh.hash(&mut hash);
            object.material.map(|m| m.base_color[3].to_bits()).hash(&mut hash);
            for v in transform.matrix() { v.to_bits().hash(&mut hash); }
        }
        let geometry_key = hash.finish();
        let mut input = DefaultHasher::new();
        geometry_key.hash(&mut input);
        if maps.len() > 1 {
            for v in camera.position.array().into_iter().chain([camera.yaw, camera.pitch, camera.vertical_fov, aspect]) {
                v.to_bits().hash(&mut input);
            }
        }
        let input_key = input.finish();
        if maps.iter().all(|map| map.input_key == Some(input_key) && map.key.is_some()) {
            record(|s| s.input_hits += 1);
            return;
        }
        let bias = [
            0.5, 0., 0., 0., 0., 0.5, 0., 0., 0., 0., 0.5, 0., 0.5, 0.5, 0.5, 1.,
        ];
        let count = maps.len();
        for (index, map) in maps.iter_mut().enumerate() {
            // Overlap slices by ten percent for blending at boundaries.
            let near = if index == 0 { Frustum::NEAR } else { SPLITS[index - 1] * 0.9 };
            record(|s| s.fits += 1);
            let clip = if count == 1 {
                fit_with_axes(scene, transforms, vegetation, axes)
            } else {
                cascade_clip_with_axes(scene, transforms, vegetation, CascadeView { camera, aspect }, [near, SPLITS[index]], size, axes)
            };
            let Some(clip) = clip else {
                map.key = None;
                map.input_key = None;
                continue;
            };
            map.input_key = Some(input_key);
            let mut hash = DefaultHasher::new();
            geometry_key.hash(&mut hash);
            for v in clip { v.to_bits().hash(&mut hash); }
            let key = hash.finish();
            if map.key == Some(key) { continue; }
            map.world_to_texture = multiply(bias, clip);
            map.bias_scale = depth_per_texel(clip, map.size);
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
                draw(clip);
                glDisable(0x8037);
                glPopMatrix();
                glMatrixMode(0x1701);
                glPopMatrix();
                glMatrixMode(0x1700);
                (map.bind)(FRAMEBUFFER, 0);
            }
            map.key = Some(key);
            record(|s| s.rebuilds += 1);
        }
    });
}

pub fn binding(camera: Camera) -> Option<Binding> {
    MAPS.with(|cell| {
        let state = cell.borrow();
        let maps = state.as_ref()?;
        if maps.iter().any(|map| map.key.is_none()) {
            return None;
        }
        let (r, u, f) = camera.basis();
        let p = camera.position;
        let eye_to_world = [
            r.0, r.1, r.2, 0., u.0, u.1, u.2, 0., -f.0, -f.1, -f.2, 0., p.0, p.1, p.2, 1.,
        ];
        Some(Binding {
            textures: std::array::from_fn(|i| maps[i.min(maps.len() - 1)].texture),
            matrices: std::array::from_fn(|i| {
                multiply(maps[i.min(maps.len() - 1)].world_to_texture, eye_to_world)
            }),
            texel: 1. / maps[0].size as f32,
            bias_scales: std::array::from_fn(|i| maps[i.min(maps.len() - 1)].bias_scale),
            splits: SPLITS,
            count: maps.len() as i32,
        })
    })
}

pub fn invalidate() {
    MAPS.with(|cell| {
        if let Some(maps) = cell.borrow_mut().as_mut() {
            for map in maps {
                map.key = None;
                map.input_key = None;
            }
        }
    });
}

pub fn shutdown() {
    MAPS.with(|cell| {
        if let Some(maps) = cell.borrow_mut().take() {
            for map in maps {
                release(map);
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
        assert!(fit(&scene, &[], &[]).is_none());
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
            let clip = fit(&scene, &[transform], &[]).unwrap();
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
    fn cascade_covers_frustum_slice_and_keeps_offscreen_caster_depth() {
        let mut scene = Scene::default();
        let camera = Camera::default();
        let axes = light_axes(V3::from(scene.lighting.direction)).unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Caster".into(),
            transform: Transform::default(),
        });
        for aspect in [0.6, 1., 1.8, 3.] {
            for (near, far) in [(Frustum::NEAR, 12.), (10.8, 45.), (40.5, 180.)] {
                let caster = Affine {
                    translation: (camera.position
                        + camera.forward() * ((near + far) * 0.5)
                        + axes[2] * 100.)
                        .array(),
                    ..Affine::default()
                };
                let clip = cascade_clip(&scene, &[caster], &[], camera, aspect, [near, far], 1024)
                    .unwrap();
                let (right, up, forward) = camera.basis();
                let tangent = (Frustum::FOV.to_radians() * 0.5).tan();
                for depth in [near, far] {
                    for x in [-1., 1.] {
                        for y in [-1., 1.] {
                            let corner = camera.position
                                + forward * depth
                                + right * (x * depth * tangent * aspect)
                                + up * (y * depth * tangent);
                            assert!(point(clip, corner).array().iter().all(|v| v.abs() <= 1.001));
                        }
                    }
                }
                let caster_depth = point(clip, V3::from(caster.translation)).2;
                assert!(caster_depth.abs() <= 1.);
                assert!(axes[2].dot(V3::from(caster.translation)).is_finite());
            }
        }
        assert!(cascade_clip(
            &scene,
            &[Affine::default()],
            &[],
            camera,
            0.,
            [0.05, 12.],
            1024
        )
        .is_none());
    }

    #[test]
    fn vegetation_casters_expand_shadow_depth_without_camera_visibility() {
        let scene = Scene::default();
        let camera = Camera::default();
        let axes = light_axes(V3::from(scene.lighting.direction)).unwrap();
        let center = camera.position + camera.forward() * 6.;
        let caster = Affine {
            translation: (center + axes[2] * 500.).array(),
            ..Affine::default()
        };
        let bounds = [[-1.; 3], [1.; 3]];
        let clip = cascade_clip(
            &scene,
            &[],
            &[(bounds, caster)],
            camera,
            1.,
            [Frustum::NEAR, 12.],
            1024,
        )
        .unwrap();
        assert!(intersects(clip, bounds, caster));
        let outside = Affine {
            translation: (center + axes[0] * 10000.).array(),
            ..Affine::default()
        };
        let baseline =
            cascade_clip(&scene, &[], &[], camera, 1., [Frustum::NEAR, 12.], 1024).unwrap();
        let ignored = cascade_clip(
            &scene,
            &[],
            &[(bounds, outside)],
            camera,
            1.,
            [Frustum::NEAR, 12.],
            1024,
        )
        .unwrap();
        assert_eq!(baseline, ignored);
        let single = fit(&scene, &[], &[(bounds, caster)]).unwrap();
        assert!(intersects(single, bounds, caster));
    }

    #[test]
    fn depth_bias_tracks_map_resolution_and_depth_range() {
        let mut clip = [0.; 16];
        clip[0] = 2.;
        clip[5] = 2.;
        clip[10] = 4.;
        let bias = depth_per_texel(clip, 1024);
        assert!((bias - 2. / 1024.).abs() < 0.000001);
        assert!((depth_per_texel(clip, 2048) - bias * 0.5).abs() < 0.000001);
        clip[10] *= 0.5;
        assert!((depth_per_texel(clip, 1024) - bias * 0.5).abs() < 0.000001);
    }

    #[test]
    fn depth_grid_contains_casters_and_reuses_nearby_projections() {
        for (lo, hi, step) in [
            (-17.31, 24.71, 0.25),
            (0.0, 0.01, 0.125),
            (-1000.3, -200.1, 4.0),
        ] {
            let [a, b] = snapped_depth_bounds(lo, hi, step);
            assert!(a <= lo && b >= hi);
            assert!(lo - a <= step && b - hi <= step);
        }
        assert_eq!(
            snapped_depth_bounds(-1.21, 3.12, 0.5),
            snapped_depth_bounds(-1.22, 3.13, 0.5)
        );
        assert_ne!(
            snapped_depth_bounds(-1.21, 3.12, 0.5),
            snapped_depth_bounds(-1.51, 3.12, 0.5)
        );
        assert_eq!(snapped_depth_bounds(-1., 2., 0.), [-1., 2.]);

        let scene = Scene::default();
        let axes = [V3(1., 0., 0.), V3(0., 1., 0.), V3(0., 0., 1.)];
        let mut camera = Camera::default();
        let midpoint = (Frustum::NEAR + 12.) * 0.5;
        camera.position = camera.forward() * -midpoint + V3(0., 0., 0.003);
        let view = |camera| CascadeView {
            camera,
            aspect: 1.6,
        };
        let a = cascade_clip_with_axes(
            &scene,
            &[],
            &[],
            view(camera),
            [Frustum::NEAR, 12.],
            1024,
            axes,
        )
        .unwrap();
        camera.position = camera.position + V3(0., 0., 0.0001);
        let b = cascade_clip_with_axes(
            &scene,
            &[],
            &[],
            view(camera),
            [Frustum::NEAR, 12.],
            1024,
            axes,
        )
        .unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn depth_grid_reuses_cascades_during_slow_light_axis_motion() {
        let scene = Scene::default();
        let axes = [V3(1., 0., 0.), V3(0., 1., 0.), V3(0., 0., 1.)];
        for range in [(Frustum::NEAR, 12.), (10.8, 45.), (40.5, 180.)] {
            let mut camera = Camera::default();
            let mut previous = None;
            let mut reused = 0;
            for frame in 0..1000 {
                camera.position.2 = 9. + frame as f32 * 0.0001;
                let clip = cascade_clip_with_axes(
                    &scene,
                    &[],
                    &[],
                    CascadeView {
                        camera,
                        aspect: 1.6,
                    },
                    [range.0, range.1],
                    1024,
                    axes,
                )
                .unwrap();
                if previous == Some(clip) {
                    reused += 1;
                }
                previous = Some(clip);
            }
            assert!(
                reused >= 990,
                "range {range:?}: {reused} reused projections"
            );
        }
    }

    #[test]
    fn shadow_culling_keeps_intersecting_transformed_bounds() {
        let clip = fit(
            &{
                let mut scene = Scene::default();
                scene.objects.push(SceneObject {
                    id: 1,
                    parent: None,
                    mesh: None,
                    material: None,
                    name: "Cube".into(),
                    transform: Transform::default(),
                });
                scene
            },
            &[Affine::default()],
            &[],
        )
        .unwrap();
        let bounds = [[-0.5; 3], [0.5; 3]];
        assert!(intersects(clip, bounds, Affine::default()));
        assert!(!intersects(
            clip,
            bounds,
            Affine {
                translation: [1000., 0., 0.],
                ..Affine::default()
            }
        ));
        assert!(intersects(
            clip,
            bounds,
            Affine {
                basis: [[10., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
                translation: [2., 0., 0.]
            }
        ));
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
