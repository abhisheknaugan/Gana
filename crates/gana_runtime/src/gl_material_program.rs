//! OpenGL program for the shared instanced material shaders.
use crate::{
    RenderSurface, SurfaceTextureSet, INSTANCED_MATERIAL_FRAGMENT, INSTANCED_MATERIAL_VERTEX,
};
use std::{collections::BTreeMap, ffi::CString, marker::PhantomData, rc::Rc};

#[derive(Clone, Copy)]
pub struct GlMaterialApi {
    pub textures: crate::GlTextureApi,
    pub create_shader: unsafe extern "system" fn(u32) -> u32,
    pub shader_source: unsafe extern "system" fn(u32, i32, *const *const u8, *const i32),
    pub compile_shader: unsafe extern "system" fn(u32),
    pub shader_iv: unsafe extern "system" fn(u32, u32, *mut i32),
    pub shader_log: unsafe extern "system" fn(u32, i32, *mut i32, *mut u8),
    pub delete_shader: unsafe extern "system" fn(u32),
    pub create_program: unsafe extern "system" fn() -> u32,
    pub attach_shader: unsafe extern "system" fn(u32, u32),
    pub link_program: unsafe extern "system" fn(u32),
    pub program_iv: unsafe extern "system" fn(u32, u32, *mut i32),
    pub program_log: unsafe extern "system" fn(u32, i32, *mut i32, *mut u8),
    pub delete_program: unsafe extern "system" fn(u32),
    pub use_program: unsafe extern "system" fn(u32),
    pub uniform_location: unsafe extern "system" fn(u32, *const u8) -> i32,
    pub uniform_1i: unsafe extern "system" fn(i32, i32),
    pub uniform_1f: unsafe extern "system" fn(i32, f32),
    pub uniform_3fv: unsafe extern "system" fn(i32, i32, *const f32),
    pub uniform_4fv: unsafe extern "system" fn(i32, i32, *const f32),
    pub uniform_matrix_4fv: unsafe extern "system" fn(i32, i32, u8, *const f32),
    pub get_error: unsafe extern "system" fn() -> u32,
}

/// Column-major view-projection matrix and linear light colors.
#[derive(Clone, Copy, Debug)]
pub struct MaterialFrame {
    pub view_projection: [f32; 16],
    pub eye: [f32; 3],
    /// World-space direction toward the light.
    pub light_direction: [f32; 3],
    pub light_color: [f32; 3],
    pub ambient_color: [f32; 3],
    pub sky_color: [f32; 3],
    pub ground_color: [f32; 3],
    pub environment_reflection: f32,
    /// Cloud coverage used by the shared procedural environment.
    pub cloud_coverage: f32,
    pub fog: gana_core::FogSettings,
    pub surface_wetness: f32,
    pub local_lights: crate::MaterialLocalLights,
}

impl MaterialFrame {
    /// Map the scene's directional and ambient intensities to neutral linear
    /// light colors. Exposure and environment reflections belong to compositing.
    pub fn from_scene_lighting(
        view_projection: [f32; 16],
        eye: [f32; 3],
        lighting: gana_core::SceneLighting,
    ) -> Result<Self, String> {
        lighting.validate()?;
        let frame = Self {
            view_projection,
            eye,
            light_direction: lighting.direction,
            light_color: [lighting.intensity; 3],
            ambient_color: [lighting.ambient; 3],
            sky_color: lighting.environment.sky,
            ground_color: lighting.environment.ground,
            environment_reflection: lighting.environment.reflection,
            cloud_coverage: lighting.cloud_coverage,
            fog: lighting.fog,
            surface_wetness: 0.,
            local_lights: Default::default(),
        };
        frame.validate()?;
        Ok(frame)
    }

    /// Build a frame from saved lighting and the lights visible to this view.
    /// The selector retains its history across frames until explicitly reset.
    pub fn from_scene(
        view_projection: [f32; 16],
        eye: [f32; 3],
        scene: &gana_core::Scene,
        selector: &mut crate::MaterialLightSelector,
        intersects: impl FnMut([f32; 3], f32) -> bool,
    ) -> Result<Self, String> {
        let mut frame = Self::from_scene_lighting(view_projection, eye, scene.lighting)?;
        frame.local_lights = selector.select(scene, eye, intersects)?;
        Ok(frame)
    }

