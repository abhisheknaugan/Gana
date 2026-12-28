//! Directional shadow submission for the standalone player.
use gana_core::{Material, Mesh, Scene, Transform};
use gana_runtime::{
    DirectionalShadow, GlDirectionalShadow, GlDrawApi, GlInstanceApi, GlMaterialApi,
    GlMaterialProgram, GlSceneRenderer, GlShadowApi, GlTextureApi, GlTextureDevice,
    GlVegetationRenderer, GlWorldView, MaterialFrame, PlaySession, RenderCamera, SceneTerrain,
};
use std::sync::Arc;

pub enum ShadowSource<'a> {
    Scene(&'a gana_core::Scene),
    Session(&'a mut PlaySession),
}

impl ShadowSource<'_> {
    fn scene(&self) -> &Scene {
        match self {
            Self::Scene(scene) => scene,
            Self::Session(session) => session.scene(),
        }
    }

    fn visible(&self, id: u64) -> bool {
        match self {
            Self::Scene(_) => true,
            Self::Session(session) => session.object_visible(id),
        }
    }

    fn session_frame(&self) -> Option<(usize, Option<[f64; 3]>)> {
        match self {
            Self::Scene(_) => None,
            Self::Session(session) => Some((
                &**session as *const PlaySession as usize,
                session.vegetation_origin(),
            )),
        }
    }
}

#[derive(PartialEq)]
struct CasterObject {
    id: u64,
    parent: Option<u64>,
    mesh: Option<u64>,
    material: Option<Material>,
    transform: Transform,
    visible: bool,
}

/// Keeps shared immutable assets alive so pointer identity detects copy-on-write edits.
struct CasterSnapshot {
    objects: Vec<CasterObject>,
    assets: Vec<(u64, Arc<Mesh>)>,
    terrains: Vec<gana_core::TerrainAsset>,
    profile: Option<gana_core::VegetationProfile>,
    bindings: Vec<gana_core::VegetationMeshBinding>,
    density: Option<Arc<gana_core::VegetationDensityMap>>,
    virtual_bindings: Vec<gana_core::VirtualTextureBinding>,
}

impl CasterSnapshot {
    fn capture(scene: &Scene, visible: impl Fn(u64) -> bool) -> Self {
        Self {
            objects: scene
                .objects
                .iter()
                .map(|o| CasterObject {
                    id: o.id,
                    parent: o.parent,
                    mesh: o.mesh,
                    material: o.material,
                    transform: o.transform.clone(),
                    visible: visible(o.id),
                })
                .collect(),
            assets: scene
                .assets
                .iter()
                .map(|a| (a.id, a.mesh.clone()))
                .collect(),
            terrains: scene.terrains.clone(),
            profile: scene.vegetation_profile.clone(),
            bindings: scene.vegetation_mesh_bindings.clone(),
            density: scene.vegetation_density.clone(),
            virtual_bindings: scene.virtual_texture_bindings.clone(),
        }
    }

