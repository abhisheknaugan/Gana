//! Cached local reflection capture for the editor viewport.
use crate::native::*;
use gana_core::{Scene, SceneReflectionProbe};
use gana_runtime::{
    GlHdrTargetApi, GlMaterialProgram, GlReflectionProbe, GlSceneRenderer, GlSkyProgram,
    GlTextureDevice, GlVegetationRenderer, GlWorldView, MaterialLightSelector, SceneTerrain,
    SceneVegetation, SceneVegetationConfig, TerrainCollision, ViewFrustum,
};
use std::{
    cell::RefCell,
    collections::HashSet,
    rc::Rc,
    time::{Duration, Instant},
};

const SCISSOR: u32 = 0x0c11;
const DEPTH_TEST: u32 = 0x0b71;
const COLOR: u32 = 0x4000;
const DEPTH: u32 = 0x0100;

struct Resources {
    target: GlHdrTargetApi,
    filter: gana_runtime::GlToneMapApi,
    program: GlMaterialProgram,
    renderer: GlSceneRenderer,
    textures: GlTextureDevice,
    sky: GlSkyProgram,
    terrain: SceneTerrain,
    lights: MaterialLightSelector,
}

struct Vegetation {
    controller: SceneVegetation,
    collision: TerrainCollision,
    draw: GlVegetationRenderer,
    observers: [[f64; 2]; 1],
}

struct Candidate {
    scene: Scene,
    resolved_scene: Option<Scene>,
    scene_resolved: bool,
    hidden: HashSet<u64>,
    since: Instant,
    vegetation: Option<Vegetation>,
    finished: bool,
    pending: Option<Rc<GlReflectionProbe>>,
}

#[derive(Default)]
struct Preview {
    candidate: Option<Candidate>,
    resources: Option<Resources>,
    probe: Option<Rc<GlReflectionProbe>>,
    spare: Option<Rc<GlReflectionProbe>>,
}

thread_local! {
    static PREVIEW: RefCell<Preview> = RefCell::new(Preview::default());
}

impl Resources {
    unsafe fn new() -> Result<Self, String> {
        let (target, filter) = unsafe { crate::gl_api::apis()? };
        let (buffers, draws, textures) = unsafe { crate::gl_api::draw_apis()? };
        Ok(Self {
            target,
            filter,
            program: unsafe { GlMaterialProgram::new(filter.program)? },
            renderer: unsafe { GlSceneRenderer::new(buffers, draws, 128 << 20, 64 << 20)? },
            textures: unsafe { GlTextureDevice::new(textures, 256 << 20) },
            sky: unsafe { GlSkyProgram::new(filter.program)? },
            terrain: SceneTerrain::with_frame_budgets(64, 256, 1024)?,
            lights: MaterialLightSelector::default(),
        })
    }
}

impl Candidate {
    unsafe fn prepare_vegetation(
        &mut self,
        settings: SceneReflectionProbe,
    ) -> Result<bool, String> {
        if self.scene.vegetation_profile.is_none() || self.scene.terrains.is_empty() {
            return Ok(true);
        }
        if self.vegetation.is_none() {
            let controller =
                SceneVegetation::from_scene(&self.scene, SceneVegetationConfig::default())?
                    .ok_or("Missing reflection vegetation controller")?;
            let collision = TerrainCollision::new(&self.scene)?;
            let (buffers, draws, _) = unsafe { crate::gl_api::draw_apis()? };
            let draw = unsafe { GlVegetationRenderer::new(buffers, draws, 64 << 20, 64 << 20)? };
            self.vegetation = Some(Vegetation {
                controller,
                collision,
                draw,
                observers: [[f64::from(settings.center[0]), f64::from(settings.center[2])]],
            });
        }
        let vegetation = self.vegetation.as_mut().expect("vegetation initialized");
        let update = vegetation.controller.prepare_residency(
            &self.scene,
            &vegetation.collision,
            &vegetation.observers,
            |_, _| 1.,
        )?;
        if update.pending > 0 && update.loaded.is_empty() {
            return Err("Reflection vegetation residency made no progress".into());
        }
        Ok(update.pending == 0)
    }