    pub fn validate(&self) -> Result<(), String> {
        self.fog.validate()?;
        if !(0.0..=1.0).contains(&self.surface_wetness) {
            return Err("Invalid surface wetness".into());
        }
        if !self
            .view_projection
            .iter()
            .chain(&self.eye)
            .chain(&self.light_direction)
            .chain(&self.light_color)
            .chain(&self.ambient_color)
            .chain(&self.sky_color)
            .chain(&self.ground_color)
            .all(|v| v.is_finite())
            || self
                .light_color
                .iter()
                .chain(&self.ambient_color)
                .any(|v| *v < 0.)
            || !self
                .sky_color
                .iter()
                .chain(&self.ground_color)
                .all(|v| (0.0..=1.0).contains(v))
            || !(0.0..=4.0).contains(&self.environment_reflection)
            || !(0.0..=1.0).contains(&self.cloud_coverage)
            || self.light_direction.iter().map(|v| v * v).sum::<f32>() < 1e-10
        {
            return Err("Invalid material frame".into());
        }
        Ok(())
    }
}

pub struct GlMaterialProgram {
    api: GlMaterialApi,
    program: u32,
    depth: bool,
    reflection_clouds: Option<crate::reflection_clouds::GlReflectionClouds>,
    reflection_probe: std::cell::RefCell<Option<Rc<crate::GlReflectionProbe>>>,
    water_started: std::time::Instant,
    water_state: std::cell::RefCell<Option<(f64, gana_core::WaterWaves)>>,
    water_frame_seconds: std::cell::Cell<f64>,
    water_waves: std::cell::RefCell<Option<gana_core::WaterWaves>>,
    water_uploaded_time: std::cell::Cell<Option<f64>>,
    water_capture: std::cell::RefCell<Option<crate::gl_water_capture::GlWaterCapture>>,
    water_view: std::cell::Cell<Option<crate::gl_water_capture::WaterSceneView>>,
    water_reflections: std::cell::Cell<crate::WaterReflectionSettings>,
    virtual_mask: std::cell::Cell<i32>,
    uniforms: BTreeMap<&'static str, i32>,
    frame_ready: std::cell::Cell<bool>,
    shadow: std::cell::Cell<Option<crate::DirectionalShadow>>,
    clustered: Option<crate::GlClusteredLights>,
    camera_clusters: Option<crate::gl_camera_clusters::CameraClusters>,
    _thread: PhantomData<Rc<()>>,
}

const VIRTUAL_TABLES: [&str; 5] = [
    "virtual_table",
    "virtual_normal_table",
    "virtual_mr_table",
    "virtual_emissive_table",
    "virtual_occlusion_table",
];
const VIRTUAL_SIZES: [&str; 5] = [
    "virtual_sizes[0]",
    "virtual_sizes[1]",
    "virtual_sizes[2]",
    "virtual_sizes[3]",
    "virtual_sizes[4]",
];
const VIRTUAL_SETTINGS: [&str; 5] = [
    "virtual_settings[0]",
    "virtual_settings[1]",
    "virtual_settings[2]",
    "virtual_settings[3]",
    "virtual_settings[4]",
];

const UNIFORMS: [&str; 83] = [
    "water_reflections",
    "water_scene_enabled",
    "water_scene_color",
    "water_scene_depth",
    "water_viewport",
    "water_projection",
    "reflection_probe_atlas",
    "reflection_probe_enabled",
    "reflection_probe_center",
    "reflection_probe_extents",
    "reflection_probe_size",
    "reflection_clouds",
    "cloud_coverage",
    "water_surface",
    "water_wave_count",
    "water_waves[0]",
    "water_motion[0]",
    "shadow_enabled",
    "shadow_map",
    "shadow_clip",
    "shadow_clip1",
    "shadow_clip2",
    "shadow_splits",
    "shadow_cascade_count",
    "cluster_enabled",
    "cluster_origin",
    "cluster_cell_size",
    "cluster_dimensions",
    "cluster_offsets",
    "cluster_indices",
    "cluster_points",
    "cluster_spots",
    "point_count",
    "spot_count",
    "point_position[0]",
    "point_color[0]",
    "spot_position[0]",
    "spot_color[0]",
    "spot_direction[0]",
    "spot_cone[0]",
    "view_projection",
    "eye_position",
    "light_direction",
    "light_color",
    "ambient_color",
    "sky_color",
    "ground_color",
    "environment_reflection",
    "fog_color",
    "fog_params",
    "surface_wetness",
    "base_color",
    "emissive",
    "roughness",
    "metallic",
    "normal_scale",
    "occlusion_strength",
    "base_map",
    "normal_map",
    "metallic_roughness_map",
    "emissive_map",
    "occlusion_map",
    "virtual_table",
    "virtual_normal_table",
    "virtual_mr_table",
    "virtual_emissive_table",
    "virtual_occlusion_table",
    "virtual_sizes[0]",
    "virtual_sizes[1]",
    "virtual_sizes[2]",
    "virtual_sizes[3]",
    "virtual_sizes[4]",
    "virtual_settings[0]",
    "virtual_settings[1]",
    "virtual_settings[2]",
    "virtual_settings[3]",
    "virtual_settings[4]",
    "virtual_mask",
    "has_base",
    "has_normal",
    "has_metallic_roughness",
    "has_emissive",
    "has_occlusion",
];

