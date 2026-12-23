//! Conservative screen-space occlusion for opaque static geometry.
use crate::math::{Camera, V3};
use gana_core::{Affine, Scene};

type Bounds = [[f32; 3]; 2];
const CUBE: Bounds = [[-0.5; 3], [0.5; 3]];
const COLS: usize = 64;
const ROWS: usize = 36;
const MAX_OCCLUDERS: usize = 8;
const MAX_MESH_TRIANGLES: usize = 2048;

#[derive(Clone, Copy)]
struct Point {
    x: f32,
    y: f32,
    z: f32,
}

struct Projection {
    camera: Camera,
    right: V3,
    up: V3,
    forward: V3,
    tangent: f32,
    aspect: f32,
}

impl Projection {
    fn new(camera: Camera, width: i32, height: i32) -> Option<Self> {
        if width <= 0 || height <= 0 {
            return None;
        }
        let (right, up, forward) = camera.basis();
        Some(Self {
            camera,
            right,
            up,
            forward,
            tangent: camera.tangent(),
            aspect: width as f32 / height as f32,
        })
    }

    fn point(&self, p: [f32; 3]) -> Option<Point> {
        let d = V3::from(p) - self.camera.position;
        let z = d.dot(self.forward);
        if !z.is_finite() || z <= crate::math::Frustum::NEAR * 1.01 {
            return None;
        }
        let x = 0.5 + d.dot(self.right) / (2. * z * self.tangent * self.aspect);
        let y = 0.5 - d.dot(self.up) / (2. * z * self.tangent);
        (x.is_finite() && y.is_finite()).then_some(Point { x, y, z })
    }

    fn bounds(&self, local: Bounds, world: Affine) -> Option<[Point; 8]> {
        let mut points = [Point {
            x: 0.,
            y: 0.,
            z: 0.,
        }; 8];
        for (corner, point) in points.iter_mut().enumerate() {
            let p = world.point(std::array::from_fn(|i| local[(corner >> i) & 1][i]));
            *point = self.point(p)?;
        }
        Some(points)
    }
}

fn cross(a: Point, b: Point, x: f32, y: f32) -> f32 {
    (b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x)
}

fn inside<const N: usize>(face: [Point; N], x: f32, y: f32, margin: f32) -> bool {
    let mut positive = true;
    let mut negative = true;
    for i in 0..N {
        let a = face[i];
        let b = face[(i + 1) % N];
        let c = cross(a, b, x, y);
        // Scale the margin by edge length, in normalized screen units.
        let epsilon = margin * ((b.x - a.x).abs() + (b.y - a.y).abs());
        positive &= c > epsilon;
        negative &= c < -epsilon;
    }
    positive || negative
}

struct DepthGrid {
    depth: [[f32; COLS]; ROWS],
    margin: f32,
}

impl DepthGrid {
    fn new(width: i32, height: i32) -> Self {
        Self {
            depth: [[f32::INFINITY; COLS]; ROWS],
            margin: (2. / width.max(1) as f32).max(2. / height.max(1) as f32),
        }
    }

    fn add_cube(&mut self, points: [Point; 8]) {
        const FACES: [[usize; 4]; 6] = [
            [0, 1, 3, 2],
            [4, 6, 7, 5],
            [0, 4, 5, 1],
            [2, 3, 7, 6],
            [0, 2, 6, 4],
            [1, 5, 7, 3],
        ];
        for indices in FACES {
            self.add_face(indices.map(|i| points[i]));
        }
    }

    fn add_mesh(
        &mut self,
        projection: &Projection,
        world: Affine,
        mesh: &gana_core::Mesh,
    ) -> usize {
        // Sampling can leave gaps in coverage, which conservatively keeps objects visible.
        let stride = mesh.triangles().len().div_ceil(MAX_MESH_TRIANGLES).max(1);
        let mut tested = 0;
        for triangle in mesh.triangles().iter().step_by(stride) {
            tested += 1;
            let points = triangle
                .map(|index| projection.point(world.point(mesh.vertices()[index as usize])));
            if let [Some(a), Some(b), Some(c)] = points {
                self.add_face([a, b, c]);
            }
        }
        tested
    }