    fn matches(&self, scene: &Scene, visible: impl Fn(u64) -> bool) -> bool {
        self.objects.len() == scene.objects.len()
            && self.virtual_bindings == scene.virtual_texture_bindings
            && self.objects.iter().zip(&scene.objects).all(|(a, b)| {
                a.id == b.id
                    && a.parent == b.parent
                    && a.mesh == b.mesh
                    && a.material == b.material
                    && a.transform == b.transform
                    && a.visible == visible(b.id)
            })
            && self.assets.len() == scene.assets.len()
            && self
                .assets
                .iter()
                .zip(&scene.assets)
                .all(|((id, mesh), a)| *id == a.id && Arc::ptr_eq(mesh, &a.mesh))
            && self.terrains.len() == scene.terrains.len()
            && self
                .terrains
                .iter()
                .zip(&scene.terrains)
                .all(|(a, b)| a.mesh == b.mesh && a.field.shares_storage(&b.field))
            && self.profile == scene.vegetation_profile
            && self.bindings == scene.vegetation_mesh_bindings
            && match (&self.density, &scene.vegetation_density) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

#[derive(PartialEq)]
struct ShadowViewKey {
    shadow: DirectionalShadow,
    eye: [f32; 3],
    vertical_fov: f32,
    viewport_height: u32,
    session: Option<(usize, Option<[f64; 3]>)>,
    virtual_revision: Option<u64>,
}

/// Anchor the projection and LOD inputs to a grid of shadow texels. A group of
/// texels gives moving cameras time to reuse the map while keeping the camera
/// close to its local shadow region. The returned projection is also used for
/// sampling, so cached depth always matches its transform.
fn stable_shadow_eye(eye: [f32; 3], resolution: u32) -> [f32; 3] {
    let texels_per_step = 32.;
    let step = 28.8 * texels_per_step / f64::from(resolution);
    eye.map(|v| ((f64::from(v) / step).round() * step) as f32)
}

struct CachedShadow {
    view: ShadowViewKey,
    casters: CasterSnapshot,
}

pub struct PlayerShadows {
    api: GlShadowApi,
    textures: GlTextureApi,
    buffers: GlInstanceApi,
    draws: GlDrawApi,
    target: Option<GlDirectionalShadow>,
    depth: GlMaterialProgram,
    scene: GlSceneRenderer,
    terrain: [SceneTerrain; 3],
    vegetation: Option<GlVegetationRenderer>,
    cached: Option<CachedShadow>,
    reuse_count: u64,
    refresh_count: u64,
}

/// Estimated GPU payloads owned by the player presentation paths. Driver
/// allocations, framebuffers and transient storage are excluded.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct PlayerGpuMemory {
    scene: usize,
    shadow: usize,
    vegetation: usize,
    textures: usize,
    clusters: usize,
}

impl PlayerGpuMemory {
    pub(crate) fn total(self) -> usize {
        self.scene
            .saturating_add(self.shadow)
            .saturating_add(self.vegetation)
            .saturating_add(self.textures)
            .saturating_add(self.clusters)
    }
}

impl PlayerShadows {
    pub(crate) fn gpu_memory(
        &self,
        scene: &GlSceneRenderer,
        vegetation: Option<&GlVegetationRenderer>,
        textures: &GlTextureDevice,
        cluster_bytes: usize,
    ) -> PlayerGpuMemory {
        let main = scene.memory();
        let shadow = self.scene.memory();
        let depth = self
            .target
            .as_ref()
            .map_or(0, GlDirectionalShadow::payload_bytes);
        let shadow_vegetation = self.vegetation.as_ref().map(|v| v.memory());
        let vegetation = vegetation.map(|v| v.memory());
        let vegetation_bytes =
            [vegetation, shadow_vegetation]
                .into_iter()
                .flatten()
                .fold(0usize, |sum, v| {
                    sum.saturating_add(v.mesh_bytes)
                        .saturating_add(v.instance_bytes)
                });
        PlayerGpuMemory {
            scene: main.mesh_bytes.saturating_add(main.instance_bytes),
            shadow: shadow
                .mesh_bytes
                .saturating_add(shadow.instance_bytes)
                .saturating_add(depth),
            vegetation: vegetation_bytes,
            textures: textures.bytes(),
            clusters: cluster_bytes,
        }
    }

    /// # Safety
    /// All APIs must refer to the current context through destruction.
    pub unsafe fn new(
        api: GlShadowApi,
        textures: GlTextureApi,
        buffers: GlInstanceApi,
        draws: GlDrawApi,
        material: GlMaterialApi,
    ) -> Result<Self, String> {
        let mut scene =
            unsafe { GlSceneRenderer::new(buffers, draws, 128 * 1024 * 1024, 64 * 1024 * 1024)? };
        scene.set_mesh_retention(gana_runtime::GlSceneMeshRetention::VisibleBatches);
        Ok(Self {
            api,
            textures,
            buffers,
            draws,
            target: None,
            depth: unsafe { GlMaterialProgram::new_depth(material)? },
            scene,
            terrain: [
                SceneTerrain::with_frame_budgets(32, 16, 64)?,
                SceneTerrain::with_frame_budgets(32, 16, 64)?,
                SceneTerrain::with_frame_budgets(32, 16, 64)?,
            ],
            vegetation: None,
            cached: None,
            reuse_count: 0,
            refresh_count: 0,
        })
    }

    pub(crate) fn cache_status(&self) -> (bool, u64) {
        (self.cached.is_some(), self.reuse_count)
    }

    pub(crate) fn cache_counts(&self) -> (u64, u64) {
        (self.reuse_count, self.refresh_count)
    }

