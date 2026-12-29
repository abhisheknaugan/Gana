//! Directional shadow submission for the standalone player.
use gana_core::{Material, Mesh, Scene, Transform};
use gana_runtime::{
    DirectionalShadow, GlDirectionalShadow, GlDrawApi, GlInstanceApi, GlMaterialApi,
    GlMaterialProgram, GlSceneRenderer, GlShadowApi, GlTextureApi, GlTextureDevice,
    GlVegetationRenderer, GlWorldView, MaterialFrame, PlaySession, RenderCamera, SceneTerrain,
    DIRECTIONAL_SHADOW_SPLITS,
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

#[derive(Clone, PartialEq)]
struct ShadowViewKey {
    clip: [f32; 16],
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
    stable_cascade_eye(eye, resolution, DIRECTIONAL_SHADOW_SPLITS[0])
}

fn stable_cascade_eye(eye: [f32; 3], resolution: u32, split: f32) -> [f32; 3] {
    let texels_per_step = 32.;
    let step = f64::from(split) * 2.4 * texels_per_step / f64::from(resolution);
    eye.map(|v| ((f64::from(v) / step).round() * step) as f32)
}

struct CachedShadow {
    views: [Option<ShadowViewKey>; 3],
    tile_count: usize,
    casters: CasterSnapshot,
}

fn dirty_shadow_tiles(
    views: &[Option<ShadowViewKey>; 3],
    keys: &[ShadowViewKey; 3],
    tile_count: usize,
) -> [bool; 3] {
    std::array::from_fn(|tile| tile < tile_count && views[tile].as_ref() != Some(&keys[tile]))
}

pub struct PlayerShadows {
    light_frame: gana_core::DirectionalLightFrame,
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
    #[cfg(test)]
    tile_refreshes: [u64; 3],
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
            light_frame: Default::default(),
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
            #[cfg(test)]
            tile_refreshes: [0; 3],
        })
    }

    pub(crate) fn cache_status(&self) -> (bool, u64) {
        (
            self.cached
                .as_ref()
                .is_some_and(|cache| cache.views[..cache.tile_count].iter().all(Option::is_some)),
            self.reuse_count,
        )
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
        let target = self.target.as_ref().unwrap();
        let tile_count = if target.is_cascaded() { 3 } else { 1 };
        let eyes = if target.is_cascaded() {
            DIRECTIONAL_SHADOW_SPLITS.map(|split| stable_cascade_eye(frame.eye, resolution, split))
        } else {
            [stable_shadow_eye(frame.eye, resolution); 3]
        };
        let shadow = if target.is_cascaded() {
            DirectionalShadow::camera_cascaded_at_with_frame(
                eyes,
                lighting.direction,
                resolution,
                &mut self.light_frame,
            )?
        } else {
            let center = std::array::from_fn(|i| eyes[0][i] + camera.forward()[i] * 20.);
            DirectionalShadow::camera_local_with_frame(
                center,
                lighting.direction,
                80.,
                200.,
                resolution,
                &mut self.light_frame,
            )?
        };
        let mut view = camera.terrain_view(110., 2., 16, 65536)?;
        let keys: [ShadowViewKey; 3] = std::array::from_fn(|tile| ShadowViewKey {
            clip: shadow.cascades.map_or(shadow.clip, |c| c.clips[tile]),
            eye: eyes[tile],
            vertical_fov: view.lod.vertical_fov,
            viewport_height: if target.is_cascaded() {
                resolution
            } else {
                view.lod.viewport_height
            },
            session: source.session_frame(),
            virtual_revision: virtual_textures
                .as_ref()
                .map(|textures| textures.revision()),
        });
        // One caster snapshot serves all tiles. A scene change invalidates every
        // tile, while camera movement only invalidates the affected projections.
        let mut cache = self
            .cached
            .take()
            .filter(|cache| {
                cache.tile_count == tile_count
                    && cache
                        .casters
                        .matches(source.scene(), |id| source.visible(id))
            })
            .unwrap_or_else(|| CachedShadow {
                views: std::array::from_fn(|_| None),
                tile_count,
                casters: CasterSnapshot::capture(source.scene(), |id| source.visible(id)),
            });
        let dirty = dirty_shadow_tiles(&cache.views, &keys, tile_count);
        if !dirty.iter().any(|v| *v) {
            self.reuse_count = self.reuse_count.saturating_add(1);
            self.cached = Some(cache);
            target.bind_sampling();
            return Ok(Some(shadow));
        }
        // The cache is absent from self until all submissions succeed.
        target.render_selected_tiles(Some(&dirty[..tile_count]), |tile| {
            #[cfg(test)]
            {
                self.tile_refreshes[tile] += 1;
            }
            cache.views[tile] = None;
            let clip = keys[tile].clip;
            let shadow_eye = eyes[tile];
            let depth_frame = MaterialFrame {
                eye: shadow_eye,
                view_projection: clip,
                ..*frame
            };
            view.camera = shadow_eye;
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
            let settled = terrain.loaded_chunks == 0
                && terrain.rebuilt_chunks == 0
                && terrain.removed_chunks == 0
                && vegetation_settled;
            if settled {
                cache.views[tile] = Some(keys[tile].clone());
            }
            Ok(())
        })?;
        self.refresh_count = self.refresh_count.saturating_add(1);
        self.cached = Some(cache);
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
    fn cascade_updates_follow_independent_grids_and_resource_revisions() {
        let keys = |eye, revision| {
            let eyes = DIRECTIONAL_SHADOW_SPLITS.map(|split| stable_cascade_eye(eye, 1024, split));
            let shadow = DirectionalShadow::camera_cascaded_at(eyes, [0.2, -1., 0.3], 1024)
                .unwrap()
                .cascades
                .unwrap();
            std::array::from_fn(|tile| ShadowViewKey {
                clip: shadow.clips[tile],
                eye: eyes[tile],
                vertical_fov: 1.,
                viewport_height: 1024,
                session: None,
                virtual_revision: Some(revision),
            })
        };
        let initial = keys([0.; 3], 0);
        let cached = initial.clone().map(Some);
        assert_eq!(dirty_shadow_tiles(&cached, &initial, 3), [false; 3]);
        let moved = keys([0.7, 0., 0.], 0);
        assert_eq!(dirty_shadow_tiles(&cached, &moved, 3), [true, false, false]);
        assert_eq!(
            dirty_shadow_tiles(&cached, &keys([0.7, 0., 0.], 1), 3),
            [true; 3]
        );
        let mut pending = cached;
        pending[1] = None;
        assert_eq!(
            dirty_shadow_tiles(&pending, &initial, 3),
            [false, true, false]
        );
        assert_eq!(dirty_shadow_tiles(&pending, &initial, 1), [false; 3]);
    }

    #[test]
    #[ignore = "Requires a Windows OpenGL driver and desktop session"]
    fn player_refreshes_only_changed_shadow_tiles() {
        let _window = crate::window::Window::create(false).unwrap();
        unsafe {
            let (buffers, draws, texture_api) = crate::gl::draw_apis().unwrap();
            let mut textures = GlTextureDevice::new(texture_api, 128 << 20);
            let mut shadows = PlayerShadows::new(
                crate::gl::shadow_api().unwrap(),
                texture_api,
                buffers,
                draws,
                crate::gl::material_api().unwrap(),
            )
            .unwrap();
            let mut scene = scene();
            scene.lighting.shadow_quality = gana_core::ShadowQuality::Low;
            let mut render = |shadows: &mut PlayerShadows, scene: &Scene, eye| {
                let camera = RenderCamera::perspective(
                    eye,
                    [[-1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
                    1.,
                    [128, 128],
                    [0.1, 1000.],
                )
                .unwrap();
                let frame = MaterialFrame::from_scene_lighting(
                    camera.view_projection(),
                    eye,
                    scene.lighting,
                )
                .unwrap();
                shadows
                    .render_with_virtual(
                        ShadowSource::Scene(scene),
                        camera,
                        &frame,
                        &mut textures,
                        None,
                    )
                    .unwrap();
            };
            for _ in 0..32 {
                render(&mut shadows, &scene, [0.; 3]);
                if shadows.cache_status().0 {
                    break;
                }
            }
            assert!(shadows.cache_status().0);
            assert!(shadows.target.as_ref().unwrap().is_cascaded());
            let before = shadows.tile_refreshes;
            render(&mut shadows, &scene, [1.1, 0., 0.]);
            assert_eq!(shadows.tile_refreshes[0], before[0] + 1);
            assert_eq!(shadows.tile_refreshes[1..], before[1..]);
            scene.objects[0].transform.position[0] += 1.;
            render(&mut shadows, &scene, [1.1, 0., 0.]);
            for tile in 0..3 {
                assert_eq!(
                    shadows.tile_refreshes[tile],
                    before[tile] + if tile == 0 { 2 } else { 1 }
                );
            }
            #[link(name = "opengl32")]
            extern "system" {
                fn glFinish();
            }
            let before = shadows.tile_refreshes;
            let refreshes = shadows.refresh_count;
            glFinish();
            let start = std::time::Instant::now();
            for frame in 1..=120 {
                render(&mut shadows, &scene, [1.1 + frame as f32 * 0.1, 0., 0.]);
            }
            glFinish();
            let draws: [u64; 3] = std::array::from_fn(|i| shadows.tile_refreshes[i] - before[i]);
            let whole_atlas_draws = (shadows.refresh_count - refreshes) * 3;
            println!(
                "Synthetic player shadow motion: tile draws {draws:?}, whole atlas equivalent {whole_atlas_draws}, synchronized elapsed {:.3} ms",
                start.elapsed().as_secs_f64() * 1000.
            );
            assert!(draws.iter().sum::<u64>() < whole_atlas_draws);
        }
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