impl GlMaterialProgram {
    /// Set the cost and strength of screen-space water reflections.
    pub fn set_water_reflections(&self, settings: crate::WaterReflectionSettings) {
        self.water_reflections.set(settings);
    }

    /// Estimated resident color and depth capture payload, excluding driver overhead.
    pub fn water_capture_bytes(&self) -> usize {
        self.water_capture
            .borrow()
            .as_ref()
            .map_or(0, |capture| capture.bytes())
    }

    /// Configure optional screen-space water capture for this context.
    ///
    /// # Safety
    /// The functions must belong to the same current context as the program,
    /// which must remain current through destruction.
    pub unsafe fn configure_water_capture(
        &self,
        copy: crate::GlCopyTextureSubImage,
        get_integer: crate::GlGetInteger,
    ) {
        if !self.depth && self.water_capture.borrow().is_none() {
            *self.water_capture.borrow_mut() = Some(unsafe {
                crate::gl_water_capture::GlWaterCapture::new(self.api.textures, copy, get_integer)
            });
        }
    }

    pub(crate) fn capture_water_scene(&self, frame: &MaterialFrame) -> Result<(), String> {
        self.water_view.set(None);
        if let Some(capture) = self.water_capture.borrow_mut().as_mut() {
            self.water_view.set(capture.capture(frame)?);
        }
        Ok(())
    }

    pub(crate) fn clear_water_scene(&self) {
        self.water_view.set(None);
    }

    /// Install a captured probe for subsequent frames. An uncaptured probe
    /// falls back to the procedural environment. Use the same GL context.
    pub fn set_reflection_probe(
        &self,
        probe: Option<Rc<crate::GlReflectionProbe>>,
    ) -> Result<Option<Rc<crate::GlReflectionProbe>>, String> {
        if self.depth {
            return Err("Depth programs cannot use reflection probes".into());
        }
        Ok(self.reflection_probe.replace(probe))
    }

    pub(crate) fn is_depth(&self) -> bool {
        self.depth
    }
    /// # Safety
    /// The functions must belong to the context kept current on this thread
    /// for construction, use and destruction.
    pub unsafe fn new(api: GlMaterialApi) -> Result<Self, String> {
        unsafe { Self::build(api, false) }
    }

    /// Build the alpha-tested depth program used for directional shadow submission.
    /// The same context requirements as `new` apply.
    ///
    /// # Safety
    /// The API context must remain current on this thread through destruction.
    pub unsafe fn new_depth(api: GlMaterialApi) -> Result<Self, String> {
        unsafe { Self::build(api, true) }
    }