    unsafe fn capture(
        &mut self,
        resources: &mut Resources,
        settings: SceneReflectionProbe,
        output: [u32; 2],
        spare: &mut Option<Rc<GlReflectionProbe>>,
    ) -> Result<Option<Rc<GlReflectionProbe>>, String> {
        if !self.scene_resolved {
            if let std::borrow::Cow::Owned(scene) = self.scene.with_builtin_cube_meshes() {
                self.resolved_scene = Some(scene);
            }
            self.scene_resolved = true;
        }
        let capture_scene = self.resolved_scene.as_ref().unwrap_or(&self.scene);
        let probe = if let Some(probe) = self
            .pending
            .take()
            .filter(|p| p.settings() == settings.into())
        {
            probe
        } else if let Some(probe) = spare
            .take()
            .filter(|p| Rc::strong_count(p) == 1 && p.settings() == settings.into())
        {
            probe.reset_capture();
            probe
        } else {
            Rc::new(unsafe {
                GlReflectionProbe::new(
                    resources.target,
                    settings.into(),
                    512 << 20,
                    resources.filter.into(),
                )?
            })
        };
        let Resources {
            target: _,
            filter: _,
            program,
            renderer,
            textures,
            sky,
            terrain,
            lights,
        } = resources;
        program.set_reflection_probe(None)?;
        textures.begin_frame();
        unsafe { glDisable(SCISSOR) };
        let complete = probe.capture_step(
            output,
            1,
            || {
                let [r, g, b] = capture_scene.lighting.environment.ground;
                unsafe {
                    glClearColor(r, g, b, 1.);
                    glEnable(DEPTH_TEST);
                    glClear(COLOR | DEPTH);
                }
                Ok(())
            },
            |_, camera| {
                if capture_scene.lighting.environment.background {
                    unsafe {
                        glDisable(DEPTH_TEST);
                        glDepthMask(0);
                        let mut lighting = capture_scene.lighting;
                        lighting.exposure = 0.;
                        sky.bind(camera, lighting, true);
                        glBegin(7);
                        for (x, y) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
                            glVertex3f(x, y, 0.);
                        }
                        glEnd();
                        sky.unbind();
                        glDepthMask(1);
                        glEnable(DEPTH_TEST);
                    }
                }
                let frame = camera.scene_material_frame(capture_scene, lights)?;
                let view = camera.terrain_view(settings.clip[1], 2., 256, 65536)?;
                renderer.render_world_filtered(
                    capture_scene,
                    terrain,
                    GlWorldView {
                        terrain: view,
                        material: &frame,
                    },
                    textures,
                    program,
                    |id| !self.hidden.contains(&id),
                )?;
                if let Some(vegetation) = &mut self.vegetation {
                    let frustum = ViewFrustum::from_view_projection(frame.view_projection)?;
                    let batches = vegetation.controller.update_batches_in_frustum(
                        capture_scene,
                        &vegetation.collision,
                        &vegetation.observers,
                        |_, _| 1.,
                        &frustum,
                    )?;
                    vegetation.draw.render_prepared_lit(
                        capture_scene,
                        batches,
                        textures,
                        program,
                        &frame,
                    )?;
                }
                Ok(())
            },
        )?;
        if complete {
            Ok(Some(probe))
        } else {
            self.pending = Some(probe);
            Ok(None)
        }
    }
}