    pub fn render_with_virtual(
        &mut self,
        mut source: ShadowSource<'_>,
        camera: RenderCamera,
        frame: &MaterialFrame,
        textures: &mut GlTextureDevice,
        mut virtual_textures: Option<&mut gana_runtime::GlSceneVirtualTextures>,
    ) -> Result<Option<DirectionalShadow>, String> {
        let lighting = match &source {
            ShadowSource::Scene(scene) => scene.lighting,
            ShadowSource::Session(session) => session.scene().lighting,
        };
        if !lighting.shadows {
            return Ok(None);
        }
        let resolution = lighting.shadow_quality.resolution() as u32;
        if self
            .target
            .as_ref()
            .is_none_or(|t| t.resolution() != resolution)
        {
            // Release the old map only after the replacement is complete.
            self.cached = None;
            self.target = Some(
                match unsafe {
                    GlDirectionalShadow::new_cascaded(self.api, self.textures, resolution)
                } {
                    Ok(target) => target,
                    Err(error) => {
                        eprintln!("Cascaded shadow allocation failed, using one map: {error}");
                        unsafe { GlDirectionalShadow::new(self.api, self.textures, resolution)? }
                    }
                },
            );
        }
        let shadow_eye = stable_shadow_eye(frame.eye, resolution);
        let target = self.target.as_ref().unwrap();
        let shadow = if target.is_cascaded() {
            DirectionalShadow::camera_cascaded(shadow_eye, lighting.direction, resolution)?
        } else {
            let center = std::array::from_fn(|i| shadow_eye[i] + camera.forward()[i] * 20.);
            DirectionalShadow::camera_local(center, lighting.direction, 80., 200., resolution)?
        };
        let mut view = camera.terrain_view(110., 2., 16, 65536)?;
        view.camera = shadow_eye;
        view.view_projection = shadow.clip;
        let key = ShadowViewKey {
            shadow,
            eye: view.camera,
            vertical_fov: view.lod.vertical_fov,
            viewport_height: view.lod.viewport_height,
            session: source.session_frame(),
            virtual_revision: virtual_textures
                .as_ref()
                .map(|textures| textures.revision()),
        };
        if self.cached.as_ref().is_some_and(|cache| {
            cache.view == key
                && cache
                    .casters
                    .matches(source.scene(), |id| source.visible(id))
        }) {
            self.reuse_count = self.reuse_count.saturating_add(1);
            target.bind_sampling();
            return Ok(Some(shadow));
        }
        // A failed or partial submission must never leave an old key attached
        // to the newly cleared texture.
        self.cached = None;
        let mut settled = true;
        target.render_tiles(|tile| {
            let clip = shadow.cascades.map_or(shadow.clip, |c| c.clips[tile]);
            let depth_frame = MaterialFrame {
                eye: shadow_eye,
                view_projection: clip,
                ..*frame
            };
            view.view_projection = clip;
            if let Some(cascades) = shadow.cascades {
                view.radius = cascades.splits[tile] * 1.2;
                view.lod.viewport_height = resolution;
            }
            let terrain;
            let mut vegetation_settled = true;
            match &mut source {
                ShadowSource::Scene(scene) => {
                    if let Some(virtual_textures) = virtual_textures.as_deref_mut() {
                        (_, terrain, _) = self.scene.render_world_virtual(
                            scene,
                            &mut self.terrain[tile],
                            gana_runtime::GlVirtualWorldView {
                                terrain: view,
                                material: &depth_frame,
                                selection: None,
                                viewport: None,
                            },
                            &mut gana_runtime::GlWorldVirtualBindings {
                                textures,
                                virtual_textures,
                            },
                            &self.depth,
                            |_| true,
                        )?;
                    } else {
                        (_, terrain) = self.scene.render_world(
                            scene,
                            &mut self.terrain[tile],
                            view,
                            textures,
                            &self.depth,
                            &depth_frame,
                        )?;
                    }
                }
                ShadowSource::Session(session) => {
                    if let Some(virtual_textures) = virtual_textures.as_deref_mut() {
                        (_, terrain, _) = self.scene.render_world_virtual(
                            session.scene(),
                            &mut self.terrain[tile],
                            gana_runtime::GlVirtualWorldView {
                                terrain: view,
                                material: &depth_frame,
                                selection: None,
                                viewport: None,
                            },
                            &mut gana_runtime::GlWorldVirtualBindings {
                                textures,
                                virtual_textures,
                            },
                            &self.depth,
                            |id| session.object_visible(id),
                        )?;
                    } else {
                        (_, terrain) = self.scene.render_world_filtered(
                            session.scene(),
                            &mut self.terrain[tile],
                            GlWorldView {
                                terrain: view,
                                material: &depth_frame,
                            },
                            textures,
                            &self.depth,
                            |id| session.object_visible(id),
                        )?;
                    }
                    if session.scene().vegetation_profile.is_some() {
                        if self.vegetation.is_none() {
                            self.vegetation = Some(unsafe {
                                GlVegetationRenderer::new(
                                    self.buffers,
                                    self.draws,
                                    64 * 1024 * 1024,
                                    64 * 1024 * 1024,
                                )?
                            });
                        }
                        let vegetation = self.vegetation.as_mut().unwrap().render_lit(
                            session,
                            &[[f64::from(shadow_eye[0]), f64::from(shadow_eye[2])]],
                            |_, _| 1.,
                            textures,
                            &self.depth,
                            &depth_frame,
                        )?;
                        vegetation_settled = vegetation.is_none_or(|v| v.streaming.pending == 0);
                    }
                }
            }
            settled &= terrain.loaded_chunks == 0
                && terrain.rebuilt_chunks == 0
                && terrain.removed_chunks == 0
                && vegetation_settled;
            Ok(())
        })?;
        self.refresh_count = self.refresh_count.saturating_add(1);
        if settled {
            self.cached = Some(CachedShadow {
                view: key,
                casters: CasterSnapshot::capture(source.scene(), |id| source.visible(id)),
            });
        }
        target.bind_sampling();
        Ok(Some(shadow))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{HeightField, MeshAsset, SceneObject, TerrainAsset};

    fn scene() -> Scene {
        let mut scene = Scene::default();
        let field = HeightField::flat(5, 5, 1., 0.).unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Terrain".into(),
            transform: Transform::default(),
        });
        scene
    }