    fn add_face<const N: usize>(&mut self, face: [Point; N]) {
        let far = face.iter().map(|p| p.z).fold(0., f32::max);
        let min_x = face.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
        let max_x = face.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
        let min_y = face.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
        let max_y = face.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
        if max_x <= 0. || min_x >= 1. || max_y <= 0. || min_y >= 1. {
            return;
        }
        let cell = |v: f32, n: usize| ((v.clamp(0., 1.) * n as f32) as usize).min(n - 1);
        for y in cell(min_y, ROWS)..=cell(max_y, ROWS) {
            for x in cell(min_x, COLS)..=cell(max_x, COLS) {
                if self.depth[y][x] <= far {
                    continue;
                }
                let corners = [
                    (x as f32 / COLS as f32, y as f32 / ROWS as f32),
                    ((x + 1) as f32 / COLS as f32, y as f32 / ROWS as f32),
                    ((x + 1) as f32 / COLS as f32, (y + 1) as f32 / ROWS as f32),
                    (x as f32 / COLS as f32, (y + 1) as f32 / ROWS as f32),
                ];
                if corners
                    .into_iter()
                    .all(|(cx, cy)| inside(face, cx, cy, self.margin))
                {
                    self.depth[y][x] = self.depth[y][x].min(far);
                }
            }
        }
    }

    fn hidden(&self, points: [Point; 8]) -> bool {
        let min_x = points.iter().map(|p| p.x).fold(f32::INFINITY, f32::min) - self.margin;
        let max_x = points.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max) + self.margin;
        let min_y = points.iter().map(|p| p.y).fold(f32::INFINITY, f32::min) - self.margin;
        let max_y = points.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max) + self.margin;
        let near = points.iter().map(|p| p.z).fold(f32::INFINITY, f32::min);
        if max_x <= 0. || min_x >= 1. || max_y <= 0. || min_y >= 1. {
            return false;
        }
        let cell = |v: f32, size: usize| ((v.clamp(0., 1.) * size as f32) as usize).min(size - 1);
        let tolerance = 0.001 * (1. + near.abs());
        for row in &self.depth[cell(min_y, ROWS)..=cell(max_y, ROWS)] {
            for &depth in &row[cell(min_x, COLS)..=cell(max_x, COLS)] {
                if depth + tolerance >= near {
                    return false;
                }
            }
        }
        true
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct OcclusionStats {
    pub occluders: usize,
    pub mesh_triangles: usize,
    pub culled: usize,
}

thread_local! {
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static STATS: std::cell::Cell<OcclusionStats> = const { std::cell::Cell::new(OcclusionStats {
        occluders: 0, mesh_triangles: 0, culled: 0,
    }) };
}

pub fn force_off(off: bool) {
    OFF.set(off);
}
pub fn culled_count() -> usize {
    STATS.get().culled
}
pub fn stats() -> OcclusionStats {
    STATS.get()
}

/// Return indices that can be removed from the main view. Shadow passes remain independent.
pub fn culled(
    scene: &Scene,
    transforms: &[Affine],
    candidates: &[(usize, Option<&gana_core::MeshAsset>)],
    camera: Camera,
    width: i32,
    height: i32,
    selected: Option<usize>,
) -> Vec<usize> {
    STATS.set(OcclusionStats::default());
    if OFF.get() || candidates.len() < 2 {
        return Vec::new();
    }
    let Some(projection) = Projection::new(camera, width, height) else {
        return Vec::new();
    };
    let mut occluders = Vec::new();
    for &(i, asset) in candidates {
        let object = &scene.objects[i];
        if object
            .material
            .is_some_and(|m| !m.base_color[3].is_finite() || m.base_color[3] < 1.)
        {
            continue;
        }
        let bounds = if let Some(mesh_id) = object.mesh {
            let Some(asset) = asset else { continue };
            let mesh = &asset.mesh;
            if scene.terrain(mesh_id).is_some()
                || object.mesh == Some(gana_core::water_mesh_id())
                || !mesh.textures().is_empty()
                || (object.material.is_none()
                    && mesh.materials().iter().any(|m| m.base_color[3] < 1.))
            {
                continue;
            }
            mesh.bounds()
        } else {
            CUBE
        };
        let Some(points) = projection.bounds(bounds, transforms[i]) else {
            continue;
        };
        let extent = |x: bool| {
            let lo = points
                .iter()
                .map(|p| if x { p.x } else { p.y })
                .fold(f32::INFINITY, f32::min);
            let hi = points
                .iter()
                .map(|p| if x { p.x } else { p.y })
                .fold(f32::NEG_INFINITY, f32::max);
            (hi.min(1.) - lo.max(0.)).max(0.)
        };
        let area = extent(true) * extent(false);
        if area >= 0.04 {
            let near = points.iter().map(|p| p.z).fold(f32::INFINITY, f32::min);
            occluders.push((near, i, points, asset));
        }
    }
    if occluders.is_empty() {
        return Vec::new();
    }
    occluders.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut grid = DepthGrid::new(width, height);
    let mut stats = OcclusionStats::default();
    for (_, i, points, asset) in occluders.into_iter().take(MAX_OCCLUDERS) {
        stats.occluders += 1;
        if scene.objects[i].mesh.is_some() {
            if let Some(asset) = asset {
                stats.mesh_triangles += grid.add_mesh(&projection, transforms[i], &asset.mesh);
            }
        } else {
            grid.add_cube(points);
        }
    }
    let mut result = Vec::new();
    for &(i, asset) in candidates {
        if selected == Some(i)
            || scene.objects[i]
                .mesh
                .is_some_and(|id| scene.terrain(id).is_some())
        {
            continue;
        }
        let bounds = asset.map_or(CUBE, |a| a.mesh.bounds());
        if projection
            .bounds(bounds, transforms[i])
            .is_some_and(|p| grid.hidden(p))
        {
            result.push(i);
        }
    }
    stats.culled = result.len();
    STATS.set(stats);
    result
}

