//! Shared OpenGL camera math for editor and runtime rendering.
use crate::{MaterialFrame, WorldTerrainView};

/// Build a column-major OpenGL view matrix from an orthonormal world basis.
/// The camera looks along `forward` and OpenGL camera space looks down -Z.
pub fn render_view_matrix(
    position: [f32; 3],
    right: [f32; 3],
    up: [f32; 3],
    forward: [f32; 3],
) -> [f32; 16] {
    let dot = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f32>();
    [
        right[0],
        up[0],
        -forward[0],
        0.,
        right[1],
        up[1],
        -forward[1],
        0.,
        right[2],
        up[2],
        -forward[2],
        0.,
        -dot(right, position),
        -dot(up, position),
        dot(forward, position),
        1.,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_drives_terrain_preparation_and_scene_lighting_together() {
        let mut scene = gana_core::Scene::default();
        let field = gana_core::HeightField::flat(9, 9, 1., 0.).unwrap();
        let mesh = scene
            .add_asset(
                gana_core::MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap(),
            )
            .unwrap();
        scene.terrains.push(gana_core::TerrainAsset { mesh, field });
        scene.objects.push(gana_core::SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Terrain".into(),
            transform: Default::default(),
        });
        let camera = RenderCamera::perspective(
            [4., 3., -5.],
            [[-1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            1.,
            [1280, 720],
            [0.1, 100.],
        )
        .unwrap();
        let frame = camera
            .scene_material_frame(&scene, &mut Default::default())
            .unwrap();
        let view = camera.ordered_world_view(&frame, 30., 2., 8, 128).unwrap();
        let mut terrain = crate::SceneTerrain::new(4).unwrap();
        let prepared = terrain
            .prepare_world_ordered(
                &mut crate::RenderBatcher::default(),
                &scene,
                view.terrain,
                view.forward,
            )
            .unwrap();
        assert!(prepared.terrain.visible_terrain_instances > 0);
        assert!(!prepared.passes.opaque.is_empty());
        assert_eq!(view.terrain.view_projection, frame.view_projection);
    }

    fn camera() -> RenderCamera {
        RenderCamera::perspective(
            [2., 3., 4.],
            [[-1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            std::f32::consts::FRAC_PI_2,
            [1600, 800],
            [0.1, 100.],
        )
        .unwrap()
    }

    fn transform(m: [f32; 16], p: [f32; 4]) -> [f32; 4] {
        std::array::from_fn(|row| (0..4).map(|col| m[col * 4 + row] * p[col]).sum())
    }

    #[test]
    fn perspective_projects_eye_and_clip_planes_in_opengl_coordinates() {
        let cam = camera();
        let eye = transform(cam.view_matrix(), [2., 3., 4., 1.]);
        assert_eq!(eye, [0., 0., 0., 1.]);
        for (point, expected) in [
            ([2., 3., 4.1, 1.], [0., 0., -1.]),
            ([2., 3., 104., 1.], [0., 0., 1.]),
            ([-2., 5., 6., 1.], [1., 1., 0.]),
        ] {
            let clip = transform(cam.view_projection(), point);
            for i in 0..2 {
                assert!((clip[i] / clip[3] - expected[i]).abs() < 0.0001);
            }
            if expected[2] != 0. {
                assert!((clip[2] / clip[3] - expected[2]).abs() < 0.0001);
            }
        }
    }

    #[test]
    fn invalid_cameras_and_world_limits_are_rejected() {
        let make = |position, right, up, forward, fov, viewport, near, far| {
            RenderCamera::perspective(position, [right, up, forward], fov, viewport, [near, far])
        };
        let p = [0.; 3];
        let r = [-1., 0., 0.];
        let u = [0., 1., 0.];
        let f = [0., 0., 1.];
        assert!(make([f32::NAN, 0., 0.], r, u, f, 1., [1, 1], 0.1, 10.).is_err());
        assert!(make(p, p, u, f, 1., [1, 1], 0.1, 10.).is_err());
        assert!(make(p, [1., 0., 0.], u, f, 1., [1, 1], 0.1, 10.).is_err());
        assert!(make(p, r, u, f, f32::NAN, [1, 1], 0.1, 10.).is_err());
        assert!(make(p, r, u, f, 1., [1, 0], 0.1, 10.).is_err());
        assert!(make(p, r, u, f, 1., [1, 1], 1., 1.).is_err());
        assert!(camera().terrain_view(0., 1., 0, 1).is_err());
        assert!(camera().terrain_view(1., f32::NAN, 0, 1).is_err());
        assert!(camera().terrain_view(1., 1., 0, 0).is_err());
    }

    #[test]
    fn ordered_world_uses_one_camera_and_rejects_mismatched_material() {
        let cam = camera();
        let frame = cam.material_frame(Default::default()).unwrap();
        let view = cam.ordered_world_view(&frame, 100., 2., 4, 1000).unwrap();
        assert_eq!(view.terrain.view_projection, frame.view_projection);
        assert_eq!(view.terrain.camera, frame.eye);
        assert_eq!(view.forward, [0., 0., 1.]);
        assert_eq!(view.terrain.lod.viewport_height, 800);
        let mut wrong = frame;
        wrong.eye[0] += 1.;
        assert!(cam.ordered_world_view(&wrong, 100., 2., 4, 1000).is_err());
    }

    #[test]
    fn scene_frame_selects_lights_intersecting_the_camera_frustum() {
        let scene = gana_core::Scene {
            point_lights: vec![
                gana_core::PointLight {
                    position: [2., 3., 14.],
                    radius: 1.,
                    ..Default::default()
                },
                gana_core::PointLight {
                    position: [2., 3., -20.],
                    radius: 1.,
                    ..Default::default()
                },
                gana_core::PointLight {
                    position: [2., 3., 3.],
                    radius: 2.,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut selector = crate::MaterialLightSelector::default();
        let frame = camera()
            .scene_material_frame(&scene, &mut selector)
            .unwrap();
        assert_eq!(frame.local_lights.counts(), (2, 0));
        assert!(frame.local_lights.point_position[..2]
            .iter()
            .all(|p| p[2] != -20.));
        assert!(camera()
            .ordered_world_view(&frame, 100., 2., 4, 1000)
            .is_ok());
    }
}

/// Validated perspective camera shared by visibility, terrain and shading.
#[derive(Clone, Copy, Debug)]
pub struct RenderCamera {
    position: [f32; 3],
    forward: [f32; 3],
    viewport: [u32; 2],
    vertical_fov: f32,
    projection: [f32; 16],
    view: [f32; 16],
    view_projection: [f32; 16],
}

impl RenderCamera {
    /// The basis must be orthonormal, with right cross forward pointing up.
    /// FOV is in radians and clip depth follows OpenGL's -1 to 1 convention.
    pub fn perspective(
        position: [f32; 3],
        basis: [[f32; 3]; 3],
        vertical_fov: f32,
        viewport: [u32; 2],
        clip: [f32; 2],
    ) -> Result<Self, String> {
        let [right, up, forward] = basis;
        let [near, far] = clip;
        let dot = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f32>();
        let cross = [
            right[1] * forward[2] - right[2] * forward[1],
            right[2] * forward[0] - right[0] * forward[2],
            right[0] * forward[1] - right[1] * forward[0],
        ];
        if !position
            .iter()
            .chain(&right)
            .chain(&up)
            .chain(&forward)
            .all(|v| v.is_finite())
            || [right, up, forward]
                .iter()
                .any(|&v| (dot(v, v) - 1.).abs() > 0.001)
            || [
                dot(right, up),
                dot(right, forward),
                dot(up, forward),
                dot(cross, up) - 1.,
            ]
            .iter()
            .any(|v| v.abs() > 0.001)
            || viewport.contains(&0)
            || !(0.001..std::f32::consts::PI).contains(&vertical_fov)
            || !near.is_finite()
            || !far.is_finite()
            || near <= 0.
            || far <= near
        {
            return Err("Invalid perspective render camera".into());
        }
        let aspect = viewport[0] as f32 / viewport[1] as f32;
        let f = 1. / (vertical_fov * 0.5).tan();
        let depth = near - far;
        let projection = [
            f / aspect,
            0.,
            0.,
            0.,
            0.,
            f,
            0.,
            0.,
            0.,
            0.,
            (far + near) / depth,
            -1.,
            0.,
            0.,
            2. * far * near / depth,
            0.,
        ];
        let view = render_view_matrix(position, right, up, forward);
        let view_projection = std::array::from_fn(|index| {
            let (column, row) = (index / 4, index % 4);
            (0..4)
                .map(|k| projection[k * 4 + row] * view[column * 4 + k])
                .sum()
        });
        if !projection
            .iter()
            .chain(&view)
            .chain(&view_projection)
            .all(|v| v.is_finite())
        {
            return Err("Render camera matrix exceeds numeric limits".into());
        }
        Ok(Self {
            position,
            forward,
            viewport,
            vertical_fov,
            projection,
            view,
            view_projection,
        })
    }

    pub fn view_matrix(self) -> [f32; 16] {
        self.view
    }
    pub fn projection_matrix(self) -> [f32; 16] {
        self.projection
    }
    pub fn view_projection(self) -> [f32; 16] {
        self.view_projection
    }
    pub fn forward(self) -> [f32; 3] {
        self.forward
    }
    pub fn viewport(self) -> [u32; 2] {
        self.viewport
    }

    pub fn material_frame(
        self,
        lighting: gana_core::SceneLighting,
    ) -> Result<MaterialFrame, String> {
        MaterialFrame::from_scene_lighting(self.view_projection, self.position, lighting)
    }

    /// Select scene lights with the camera frustum and retain selection history.
    pub fn scene_material_frame(
        self,
        scene: &gana_core::Scene,
        selector: &mut crate::MaterialLightSelector,
    ) -> Result<MaterialFrame, String> {
        let frustum = crate::ViewFrustum::from_view_projection(self.view_projection)?;
        MaterialFrame::from_scene(
            self.view_projection,
            self.position,
            scene,
            selector,
            |center, radius| frustum.intersects_sphere(center, radius),
        )
    }

    pub fn terrain_view(
        self,
        radius: f32,
        max_pixels: f32,
        max_new_chunks: usize,
        max_instances: usize,
    ) -> Result<WorldTerrainView, String> {
        if !radius.is_finite()
            || radius <= 0.
            || !max_pixels.is_finite()
            || max_pixels <= 0.
            || max_instances == 0
        {
            return Err("Invalid world camera limits".into());
        }
        Ok(WorldTerrainView {
            camera: self.position,
            view_projection: self.view_projection,
            radius,
            lod: gana_core::TerrainLodView {
                vertical_fov: self.vertical_fov,
                viewport_height: self.viewport[1],
                max_pixels,
            },
            max_new_chunks,
            max_instances,
        })
    }

    /// Construct an ordered world view using the same camera for terrain and shading.
    pub fn ordered_world_view<'a>(
        self,
        material: &'a MaterialFrame,
        radius: f32,
        max_pixels: f32,
        max_new_chunks: usize,
        max_instances: usize,
    ) -> Result<crate::GlOrderedWorldView<'a>, String> {
        material.validate()?;
        if material.eye != self.position || material.view_projection != self.view_projection {
            return Err("Material frame does not match render camera".into());
        }
        Ok(crate::GlOrderedWorldView {
            terrain: self.terrain_view(radius, max_pixels, max_new_chunks, max_instances)?,
            forward: self.forward,
            material,
        })
    }
}
