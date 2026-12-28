//! Shared OpenGL camera math for editor and runtime rendering.
use crate::{MaterialFrame, WorldTerrainView};

/// Perspective lens settings for runtime camera resolution.
#[derive(Clone, Copy, Debug)]
pub struct CameraLens {
    /// Vertical field of view in radians.
    pub vertical_fov: f32,
    pub viewport: [u32; 2],
    /// Near and far distances in local world units.
    pub clip: [f32; 2],
}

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

/// Validated perspective camera shared by visibility, terrain and shading.
#[derive(Clone, Copy, Debug)]
pub struct RenderCamera {
    position: [f32; 3],
    right: [f32; 3],
    up: [f32; 3],
    forward: [f32; 3],
    near: f32,
    far: f32,
    viewport: [u32; 2],
    vertical_fov: f32,
    projection: [f32; 16],
    view: [f32; 16],
    view_projection: [f32; 16],
}

impl RenderCamera {
    /// Build a level-horizon camera from a runtime follow or authored pose.
    /// The lens FOV is in radians. At the poles the right axis is fixed.
    pub fn from_pose(
        pose: crate::CameraPose,
        vertical_fov: f32,
        viewport: [u32; 2],
        clip: [f32; 2],
    ) -> Result<Self, String> {
        let normalize = |v: [f32; 3]| -> Result<[f32; 3], String> {
            let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            if !length.is_finite() || length <= 1e-6 {
                return Err("Invalid camera pose direction".into());
            }
            Ok(v.map(|x| x / length))
        };
        let forward = normalize(pose.forward)?;
        let horizontal = forward[0].hypot(forward[2]);
        let right = if horizontal > 1e-6 {
            [-forward[2] / horizontal, 0., forward[0] / horizontal]
        } else {
            normalize([
                -1. + forward[0] * forward[0],
                forward[0] * forward[1],
                forward[0] * forward[2],
            ])?
        };
        let up = [
            right[1] * forward[2] - right[2] * forward[1],
            right[2] * forward[0] - right[0] * forward[2],
            right[0] * forward[1] - right[1] * forward[0],
        ];
        Self::perspective(
            pose.position,
            [right, up, forward],
            vertical_fov,
            viewport,
            clip,
        )
    }

    /// Preserve the full cinematic rotation, including roll. Cinematic FOV
    /// is authored in degrees.
    pub fn from_cinematic_pose(
        pose: crate::CinematicPose,
        viewport: [u32; 2],
        clip: [f32; 2],
    ) -> Result<Self, String> {
        let basis = [
            pose.rotation.rotate_vector([-1., 0., 0.]),
            pose.rotation.rotate_vector([0., 1., 0.]),
            pose.rotation.rotate_vector([0., 0., 1.]),
        ];
        Self::perspective(
            pose.position,
            basis,
            pose.vertical_fov.to_radians(),
            viewport,
            clip,
        )
    }

    /// Construct a camera from a double-precision world position in the
    /// supplied origin's current local frame.
    pub fn from_world_position(
        origin: gana_core::WorldOrigin,
        position: [f64; 3],
        basis: [[f32; 3]; 3],
        vertical_fov: f32,
        viewport: [u32; 2],
        clip: [f32; 2],
    ) -> Result<Self, String> {
        Self::perspective(
            origin.to_local(position)?,
            basis,
            vertical_fov,
            viewport,
            clip,
        )
    }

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
            right,
            up,
            forward,
            near,
            far,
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
    pub fn basis(self) -> [[f32; 3]; 3] {
        [self.right, self.up, self.forward]
    }
    pub fn vertical_fov(self) -> f32 {
        self.vertical_fov
    }
    pub fn viewport(self) -> [u32; 2] {
        self.viewport
    }

    /// Move this camera into a rebased local frame. The caller must apply the
    /// same delta to scene geometry and lights before rendering the next frame.
    pub fn shifted_origin(self, delta: [f32; 3]) -> Result<Self, String> {
        let position = crate::spatial_origin::shifted_position(self.position, delta)?;
        Self::perspective(
            position,
            [self.right, self.up, self.forward],
            self.vertical_fov,
            self.viewport,
            [self.near, self.far],
        )
    }