#[cfg(windows)]
pub fn verify(
    editor: &mut crate::editor::Editor,
    width: i32,
    height: i32,
    font: u32,
    benchmark: bool,
) -> Result<(), String> {
    use crate::{
        math::V3, native::glFinish, native::glReadPixels, render, viewport_profile::Distribution,
    };
    use gana_core::{Material, Mesh, MeshAsset, Scene, SceneObject, Transform};
    use std::time::Instant;

    editor.scene = Scene::default();
    editor.scene.lighting.shadows = false;
    editor.selected = None;
    editor.viewport_diagnostics = false;
    editor.camera.position = V3::default();
    editor.camera.yaw = 0.;
    editor.camera.pitch = 0.;
    editor.scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: None,
        material: None,
        name: "Wall".into(),
        transform: Transform {
            position: [0., 0., 8.],
            scale: [12., 8., 1.],
            ..Transform::default()
        },
    });
    for i in 0..100 {
        editor.scene.objects.push(SceneObject {
            id: i + 2,
            parent: None,
            mesh: None,
            material: Some(Material {
                base_color: [0.2, 0.5, 0.8, 1.],
                ..Material::default()
            }),
            name: "Behind wall".into(),
            transform: Transform {
                position: [(i % 10) as f32 - 4.5, (i / 10) as f32 * 0.5 - 2.25, 16.],
                ..Transform::default()
            },
        });
    }
    let geometry = editor.dock.geometry_in(width, height);
    let vw = geometry.viewport_width;
    let vh = (height - crate::editor::TOP - crate::editor::BOTTOM).max(1);
    let wall = editor.scene.objects[0].transform.clone();
    let wall_mesh = editor.scene.add_asset(MeshAsset::new(
        "Static wall".into(),
        Mesh::new(
            vec![
                [-0.5, -0.5, 0.],
                [0.5, -0.5, 0.],
                [0.5, 0.5, 0.],
                [-0.5, 0.5, 0.],
            ],
            vec![[0, 1, 2], [0, 2, 3]],
        )?,
    )?)?;
    for case in 0..3 {
        let rotated = case == 1;
        editor.scene.objects[0].mesh = (case == 2).then_some(wall_mesh);
        editor.scene.objects[0].transform = if rotated {
            Transform {
                scale: [3.5, 5., 1.],
                rotation: [0., 25., 0.],
                ..wall.clone()
            }
        } else {
            wall.clone()
        };
        let mut images = Vec::new();
        let mut count = 0;
        for off in [true, false] {
            force_off(off);
            render::draw(editor, width, height, font);
            let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
            unsafe {
                glReadPixels(
                    geometry.viewport_x,
                    crate::editor::BOTTOM,
                    vw,
                    vh,
                    0x1908,
                    0x1401,
                    pixels.as_mut_ptr().cast(),
                );
            }
            images.push(pixels);
            if !off {
                count = culled_count();
            }
        }
        // The top status label includes the visible-object count and changes by design.
        let world_pixels = (vh.saturating_sub(40) as usize) * vw as usize;
        let changed = images[0]
            .as_chunks::<4>()
            .0
            .iter()
            .zip(images[1].as_chunks::<4>().0.iter())
            .take(world_pixels)
            .filter(|(a, b)| a[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > 2))
            .count();
        println!(
            "Occlusion smoke test -- case {case}, {count} objects culled, {changed} changed pixels"
        );
        if count == 0 || changed != 0 {
            return Err(format!(
                "Occlusion verification failed: {count} culled, {changed} changed pixels"
            ));
        }
    }
    editor.scene.objects[0].mesh = None;
    editor.scene.objects[0].transform = wall;
    let camera = editor.camera;
    editor.start_play();
    if editor.play.is_none() {
        return Err("Could not start play-mode occlusion test".into());
    }
    editor.camera = camera;
    let mut images = Vec::new();
    let mut count = 0;
    for off in [true, false] {
        force_off(off);
        render::draw(editor, width, height, font);
        let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
        unsafe {
            glReadPixels(
                geometry.viewport_x,
                crate::editor::BOTTOM,
                vw,
                vh,
                0x1908,
                0x1401,
                pixels.as_mut_ptr().cast(),
            );
        }
        images.push(pixels);
        if !off {
            count = culled_count();
        }
    }
    let changed = images[0]
        .as_chunks::<4>()
        .0
        .iter()
        .zip(images[1].as_chunks::<4>().0.iter())
        .take((vh.saturating_sub(40) as usize) * vw as usize)
        .filter(|(a, b)| a[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > 2))
        .count();
    editor.stop_play();
    editor.camera = camera;
    println!("Play occlusion smoke test -- {count} objects culled, {changed} changed pixels");
    if count == 0 || changed != 0 {
        return Err(format!(
            "Play occlusion verification failed: {count} culled, {changed} changed pixels"
        ));
    }
    if benchmark {
        let mut samples = [Vec::new(), Vec::new()];
        for round in 0..2 {
            for step in 0..2 {
                let index = if round == 0 { step } else { 1 - step };
                force_off(index == 0);
                for _ in 0..3 {
                    render::draw(editor, width, height, font);
                    unsafe { glFinish() };
                }
                for _ in 0..12 {
                    let start = Instant::now();
                    render::draw(editor, width, height, font);
                    unsafe { glFinish() };
                    samples[index].push(start.elapsed());
                }
            }
        }
        for (index, samples) in samples.iter().enumerate() {
            let stats = Distribution::from_durations(samples).ok_or("No benchmark samples")?;
            println!(
                "Occlusion benchmark -- enabled {} synchronized p50 {:.3} p95 {:.3} ms, {} samples",
                index == 1,
                stats.median_ms,
                stats.p95_ms,
                stats.samples
            );
        }
    }
    force_off(false);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::Transform;

    fn camera() -> Camera {
        Camera {
            position: V3::default(),
            yaw: 0.,
            pitch: 0.,
            roll: 0.,
            vertical_fov: 45.,
        }
    }

    #[test]
    fn static_mesh_occludes_only_inside_its_triangles() {
        use gana_core::{Mesh, MeshAsset, SceneObject};
        let mesh = Mesh::new(
            vec![[-8., -6., 0.], [8., -6., 0.], [0., 8., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let mut scene = Scene::default();
        let id = scene
            .add_asset(MeshAsset::new("Wall".into(), mesh).unwrap())
            .unwrap();
        for (index, (position, mesh)) in [
            ([0., 0., 8.], Some(id)),
            ([0., 0., 16.], None),
            ([12., 8., 16.], None),
        ]
        .into_iter()
        .enumerate()
        {
            scene.objects.push(SceneObject {
                id: index as u64 + 1,
                parent: None,
                mesh,
                material: None,
                name: "Object".into(),
                transform: Transform {
                    position,
                    ..Default::default()
                },
            });
        }
        let worlds = scene.world_transforms().unwrap();
        let candidates = [(0, scene.asset(id)), (1, None), (2, None)];
        assert_eq!(
            culled(&scene, &worlds, &candidates, camera(), 1000, 600, None),
            [1]
        );
        assert_eq!(
            stats(),
            OcclusionStats {
                occluders: 1,
                mesh_triangles: 1,
                culled: 1
            }
        );
        scene.objects[0].material = Some(gana_core::Material {
            base_color: [1., 1., 1., 0.5],
            ..Default::default()
        });
        let candidates = [(0, scene.asset(id)), (1, None), (2, None)];
        assert!(culled(&scene, &worlds, &candidates, camera(), 1000, 600, None).is_empty());
        assert_eq!(stats(), OcclusionStats::default());
    }

    #[test]
    fn dense_mesh_occlusion_respects_triangle_budget() {
        let mesh = gana_core::Mesh::new(
            vec![[-8., -6., 0.], [8., -6., 0.], [0., 8., 0.]],
            vec![[0, 1, 2]; MAX_MESH_TRIANGLES * 3 + 1],
        )
        .unwrap();
        let projection = Projection::new(camera(), 1000, 600).unwrap();
        let world = Affine::from_transform(&Transform {
            position: [0., 0., 8.],
            ..Default::default()
        });
        let mut grid = DepthGrid::new(1000, 600);
        let tested = grid.add_mesh(&projection, world, &mesh);
        assert!(tested > 0 && tested <= MAX_MESH_TRIANGLES);
        let behind = Affine::from_transform(&Transform {
            position: [0., 0., 16.],
            ..Default::default()
        });
        assert!(grid.hidden(projection.bounds(CUBE, behind).unwrap()));
    }

    #[test]
    fn rejects_near_crossings_and_preserves_uncovered_cells() {
        let projection = Projection::new(camera(), 1000, 600).unwrap();
        assert!(projection.bounds(CUBE, Affine::default()).is_none());
        let wall = Affine::from_transform(&Transform {
            position: [0., 0., 8.],
            scale: [8., 6., 1.],
            ..Transform::default()
        });
        let behind = Affine::from_transform(&Transform {
            position: [0., 0., 16.],
            ..Transform::default()
        });
        let side = Affine::from_transform(&Transform {
            position: [12., 0., 16.],
            ..Transform::default()
        });
        let mut grid = DepthGrid::new(1000, 600);
        grid.add_cube(projection.bounds(CUBE, wall).unwrap());
        assert!(grid.hidden(projection.bounds(CUBE, behind).unwrap()));
        assert!(!grid.hidden(projection.bounds(CUBE, side).unwrap()));
        assert!(!grid.hidden(projection.bounds(CUBE, wall).unwrap()));
    }

    #[test]
    fn transparent_occluders_and_selected_objects_are_preserved() {
        use gana_core::{Material, SceneObject};
        let mut scene = Scene::default();
        for i in 0..2 {
            scene.objects.push(SceneObject {
                id: i + 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Cube".into(),
                transform: Transform::default(),
            });
        }
        let transforms = [
            Affine::from_transform(&Transform {
                position: [0., 0., 8.],
                scale: [8., 6., 1.],
                ..Transform::default()
            }),
            Affine::from_transform(&Transform {
                position: [0., 0., 16.],
                ..Transform::default()
            }),
        ];
        let candidates = [(0, None), (1, None)];
        assert_eq!(
            culled(&scene, &transforms, &candidates, camera(), 1000, 600, None),
            vec![1]
        );
        assert!(culled(
            &scene,
            &transforms,
            &candidates,
            camera(),
            1000,
            600,
            Some(1)
        )
        .is_empty());
        scene.objects[0].material = Some(Material {
            base_color: [1., 1., 1., 0.5],
            ..Material::default()
        });
        assert!(culled(&scene, &transforms, &candidates, camera(), 1000, 600, None).is_empty());
    }

    #[test]
    fn tilted_faces_do_not_fill_their_bounding_rectangle() {
        let p = Point {
            x: 0.5,
            y: 0.1,
            z: 2.,
        };
        let face = [
            p,
            Point {
                x: 0.9,
                y: 0.5,
                ..p
            },
            Point {
                x: 0.5,
                y: 0.9,
                ..p
            },
            Point {
                x: 0.1,
                y: 0.5,
                ..p
            },
        ];
        assert!(inside(face, 0.5, 0.5, 0.001));
        assert!(!inside(face, 0.15, 0.15, 0.001));
    }
}