    unsafe fn build(api: GlMaterialApi, depth: bool) -> Result<Self, String> {
        let error = unsafe { (api.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        let fragment = if depth {
            include_str!("../shaders/directional_depth.frag")
        } else {
            INSTANCED_MATERIAL_FRAGMENT
        };
        let program = compile_gl_program(api, INSTANCED_MATERIAL_VERTEX, fragment)?;
        let mut uniforms = BTreeMap::new();
        for name in UNIFORMS {
            let c = CString::new(name).expect("static uniform name");
            let location = unsafe { (api.uniform_location)(program, c.as_ptr().cast()) };
            if location < 0 && !depth {
                unsafe {
                    (api.delete_program)(program);
                }
                return Err(format!("Missing material uniform {name}"));
            }
            uniforms.insert(name, location);
        }
        let result = Self {
            api,
            program,
            depth,
            reflection_clouds: None,
            reflection_probe: std::cell::RefCell::new(None),
            water_started: std::time::Instant::now(),
            water_state: std::cell::RefCell::new(None),
            water_frame_seconds: std::cell::Cell::new(0.),
            water_waves: std::cell::RefCell::new(None),
            water_uploaded_time: std::cell::Cell::new(None),
            water_capture: std::cell::RefCell::new(None),
            water_view: std::cell::Cell::new(None),
            water_reflections: std::cell::Cell::new(crate::WaterReflectionSettings::default()),
            virtual_mask: std::cell::Cell::new(0),
            uniforms,
            frame_ready: std::cell::Cell::new(false),
            shadow: std::cell::Cell::new(None),
            clustered: None,
            camera_clusters: None,
            _thread: PhantomData,
        };
        let mut result = result;
        if !depth {
            result.reflection_clouds =
                Some(unsafe { crate::reflection_clouds::GlReflectionClouds::new(api.textures) }?);
        }
        unsafe {
            (api.use_program)(program);
            (api.uniform_1i)(
                result.location("reflection_clouds"),
                crate::reflection_clouds::REFLECTION_CLOUD_UNIT as i32,
            );
            (api.uniform_1i)(result.location("water_scene_color"), 0);
            (api.uniform_1i)(result.location("water_scene_depth"), 1);
            (api.uniform_1i)(
                result.location("reflection_probe_atlas"),
                crate::reflection_clouds::REFLECTION_CLOUD_UNIT as i32,
            );
            (api.uniform_1i)(
                result.location("shadow_map"),
                crate::SHADOW_TEXTURE_UNIT as i32,
            );
            for (unit, name) in [
                "base_map",
                "normal_map",
                "metallic_roughness_map",
                "emissive_map",
                "occlusion_map",
            ]
            .into_iter()
            .enumerate()
            {
                (api.uniform_1i)(result.location(name), unit as i32);
            }
            for (unit, name) in [
                "cluster_offsets",
                "cluster_indices",
                "cluster_points",
                "cluster_spots",
            ]
            .into_iter()
            .enumerate()
            {
                (api.uniform_1i)(result.location(name), (unit + 5) as i32);
            }
            for (index, name) in VIRTUAL_TABLES.into_iter().enumerate() {
                (api.uniform_1i)(result.location(name), 10 + index as i32);
            }
        }
        result.check()?;
        Ok(result)
    }

    /// Set the shadow transform after binding the matching depth texture for sampling.
    /// Rebind the material frame before drawing.
    pub fn set_directional_shadow(&self, shadow: Option<crate::DirectionalShadow>) {
        self.shadow.set(shadow);
        self.frame_ready.set(false);
    }

    /// Use the simulation's water time and wave field for subsequent draws.
    /// Bind the next frame after changing this state.
    pub fn set_water_state(
        &self,
        seconds: f64,
        waves: &gana_core::WaterWaves,
    ) -> Result<(), String> {
        if !seconds.is_finite() {
            return Err("Invalid water time".into());
        }
        self.frame_ready.set(false);
        let mut state = self.water_state.borrow_mut();
        match state.as_mut() {
            Some((time, current)) => {
                *time = seconds;
                if current != waves {
                    *current = waves.clone();
                }
            }
            None => *state = Some((seconds, waves.clone())),
        }
        Ok(())
    }

    /// Return to the material program's realtime preview clock and scene waves.
    pub fn clear_water_state(&self) {
        *self.water_state.borrow_mut() = None;
        self.frame_ready.set(false);
    }

    fn location(&self, name: &str) -> i32 {
        self.uniforms[name]
    }
    fn check(&self) -> Result<(), String> {
        let error = unsafe { (self.api.get_error)() };
        if error == 0 {
            Ok(())
        } else {
            Err(format!("OpenGL material error 0x{error:04x}"))
        }
    }

    /// Opt into clustered lighting for points inside the supplied grid.
    /// Outside the grid, the frame's bounded local lights remain the fallback.
    /// Rebind the frame after replacing the snapshot.
    pub fn set_clustered_lights(&mut self, lights: Option<crate::GlClusteredLights>) {
        self.frame_ready.set(false);
        self.camera_clusters = None;
        self.clustered = lights;
    }

    /// Enable explicit camera-grid preparation before rendering.
    /// # Safety
    /// The API must belong to this program's current OpenGL context and remain
    /// valid through the program's destruction.
    pub unsafe fn enable_camera_clusters(
        &mut self,
        api: crate::GlClusterApi,
        config: crate::GlCameraClusterConfig,
    ) -> Result<(), String> {
        let state = crate::gl_camera_clusters::CameraClusters::new(api, config)?;
        self.frame_ready.set(false);
        self.clustered = None;
        self.camera_clusters = Some(state);
        Ok(())
    }

    /// Prepare or reuse the camera grid. Call before binding each frame.
    /// On failure the previous clustered snapshot is discarded.
    pub fn prepare_camera_clusters(
        &mut self,
        camera: [f32; 3],
        points: &[gana_core::PointLight],
        spots: &[gana_core::SpotLight],
    ) -> Result<crate::GlCameraClusterStats, String> {
        self.frame_ready.set(false);
        self.camera_clusters
            .as_mut()
            .ok_or("Camera clustering is not enabled")?
            .prepare(&mut self.clustered, camera, points, spots)
    }

    /// Update the installed snapshot without reallocating its GPU buffers.
    /// Rebind the frame before drawing after an update.
    pub fn update_clustered_lights(
        &mut self,
        frame: &crate::ClusteredLightFrame,
    ) -> Result<(), String> {
        self.frame_ready.set(false);
        if self.camera_clusters.is_some() {
            return Err("Use prepare_camera_clusters for camera-managed lights".into());
        }
        self.clustered
            .as_mut()
            .ok_or("No clustered light snapshot installed")?
            .update(frame)
    }

    /// Bind the program and upload frame uniforms. Leaves the program active.
    pub fn bind_frame(&self, frame: &MaterialFrame) -> Result<(), String> {
        self.frame_ready.set(false);
        self.water_frame_seconds
            .set(self.water_state.borrow().as_ref().map_or_else(
                || self.water_started.elapsed().as_secs_f64(),
                |(time, _)| *time,
            ));
        frame.validate()?;
        self.check()?;
        unsafe {
            let probe = self.reflection_probe.borrow();
            let active_probe = probe.as_ref().and_then(|p| p.texture().map(|t| (p, t)));
            if let Some((_, texture)) = active_probe {
                (self.api.textures.active_texture)(
                    0x84c0 + crate::reflection_clouds::REFLECTION_CLOUD_UNIT,
                );
                (self.api.textures.bind_texture)(0x0de1, texture);
                (self.api.textures.active_texture)(0x84c0);
            } else if let Some(clouds) = &self.reflection_clouds {
                clouds.bind();
            }
            (self.api.use_program)(self.program);
            (self.api.uniform_1i)(
                self.location("reflection_probe_enabled"),
                i32::from(active_probe.is_some()),
            );
            if let Some((probe, _)) = active_probe {
                let settings = probe.settings();
                (self.api.uniform_3fv)(
                    self.location("reflection_probe_center"),
                    1,
                    settings.center.as_ptr(),
                );
                (self.api.uniform_3fv)(
                    self.location("reflection_probe_extents"),
                    1,
                    settings.half_extents.as_ptr(),
                );
                (self.api.uniform_1f)(
                    self.location("reflection_probe_size"),
                    settings.filter_size() as f32,
                );
            }
            let shadow = self.shadow.get();
            (self.api.uniform_1i)(self.location("shadow_enabled"), i32::from(shadow.is_some()));
            (self.api.uniform_1i)(
                self.location("shadow_cascade_count"),
                if shadow.and_then(|s| s.cascades).is_some() {
                    3
                } else {
                    1
                },
            );
            if let Some(shadow) = shadow {
                (self.api.uniform_matrix_4fv)(
                    self.location("shadow_clip"),
                    1,
                    0,
                    shadow.clip.as_ptr(),
                );
                if let Some(cascades) = shadow.cascades {
                    for (name, clip) in [
                        ("shadow_clip1", &cascades.clips[1]),
                        ("shadow_clip2", &cascades.clips[2]),
                    ] {
                        (self.api.uniform_matrix_4fv)(self.location(name), 1, 0, clip.as_ptr());
                    }
                    (self.api.uniform_3fv)(
                        self.location("shadow_splits"),
                        1,
                        cascades.splits.as_ptr(),
                    );
                }
            }
            (self.api.uniform_matrix_4fv)(
                self.location("view_projection"),
                1,
                0,
                frame.view_projection.as_ptr(),
            );
            for (name, value) in [
                ("eye_position", &frame.eye),
                ("light_direction", &frame.light_direction),
                ("light_color", &frame.light_color),
                ("ambient_color", &frame.ambient_color),
                ("sky_color", &frame.sky_color),
                ("ground_color", &frame.ground_color),
                ("fog_color", &frame.fog.color),
            ] {
                (self.api.uniform_3fv)(self.location(name), 1, value.as_ptr());
            }
            (self.api.uniform_1f)(
                self.location("environment_reflection"),
                frame.environment_reflection,
            );
            (self.api.uniform_1f)(self.location("cloud_coverage"), frame.cloud_coverage);
            let fog_params = [frame.fog.density, frame.fog.base_height, frame.fog.falloff];
            (self.api.uniform_3fv)(self.location("fog_params"), 1, fog_params.as_ptr());
            (self.api.uniform_1f)(self.location("surface_wetness"), frame.surface_wetness);
            (self.api.uniform_1i)(
                self.location("cluster_enabled"),
                i32::from(self.clustered.is_some()),
            );
            if let Some(clustered) = &self.clustered {
                let layout = clustered.layout();
                clustered.bind()?;
                (self.api.uniform_3fv)(self.location("cluster_origin"), 1, layout.origin.as_ptr());
                let dims = layout.dimensions.map(|n| n as f32);
                (self.api.uniform_3fv)(self.location("cluster_dimensions"), 1, dims.as_ptr());
                (self.api.uniform_1f)(self.location("cluster_cell_size"), layout.cell_size);
            }
            let lights = &frame.local_lights;
            (self.api.uniform_1i)(self.location("point_count"), lights.points as i32);
            (self.api.uniform_1i)(self.location("spot_count"), lights.spots as i32);
            for (name, values, count) in [
                ("point_position[0]", &lights.point_position, lights.points),
                ("point_color[0]", &lights.point_color, lights.points),
                ("spot_position[0]", &lights.spot_position, lights.spots),
                ("spot_color[0]", &lights.spot_color, lights.spots),
                ("spot_direction[0]", &lights.spot_direction, lights.spots),
                ("spot_cone[0]", &lights.spot_cone, lights.spots),
            ] {
                if count > 0 {
                    (self.api.uniform_4fv)(
                        self.location(name),
                        count as i32,
                        values.as_ptr().cast(),
                    );
                }
            }
        }
        self.check()?;
        self.frame_ready.set(true);
        Ok(())
    }

    /// Bind factors after the matching texture units have been bound.
    pub fn bind_surface(
        &self,
        surface: RenderSurface,
        textures: SurfaceTextureSet,
    ) -> Result<(), String> {
        if !self.frame_ready.get() {
            return Err("Bind a valid material frame before surfaces".into());
        }
        surface.material.validate()?;
        let normal = surface.normal.map_or(1., |n| n.scale);
        let occlusion = surface.extra.occlusion.map_or(1., |o| o.strength);
        if !normal.is_finite() || !occlusion.is_finite() || !(0.0..=1.0).contains(&occlusion) {
            return Err("Invalid surface texture factors".into());
        }
        self.check()?;
        let m = surface.material;
        unsafe {
            (self.api.use_program)(self.program);
            (self.api.uniform_1i)(self.location("water_surface"), 0);
            (self.api.uniform_1i)(self.location("water_scene_enabled"), 0);
            (self.api.uniform_1i)(self.location("virtual_mask"), 0);
            (self.api.uniform_4fv)(self.location("base_color"), 1, m.base_color.as_ptr());
            (self.api.uniform_3fv)(self.location("emissive"), 1, m.emissive.as_ptr());
            for (name, value) in [
                ("roughness", m.roughness),
                ("metallic", m.metallic),
                ("normal_scale", normal),
                ("occlusion_strength", occlusion),
            ] {
                (self.api.uniform_1f)(self.location(name), value);
            }
            for (name, present) in [
                "has_base",
                "has_normal",
                "has_metallic_roughness",
                "has_emissive",
                "has_occlusion",
            ]
            .into_iter()
            .zip(textures.units())
            {
                (self.api.uniform_1i)(self.location(name), i32::from(present.is_some()));
            }
        }
        self.check()?;
        self.virtual_mask.set(0);
        Ok(())
    }

    /// Enable the scene's authored wave normals for the current water surface.
    pub fn bind_water(
        &self,
        waves: &gana_core::WaterWaves,
        cloud_coverage: f32,
    ) -> Result<(), String> {
        if !self.frame_ready.get() {
            return Err("Bind a valid material frame before water".into());
        }
        if !(0.0..=1.0).contains(&cloud_coverage) {
            return Err("Invalid water cloud coverage".into());
        }
        if self.depth {
            return Ok(());
        }
        let state = self.water_state.borrow();
        let waves = state.as_ref().map_or(waves, |(_, waves)| waves);
        let seconds = self.water_frame_seconds.get();
        let mut cached = self.water_waves.borrow_mut();
        let changed = cached.as_ref() != Some(waves);
        let update_phase = changed || self.water_uploaded_time.get() != Some(seconds);
        let mut phases = [0.; gana_core::WaterWaves::MAX_WAVES];
        if update_phase {
            waves.write_phases_at(seconds, &mut phases[..waves.waves().len()])?;
        }
        unsafe {
            (self.api.uniform_1i)(self.location("water_surface"), 1);
            if let Some(view) = self.water_view.get() {
                (self.api.textures.active_texture)(0x84c0);
                (self.api.textures.bind_texture)(0x0de1, view.color);
                (self.api.textures.active_texture)(0x84c1);
                (self.api.textures.bind_texture)(0x0de1, view.depth);
                (self.api.textures.active_texture)(0x84c0);
                (self.api.uniform_4fv)(self.location("water_viewport"), 1, view.viewport.as_ptr());
                (self.api.uniform_4fv)(
                    self.location("water_projection"),
                    1,
                    view.projection.as_ptr(),
                );
                (self.api.uniform_1i)(self.location("water_scene_enabled"), 1);
                (self.api.uniform_4fv)(
                    self.location("water_reflections"),
                    1,
                    self.water_reflections.get().uniforms().as_ptr(),
                );
            }
            (self.api.uniform_1f)(self.location("cloud_coverage"), cloud_coverage);
            if changed {
                *cached = None;
                self.water_uploaded_time.set(None);
                let shapes: Vec<_> = waves
                    .waves()
                    .iter()
                    .map(|w| [w.direction[0], w.direction[1], w.amplitude, w.wavelength])
                    .collect();
                (self.api.uniform_1i)(self.location("water_wave_count"), shapes.len() as i32);
                if !shapes.is_empty() {
                    (self.api.uniform_4fv)(
                        self.location("water_waves[0]"),
                        shapes.len() as i32,
                        shapes.as_ptr().cast(),
                    );
                }
                self.check()?;
                *cached = Some(waves.clone());
            }
            if update_phase {
                self.water_uploaded_time.set(None);
                let mut motion = [[0.; 4]; gana_core::WaterWaves::MAX_WAVES];
                let count = waves.waves().len();
                for (value, phase) in motion[..count].iter_mut().zip(phases) {
                    value[1] = phase;
                }
                let motion = &motion[..count];
                if !motion.is_empty() {
                    (self.api.uniform_4fv)(
                        self.location("water_motion[0]"),
                        motion.len() as i32,
                        motion.as_ptr().cast(),
                    );
                }
                self.check()?;
                self.water_uploaded_time.set(Some(seconds));
            }
        }
        self.check()
    }

    /// Enable virtual base-color sampling after binding the surface and atlas.
    pub fn bind_virtual_base(
        &self,
        info: crate::VirtualTextureInfo,
        columns: u32,
    ) -> Result<(), String> {
        self.bind_virtual_map(crate::VirtualMaterialMap::BaseColor, info, columns)
    }

    /// Enable a channel after `bind_surface` and binding its atlas with `bind_map`.
    /// Multiple channels can be enabled for the same surface.
    pub fn bind_virtual_map(
        &self,
        map: crate::VirtualMaterialMap,
        info: crate::VirtualTextureInfo,
        columns: u32,
    ) -> Result<(), String> {
        if self.depth && map != crate::VirtualMaterialMap::BaseColor {
            return Err("Depth rendering only samples virtual base color".into());
        }
        if !self.frame_ready.get() || !info.valid() || columns == 0 || columns > 65536 {
            return Err("Invalid virtual material binding".into());
        }
        let has_channel = match map {
            crate::VirtualMaterialMap::BaseColor => "has_base",
            crate::VirtualMaterialMap::Normal => "has_normal",
            crate::VirtualMaterialMap::MetallicRoughness => "has_metallic_roughness",
            crate::VirtualMaterialMap::Emissive => "has_emissive",
            crate::VirtualMaterialMap::Occlusion => "has_occlusion",
        };
        self.check()?;
        let size = [info.width as f32, info.height as f32, info.tile as f32];
        let settings = [f32::from(info.root()), columns as f32, 0.];
        let index = map.index();
        let mask = self.virtual_mask.get() | (1 << index);
        unsafe {
            (self.api.use_program)(self.program);
            (self.api.uniform_3fv)(self.location(VIRTUAL_SIZES[index]), 1, size.as_ptr());
            (self.api.uniform_3fv)(self.location(VIRTUAL_SETTINGS[index]), 1, settings.as_ptr());
            (self.api.uniform_1i)(self.location("virtual_mask"), mask);
            (self.api.uniform_1i)(self.location(has_channel), 1);
        }
        self.check()?;
        self.virtual_mask.set(mask);
        Ok(())
    }

    pub fn unbind(&self) {
        unsafe {
            (self.api.use_program)(0);
        }
    }
}

/// Compile and link a program, cleaning up all intermediate objects on failure.
pub(crate) fn compile_gl_program(
    api: GlMaterialApi,
    vertex_source: &str,
    fragment_source: &str,
) -> Result<u32, String> {
    let error = unsafe { (api.get_error)() };
    if error != 0 {
        return Err(format!("Pending OpenGL error 0x{error:04x}"));
    }
    let compile = |kind, source: &str| -> Result<u32, String> {
        let shader = unsafe { (api.create_shader)(kind) };
        if shader == 0 {
            return Err("OpenGL failed to create shader".into());
        }
        let ptr = source.as_ptr();
        let length = i32::try_from(source.len()).map_err(|_| "Shader source too long")?;
        let mut ok = 0;
        unsafe {
            (api.shader_source)(shader, 1, &ptr, &length);
            (api.compile_shader)(shader);
            (api.shader_iv)(shader, 0x8b81, &mut ok);
        }
        if ok == 0 {
            let log = read_log(shader, api.shader_log);
            unsafe {
                (api.delete_shader)(shader);
            }
            return Err(format!("Shader compilation failed: {log}"));
        }
        Ok(shader)
    };
    let vertex = compile(0x8b31, vertex_source)?;
    let fragment = match compile(0x8b30, fragment_source) {
        Ok(shader) => shader,
        Err(error) => {
            unsafe {
                (api.delete_shader)(vertex);
            }
            return Err(error);
        }
    };
    let program = unsafe { (api.create_program)() };
    if program == 0 {
        unsafe {
            (api.delete_shader)(vertex);
            (api.delete_shader)(fragment);
        }
        return Err("OpenGL failed to create program".into());
    }
    let mut ok = 0;
    unsafe {
        (api.attach_shader)(program, vertex);
        (api.attach_shader)(program, fragment);
        (api.link_program)(program);
        (api.program_iv)(program, 0x8b82, &mut ok);
        (api.delete_shader)(vertex);
        (api.delete_shader)(fragment);
    }
    if ok == 0 {
        let log = read_log(program, api.program_log);
        unsafe {
            (api.delete_program)(program);
        }
        return Err(format!("Shader program link failed: {log}"));
    }
    Ok(program)
}

fn read_log(name: u32, get: unsafe extern "system" fn(u32, i32, *mut i32, *mut u8)) -> String {
    let mut bytes = vec![0u8; 8192];
    let mut length = 0;
    unsafe {
        get(name, bytes.len() as i32, &mut length, bytes.as_mut_ptr());
    }
    bytes.truncate((length as usize).min(bytes.len()));
    String::from_utf8_lossy(&bytes).into_owned()
}

impl Drop for GlMaterialProgram {
    fn drop(&mut self) {
        unsafe {
            (self.api.delete_program)(self.program);
        }
    }
}

#[cfg(test)]
mod frame_tests {
    use super::*;

    #[test]
    fn scene_frame_selects_local_lights() {
        let scene = gana_core::Scene {
            point_lights: vec![gana_core::PointLight::default()],
            ..Default::default()
        };
        let mut selector = crate::MaterialLightSelector::default();
        let frame =
            MaterialFrame::from_scene([1.; 16], [0.; 3], &scene, &mut selector, |_, _| true)
                .unwrap();
        assert_eq!(frame.local_lights.counts(), (1, 0));
        let frame =
            MaterialFrame::from_scene([1.; 16], [0.; 3], &scene, &mut selector, |_, _| false)
                .unwrap();
        assert_eq!(frame.local_lights.counts(), (0, 0));
    }

    #[test]
    fn scene_lighting_maps_validated_intensities() {
        let matrix = [1.; 16];
        let light = gana_core::SceneLighting {
            intensity: 2.,
            ambient: 0.25,
            ..Default::default()
        };
        let frame = MaterialFrame::from_scene_lighting(matrix, [0.; 3], light).unwrap();
        assert_eq!(frame.light_color, [2.; 3]);
        assert_eq!(frame.ambient_color, [0.25; 3]);
        assert_eq!(frame.sky_color, light.environment.sky);
        assert_eq!(frame.ground_color, light.environment.ground);
        assert_eq!(frame.environment_reflection, light.environment.reflection);
        assert_eq!(frame.cloud_coverage, light.cloud_coverage);
        assert!(MaterialFrame {
            environment_reflection: f32::NAN,
            ..frame
        }
        .validate()
        .is_err());
        assert!(MaterialFrame {
            cloud_coverage: f32::NAN,
            ..frame
        }
        .validate()
        .is_err());
        assert!(MaterialFrame::from_scene_lighting(matrix, [f32::NAN; 3], light).is_err());
        let invalid = gana_core::SceneLighting {
            direction: [0.; 3],
            ..light
        };
        assert!(MaterialFrame::from_scene_lighting(matrix, [0.; 3], invalid).is_err());
    }
}