    /// Move the camera through the existing scene without rebasing world geometry.
    pub fn translated(self, offset: [f32; 3]) -> Result<Self, String> {
        let position = std::array::from_fn(|i| self.position[i] + offset[i]);
        Self::perspective(
            position,
            [self.right, self.up, self.forward],
            self.vertical_fov,
            self.viewport,
            [self.near, self.far],
        )
    }

    /// Return a world-space unit ray for OpenGL normalized device coordinates.
    /// Coordinates outside the viewport are allowed for drag operations.
    pub fn ray_at_ndc(self, ndc: [f32; 2]) -> Option<[f32; 3]> {
        if !ndc.iter().all(|v| v.is_finite()) {
            return None;
        }
        let x = ndc[0] / self.projection[0];
        let y = ndc[1] / self.projection[5];
        let direction: [f32; 3] =
            std::array::from_fn(|i| self.forward[i] + self.right[i] * x + self.up[i] * y);
        let length = direction.iter().map(|v| v * v).sum::<f32>().sqrt();
        if !length.is_finite() || length <= 0. {
            return None;
        }
        Some(direction.map(|v| v / length))
    }

    /// Return the visible portion of a picking ray, clipped to the camera's
    /// near and far planes. The endpoints are in the camera's local world frame.
    pub fn ray_segment_at_ndc(self, ndc: [f32; 2]) -> Option<[[f32; 3]; 2]> {
        let direction = self.ray_at_ndc(ndc)?;
        let depth: f32 = (0..3).map(|i| direction[i] * self.forward[i]).sum();
        if !depth.is_finite() || depth <= 0. {
            return None;
        }
        let points = [self.near, self.far].map(|plane| {
            let distance = plane / depth;
            std::array::from_fn(|i| self.position[i] + direction[i] * distance)
        });
        points
            .iter()
            .flatten()
            .all(|v| v.is_finite())
            .then_some(points)
    }