// Mesh IDs identify immutable content. Terrain storage is copy-on-write, so
// identity checks avoid scanning height and texture samples each frame.
fn same_capture_scene(a: &Scene, b: &Scene) -> bool {
    a.reflection_probe == b.reflection_probe
        && a.objects == b.objects
        && a.assets
            .iter()
            .map(|a| a.id)
            .eq(b.assets.iter().map(|a| a.id))
        && a.lighting == b.lighting
        && a.point_lights == b.point_lights
        && a.spot_lights == b.spot_lights
        && a.lod_chains == b.lod_chains
        && a.virtual_texture_bindings == b.virtual_texture_bindings
        && a.terrains.len() == b.terrains.len()
        && a.terrains
            .iter()
            .zip(&b.terrains)
            .all(|(a, b)| a.mesh == b.mesh && a.field.shares_storage(&b.field))
        && a.vegetation_profile == b.vegetation_profile
        && a.vegetation_mesh_bindings == b.vegetation_mesh_bindings
        && match (&a.vegetation_density, &b.vegetation_density) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
}

/// Wait for edits to settle and prepare foliage over multiple frames. The
/// previous atlas is discarded as soon as its scene changes.
pub fn update(
    scene: &Scene,
    hidden: &HashSet<u64>,
    output: [u32; 2],
) -> Option<(u32, SceneReflectionProbe)> {
    PREVIEW.with(|state| {
        let mut state = state.borrow_mut();
        let Some(settings) = scene.reflection_probe else {
            state.candidate = None;
            state.probe = None;
            state.spare = None;
            return None;
        };
        if !state
            .candidate
            .as_ref()
            .is_some_and(|c| same_capture_scene(&c.scene, scene) && c.hidden == *hidden)
        {
            state.candidate = Some(Candidate {
                scene: scene.clone(),
                resolved_scene: None,
                scene_resolved: false,
                hidden: hidden.clone(),
                since: Instant::now(),
                vegetation: None,
                finished: false,
                pending: None,
            });
        }
        let Preview {
            candidate,
            resources,
            probe,
            spare,
        } = &mut *state;
        let candidate = candidate.as_mut().expect("candidate initialized");
        if !candidate.finished && candidate.since.elapsed() >= Duration::from_millis(250) {
            let result = (|| unsafe {
                if !candidate.prepare_vegetation(settings)? {
                    return Ok(None);
                }
                if resources.is_none() {
                    *resources = Some(Resources::new()?);
                }
                candidate.capture(
                    resources.as_mut().expect("resources initialized"),
                    settings,
                    output,
                    spare,
                )
            })();
            crate::normal_preview::invalidate_shadow_bindings();
            match result {
                Ok(None) => {}
                Ok(Some(capture)) => {
                    *spare = probe
                        .replace(capture)
                        .filter(|p| Rc::strong_count(p) == 1 && p.settings() == settings.into());
                    candidate.finished = true;
                    candidate.vegetation = None;
                    crate::normal_preview::invalidate_shadow_bindings();
                }
                Err(error) => {
                    eprintln!("Editor reflection capture unavailable: {error}");
                    *probe = None;
                    candidate.finished = true;
                    candidate.vegetation = None;
                }
            }
        }
        candidate.finished.then_some(()).and_then(|_| {
            probe
                .as_ref()
                .and_then(|p| p.texture())
                .map(|texture| (texture, settings))
        })
    })
}

/// Request another paint while an edit is settling or foliage is preparing.
pub fn pending() -> bool {
    PREVIEW.with(|state| {
        state
            .borrow()
            .candidate
            .as_ref()
            .is_some_and(|c| !c.finished)
    })
}

pub fn shutdown() {
    PREVIEW.with(|state| *state.borrow_mut() = Preview::default());
}