    #[test]
    fn cache_tracks_casters_visibility_and_shared_terrain() {
        let original = scene();
        let cache = CasterSnapshot::capture(&original, |_| true);
        let mut scene = original.clone();
        assert!(cache.matches(&scene, |_| true));
        scene.objects[0].name = "Renamed".into();
        assert!(cache.matches(&scene, |_| true));
        assert!(!cache.matches(&scene, |_| false));
        scene.objects[0].transform.position[0] = 1.;
        assert!(!cache.matches(&scene, |_| true));
        scene.objects[0].transform.position[0] = 0.;
        scene.objects[0].material = Some(Material {
            base_color: [1., 1., 1., 0.5],
            ..Default::default()
        });
        assert!(!cache.matches(&scene, |_| true));
        scene.objects[0].material = None;
        scene.terrains[0].field = HeightField::flat(5, 5, 1., 1.).unwrap();
        assert!(!cache.matches(&scene, |_| true));
        scene.terrains = original.terrains.clone();
        Arc::make_mut(&mut scene.assets[0].mesh);
        assert!(!cache.matches(&scene, |_| true));
    }

    #[test]
    fn shadow_grid_reuses_nearby_views_and_moves_at_boundaries() {
        let resolution = 1024;
        let step = 28.8 * 32. / resolution as f32;
        let eye = [1., 2., 3.];
        let stable = stable_shadow_eye(eye, resolution);
        let nearby = stable_shadow_eye([eye[0] + step * 0.01, eye[1], eye[2]], resolution);
        assert_eq!(stable, nearby);
        let moved = stable_shadow_eye([eye[0] + step * 2., eye[1], eye[2]], resolution);
        assert_ne!(stable, moved);
        let project = |eye: [f32; 3]| {
            DirectionalShadow::camera_cascaded(eye, [0.2, -1., 0.3], resolution).unwrap()
        };
        assert_eq!(project(stable), project(nearby));
        assert_ne!(project(stable), project(moved));
    }

    #[test]
    fn moving_shadow_anchor_stays_near_camera_and_reuses_views() {
        for resolution in [512, 1024, 2048, 4096] {
            let step = 28.8 * 32. / resolution as f32;
            let mut previous = None;
            let mut reuses = 0;
            for frame in 0..180 {
                let eye = [frame as f32 * (30. / 179.), 1.3, -2.1];
                let anchor = stable_shadow_eye(eye, resolution);
                assert!(eye
                    .iter()
                    .zip(anchor)
                    .all(|(a, b)| (a - b).abs() <= step / 2. + 0.001));
                if previous == Some(anchor) {
                    reuses += 1;
                }
                previous = Some(anchor);
            }
            if resolution <= 1024 {
                assert!(reuses > 60);
            }
        }
    }

    #[test]
    #[ignore = "Synthetic shadow projection reuse benchmark"]
    fn shadow_grid_reuse_benchmark() {
        use std::time::Instant;
        let run = |quantized, step: f32| {
            let start = Instant::now();
            let mut previous = None;
            let mut hits = 0;
            for i in 0..100_000 {
                let eye = [i as f32 * step, 2., 3.];
                let eye = if quantized {
                    stable_shadow_eye(eye, 1024)
                } else {
                    eye
                };
                let projection =
                    DirectionalShadow::camera_cascaded(eye, [0.2, -1., 0.3], 1024).unwrap();
                if previous == Some((eye, projection)) {
                    hits += 1;
                }
                previous = Some((eye, projection));
            }
            (hits, start.elapsed())
        };
        let exact = run(false, 0.001);
        let grid = run(true, 0.001);
        eprintln!("Shadow projection CPU fixture: exact {exact:?}, grid {grid:?}");
        assert_eq!(exact.0, 0);
        assert!(grid.0 > 90_000);
        for step in [0.01, 0.1, 0.5] {
            let grid = run(true, step);
            eprintln!("Shadow grid step {step}: {grid:?}");
            assert!(grid.0 < 100_000);
        }
    }
}