    /// Project a world point to NDC. Points before the near plane are rejected.
    /// X and Y may lie outside the viewport.
    pub fn project_to_ndc(self, point: [f32; 3]) -> Option<[f32; 2]> {
        let delta: [f32; 3] = std::array::from_fn(|i| point[i] - self.position[i]);
        let dot = |basis: [f32; 3]| (0..3).map(|i| delta[i] * basis[i]).sum::<f32>();
        let depth = dot(self.forward);
        if !depth.is_finite() || depth < self.near {
            return None;
        }
        let ndc = [
            dot(self.right) * self.projection[0] / depth,
            dot(self.up) * self.projection[5] / depth,
        ];
        ndc.iter().all(|v| v.is_finite()).then_some(ndc)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothed_session_camera_preserves_history_on_invalid_lens() {
        let rig = crate::CameraRig {
            mode: crate::CameraMode::ThirdPerson,
            ..Default::default()
        };
        let mut smoothing = crate::CameraFollowSmoothing::default();
        let blocked = crate::CameraPose {
            position: [0., rig.eye_height, -1.],
            forward: [0., 0., 1.],
        };
        smoothing.apply(&rig, [0.; 3], blocked, 0.1).unwrap();
        let mut baseline = smoothing.clone();
        let session = crate::PlaySession::new(&Default::default(), [0.; 3]).unwrap();
        let invalid = CameraLens {
            vertical_fov: 0.,
            viewport: [800, 600],
            clip: [0.1, 100.],
        };
        assert!(session
            .render_camera_smoothed(&rig, [0., 0.], invalid, 0.1, &mut smoothing)
            .is_err());
        let clear = crate::CameraPose {
            position: [0., rig.eye_height, -4.],
            ..blocked
        };
        assert_eq!(
            smoothing.apply(&rig, [0.; 3], clear, 0.1).unwrap(),
            baseline.apply(&rig, [0.; 3], clear, 0.1).unwrap(),
        );
        let lens = CameraLens {
            vertical_fov: 1.,
            ..invalid
        };
        assert!(session
            .render_camera_smoothed(&rig, [0., 0.], lens, 0.1, &mut smoothing)
            .is_ok());
    }

    #[test]
    fn session_render_camera_uses_cinematic_lens_then_restores_rig() {
        let sequence = crate::CameraSequence::new(
            vec![crate::CameraKey {
                time: 0.,
                position: [2., 3., 4.],
                rotation: gana_core::Rotation::from_xyzw([0., 0., 0.70710677, 0.70710677]).unwrap(),
                vertical_fov: 90.,
            }],
            crate::CameraInterpolation::Linear,
        )
        .unwrap();
        let timeline = crate::CinematicTimeline::new(sequence, vec![], 1.).unwrap();
        let mut session = crate::PlaySession::new(&Default::default(), [0.; 3]).unwrap();
        let rig = crate::CameraRig::default();
        let before = session
            .render_camera(&rig, 0., 0., 1., [800, 600], [0.1, 100.])
            .unwrap();
        session.start_cinematic(timeline, false);
        let active = session
            .render_camera(&rig, 0., 0., 1., [800, 600], [0.1, 100.])
            .unwrap();
        assert!((active.projection_matrix()[5] - 1.).abs() < 0.0001);
        let smoothed = session
            .render_camera_smoothed(
                &rig,
                [0., 0.],
                CameraLens {
                    vertical_fov: 0.5,
                    viewport: [800, 600],
                    clip: [0.1, 100.],
                },
                0.1,
                &mut Default::default(),
            )
            .unwrap();
        assert_eq!(smoothed.view_projection(), active.view_projection());
        assert_ne!(active.view_matrix(), before.view_matrix());
        session.stop_cinematic();
        let restored = session
            .render_camera(&rig, 0., 0., 1., [800, 600], [0.1, 100.])
            .unwrap();
        assert_eq!(restored.view_projection(), before.view_projection());
    }

    #[test]
    fn play_session_rebase_preserves_authored_camera_projection() {
        let scene = gana_core::Scene {
            scene_camera: Some(gana_core::SceneCamera {
                position: [5000., 3., 0.],
                yaw: 0.,
                pitch: 0.,
            }),
            ..Default::default()
        };
        let mut session = crate::PlaySession::new(&scene, [5000., 0., 0.]).unwrap();
        let mut origin = gana_core::WorldOrigin::new(1024., 2048.).unwrap();
        let pose = session.scene_camera_pose().unwrap().unwrap();
        let camera = RenderCamera::from_pose(pose, 1., [1280, 720], [0.1, 100.]).unwrap();
        let point = [5001., 4., 10.];
        let expected = camera.project_to_ndc(point).unwrap();
        let shift = session.rebase_at_character(&mut origin).unwrap().unwrap();
        let rebased = RenderCamera::from_pose(
            session.scene_camera_pose().unwrap().unwrap(),
            1.,
            [1280, 720],
            [0.1, 100.],
        )
        .unwrap();
        let actual = rebased
            .project_to_ndc(std::array::from_fn(|i| point[i] - shift[i]))
            .unwrap();
        assert!((actual[0] - expected[0]).abs() < 0.0001);
        assert!((actual[1] - expected[1]).abs() < 0.0001);
    }

    #[test]
    fn picking_segments_end_on_clip_planes_at_viewport_edges() {
        let camera = camera();
        for ndc in [[0., 0.], [-1., 1.], [1.5, -2.]] {
            let segment = camera.ray_segment_at_ndc(ndc).unwrap();
            for (point, z) in segment.into_iter().zip([-1., 1.]) {
                let clip = transform(camera.view_projection(), [point[0], point[1], point[2], 1.]);
                assert!((clip[0] / clip[3] - ndc[0]).abs() < 0.0001);
                assert!((clip[1] / clip[3] - ndc[1]).abs() < 0.0001);
                assert!((clip[2] / clip[3] - z).abs() < 0.0001);
            }
        }
        assert!(camera.ray_segment_at_ndc([f32::INFINITY, 0.]).is_none());
    }

    #[test]
    fn runtime_pose_handles_poles_and_rejects_invalid_directions() {
        for forward in [[0., 0., 1.], [0., 1., 0.], [0., -1., 0.], [2., 0., 0.]] {
            let pose = crate::CameraPose {
                position: [1., 2., 3.],
                forward,
            };
            let camera = RenderCamera::from_pose(pose, 1., [800, 600], [0.1, 100.]).unwrap();
            let ray = camera.ray_at_ndc([0., 0.]).unwrap();
            assert_eq!(ray, camera.forward());
        }
        for forward in [[0.; 3], [f32::NAN, 0., 1.]] {
            let pose = crate::CameraPose {
                position: [0.; 3],
                forward,
            };
            assert!(RenderCamera::from_pose(pose, 1., [800, 600], [0.1, 100.]).is_err());
        }
    }

    #[test]
    fn cinematic_pose_preserves_roll_and_degree_fov() {
        let rotation = gana_core::Rotation::from_xyzw([0., 0., 0.70710677, 0.70710677]).unwrap();
        let pose = crate::CinematicPose {
            position: [0.; 3],
            rotation,
            vertical_fov: 90.,
        };
        let camera = RenderCamera::from_cinematic_pose(pose, [800, 800], [0.1, 100.]).unwrap();
        let ray = camera.ray_at_ndc([1., 0.]).unwrap();
        assert!((ray[1] + std::f32::consts::FRAC_1_SQRT_2).abs() < 0.0001);
        assert!((camera.projection_matrix()[5] - 1.).abs() < 0.0001);
    }

    #[test]
    fn world_camera_construction_matches_rebased_local_camera() {
        let mut origin = gana_core::WorldOrigin::new(1024., 2048.).unwrap();
        let world = [1_000_000_000.25, 3., -1_000_000_000.5];
        let delta = origin.rebase_exact(world).unwrap().unwrap();
        let basis = [[-1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        let from_world =
            RenderCamera::from_world_position(origin, world, basis, 1., [1280, 720], [0.1, 1000.])
                .unwrap();
        let local = origin.to_local(world).unwrap();
        let direct =
            RenderCamera::perspective(local, basis, 1., [1280, 720], [0.1, 1000.]).unwrap();
        assert_eq!(from_world.view_projection(), direct.view_projection());
        assert!(delta[0].abs() > 1e8);
        assert!(RenderCamera::from_world_position(
            origin,
            [f64::NAN, 0., 0.],
            basis,
            1.,
            [1280, 720],
            [0.1, 1000.],
        )
        .is_err());
    }

    #[test]
    fn translated_camera_moves_without_rebasing_scene() {
        let camera = camera();
        let offset = [4., 0., -2.];
        let translated = camera.translated(offset).unwrap();
        assert_eq!(camera.projection_matrix(), translated.projection_matrix());
        assert_eq!(camera.forward(), translated.forward());
        assert_ne!(camera.view_projection(), translated.view_projection());
        assert!(camera.translated([f32::NAN, 0., 0.]).is_err());
    }

    #[test]
    fn rebased_camera_preserves_projection_and_rejects_invalid_shifts() {
        let camera = camera();
        let delta = [1024., -2048., 4096.];
        let shifted = camera.shifted_origin(delta).unwrap();
        let point = [3., 4., 14.];
        let shifted_point = std::array::from_fn(|i| point[i] - delta[i]);
        let before = camera.project_to_ndc(point).unwrap();
        let after = shifted.project_to_ndc(shifted_point).unwrap();
        assert!((before[0] - after[0]).abs() < 0.0001);
        assert!((before[1] - after[1]).abs() < 0.0001);
        assert_eq!(camera.projection_matrix(), shifted.projection_matrix());
        assert_eq!(
            camera.ray_at_ndc([0.5, -0.5]),
            shifted.ray_at_ndc([0.5, -0.5])
        );
        assert!(camera.shifted_origin([f32::NAN, 0., 0.]).is_err());
    }

    #[test]
    fn ndc_rays_round_trip_visible_and_offscreen_points() {
        let camera = camera();
        for ndc in [[0., 0.], [1., -1.], [-2., 1.5]] {
            let ray = camera.ray_at_ndc(ndc).unwrap();
            let point = std::array::from_fn(|i| camera.position[i] + ray[i] * 10.);
            let projected = camera.project_to_ndc(point).unwrap();
            assert!((projected[0] - ndc[0]).abs() < 0.0001);
            assert!((projected[1] - ndc[1]).abs() < 0.0001);
        }
        assert!(camera.ray_at_ndc([f32::NAN, 0.]).is_none());
        assert!(camera.project_to_ndc(camera.position).is_none());
        assert!(camera.project_to_ndc([2., 3., f32::NAN]).is_none());
    }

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