/// Read back the editor material shader with and without a captured atlas.
pub unsafe fn smoke_test(width: i32, height: i32) -> Result<(), String> {
    use crate::{
        math::{Camera, V3},
        normal_preview,
    };
    use gana_core::{Material, SceneLighting, SceneObject};
    if width < 64 || height < 64 {
        return Err("Reflection smoke viewport is too small".into());
    }
    let settings = SceneReflectionProbe {
        center: [0., 0., 0.],
        half_extents: [10.; 3],
        face_size: 32,
        clip: [0.1, 20.],
    };
    let mut scene = Scene {
        reflection_probe: Some(settings),
        ..Default::default()
    };
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: None,
        material: Some(Material {
            emissive: [1., 0.25, 0.05],
            ..Default::default()
        }),
        name: "Capture target".into(),
        transform: gana_core::Transform {
            position: [0., 0., 4.],
            ..Default::default()
        },
    });
    let hidden = HashSet::new();
    update(&scene, &hidden, [width as u32, height as u32]);
    PREVIEW.with(|state| {
        state.borrow_mut().candidate.as_mut().unwrap().since =
            Instant::now() - Duration::from_secs(1);
    });
    let binding = (0..32)
        .find_map(|_| update(&scene, &hidden, [width as u32, height as u32]))
        .ok_or("Editor reflection atlas capture failed")?;
    let camera = Camera {
        position: V3(0., 0., -4.),
        yaw: 0.,
        pitch: 0.,
        roll: 0.,
        vertical_fov: 60.,
    };
    let (right, up, forward) = camera.basis();
    normal_preview::set_view_up([right.1, up.1, -forward.1], camera.position.1);
    let mut light = SceneLighting {
        intensity: 0.,
        ambient: 1.,
        shadows: false,
        ..Default::default()
    };
    light.environment.sky = [0.; 3];
    light.environment.ground = [0.; 3];
    light.environment.reflection = 1.;
    let material = Material {
        base_color: [1.; 4],
        metallic: 1.,
        roughness: 0.05,
        ..Default::default()
    };
    let mut pixels = [[0u8; 4]; 2];
    unsafe {
        glViewport(0, 0, 64, 64);
        glMatrixMode(0x1701);
        glLoadIdentity();
        glOrtho(-2., 2., -2., 2., 0.1, 20.);
        glMatrixMode(0x1700);
        glLoadIdentity();
        glMultMatrixf(camera.view_matrix().as_ptr());
        glDisable(DEPTH_TEST);
        for (index, probe) in [None, Some(binding)].into_iter().enumerate() {
            normal_preview::set_reflection_probe(probe, camera);
            glClearColor(0., 0., 0., 1.);
            glClear(COLOR | DEPTH);
            if !normal_preview::enable(Default::default(), material, light, None, false) {
                return Err("Editor reflection material shader failed".into());
            }
            glBegin(7);
            glNormal3f(0., 0., -1.);
            for (x, y) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
                glVertex3f(x, y, 0.);
            }
            glEnd();
            normal_preview::disable();
            glReadPixels(
                32,
                32,
                1,
                1,
                0x1908,
                0x1401,
                pixels[index].as_mut_ptr().cast(),
            );
        }
        if !normal_preview::enable_mode(Default::default(), material, light, None, false, true) {
            return Err("Instanced editor reflection shader failed".into());
        }
        normal_preview::disable();
        glEnable(DEPTH_TEST);
        let error = glGetError();
        if error != 0 || pixels[1][0] <= pixels[0][0].saturating_add(10) {
            return Err(format!(
                "Editor reflection readback failed, GL {error:x}, pixels {pixels:?}"
            ));
        }
    }
    normal_preview::set_reflection_probe(None, camera);
    shutdown();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_invalidation_tracks_render_inputs() {
        let scene = Scene {
            reflection_probe: Some(SceneReflectionProbe::default()),
            ..Default::default()
        };
        let mut edited = scene.clone();
        assert!(same_capture_scene(&scene, &edited));
        edited.player_hud.crosshair = !edited.player_hud.crosshair;
        assert!(same_capture_scene(&scene, &edited));
        edited.lighting.intensity += 0.1;
        assert!(!same_capture_scene(&scene, &edited));
        edited = scene.clone();
        edited.reflection_probe.as_mut().unwrap().center[0] += 1.;
        assert!(!same_capture_scene(&scene, &edited));
    }
}
