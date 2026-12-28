//! Editor ownership of the shared GPU virtual texture streamer.
use gana_core::{MaterialTextureChannel, Scene, VirtualTextureSource};
use gana_runtime::{
    GlSceneVirtualTextures, GlTextureApi, GlVirtualTextureConfig, GlVirtualTextureInstall,
    PreparedGlVirtualTextures, RenderBatch, SceneVirtualTextureBindings, VirtualTextureInfo,
};
use std::{
    ffi::c_void,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
        Arc,
    },
};

#[derive(Default)]
pub struct VirtualTextureViewport {
    textures: Option<GlSceneVirtualTextures>,
    installing: Option<GlVirtualTextureInstall>,
    roots: Vec<PathBuf>,
    bindings: Vec<gana_core::VirtualTextureBinding>,
    error: Option<String>,
    uploaded: usize,
    revision: Option<u64>,
    worker: Option<Worker>,
    pending: Option<PrepareJob>,
    cancelled: Option<Arc<AtomicBool>>,
    generation: u64,
}

struct PrepareJob {
    generation: u64,
    snapshot: SceneVirtualTextureBindings,
    bindings: Vec<gana_core::VirtualTextureBinding>,
    roots: Vec<PathBuf>,
    config: GlVirtualTextureConfig,
    cancelled: Arc<AtomicBool>,
}

struct Worker {
    jobs: SyncSender<PrepareJob>,
    results: Receiver<(u64, Result<PreparedGlVirtualTextures, String>)>,
}

impl Worker {
    fn new() -> Result<Self, String> {
        let (jobs, incoming) = mpsc::sync_channel::<PrepareJob>(1);
        let (completed, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("gana-virtual-initialization".into())
            .spawn(move || {
                while let Ok(job) = incoming.recv() {
                    let generation = job.generation;
                    let cancelled = Arc::clone(&job.cancelled);
                    let result =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prepare(job)))
                            .unwrap_or_else(|_| Err("Virtual texture preparation panicked".into()));
                    if !cancelled.load(Ordering::Acquire)
                        && completed.send((generation, result)).is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|e| format!("Cannot start virtual texture initialization: {e}"))?;
        Ok(Self { jobs, results })
    }
}

fn prepare(job: PrepareJob) -> Result<PreparedGlVirtualTextures, String> {
    let mut sources = std::collections::BTreeMap::<String, Arc<dyn VirtualTextureSource>>::new();
    for binding in &job.bindings {
        if job.cancelled.load(Ordering::Acquire) {
            return Err("Virtual texture preparation cancelled".into());
        }
        if sources.contains_key(&binding.manifest) {
            continue;
        }
        let root = job
            .roots
            .iter()
            .find(|root| root.join(&binding.manifest).is_file())
            .ok_or_else(|| format!("Missing virtual texture {}", binding.manifest))?;
        let path = root.join(&binding.manifest);
        crate::virtual_texture_job::project_manifest(root, &path, binding.channel)?;
        sources.insert(
            binding.manifest.clone(),
            Arc::new(gana_assets::FileVirtualTexture::open(&path)?),
        );
    }
    let config = job.config.fit_atlases(
        sources.values().map(|s| (s.dimensions().2, s.usage())),
        sources.len(),
    )?;
    PreparedGlVirtualTextures::new(
        job.snapshot,
        config,
        |path| {
            sources
                .get(path)
                .cloned()
                .ok_or_else(|| format!("Missing virtual texture {path}"))
        },
        || job.cancelled.load(Ordering::Acquire),
    )
}

impl Drop for VirtualTextureViewport {
    fn drop(&mut self) {
        if let Some(cancelled) = &self.cancelled {
            cancelled.store(true, Ordering::Release);
        }
    }
}

unsafe fn gl_api() -> Result<(GlTextureApi, gana_runtime::GlTexSubImage2D), String> {
    macro_rules! load {
        ($name:literal, $ty:ty) => {{
            let p = unsafe { crate::native::wglGetProcAddress(concat!($name, "\0").as_ptr()) };
            if p.is_null() || p as usize <= 3 || p as usize == usize::MAX {
                return Err(format!("OpenGL entry point {} is unavailable", $name));
            }
            unsafe { std::mem::transmute::<*const c_void, $ty>(p) }
        }};
    }
    Ok((
        GlTextureApi {
            gen_textures: crate::native::glGenTextures,
            delete_textures: crate::native::glDeleteTextures,
            bind_texture: crate::native::glBindTexture,
            tex_image_2d: crate::native::glTexImage2D,
            tex_parameter_i: crate::native::glTexParameteri,
            active_texture: load!("glActiveTexture", unsafe extern "system" fn(u32)),
            get_error: crate::native::glGetError,
        },
        load!("glTexSubImage2D", gana_runtime::GlTexSubImage2D),
    ))
}

impl VirtualTextureViewport {
    /// Advance streaming and report changes that invalidate cached shadows.
    pub fn frame(
        &mut self,
        scene: &Scene,
        roots: Vec<PathBuf>,
        batches: &[RenderBatch],
        matrix: [f32; 16],
        viewport: [u32; 2],
    ) -> bool {
        let rebuilt = self.roots != roots || self.bindings != scene.virtual_texture_bindings;
        if rebuilt {
            if let Some(cancelled) = self.cancelled.take() {
                cancelled.store(true, Ordering::Release);
            }
            self.pending = None;
            self.installing = None;
            self.generation = self.generation.wrapping_add(1);
            self.textures = None;
            self.uploaded = 0;
            self.roots = roots;
            self.bindings.clone_from(&scene.virtual_texture_bindings);
            self.error = None;
            if !self.bindings.is_empty() {
                let result = (|| unsafe {
                    let mut side = 0;
                    let mut units = 0;
                    crate::native::glGetIntegerv(0x0d33, &mut side);
                    crate::native::glGetIntegerv(0x8872, &mut units);
                    if side <= 0 || units < 15 {
                        return Err("Virtual textures require 15 fragment texture units".into());
                    }
                    let snapshot = SceneVirtualTextureBindings::from_scene(scene)?;
                    if self.worker.is_none() {
                        self.worker = Some(Worker::new()?);
                    }
                    let cancelled = Arc::new(AtomicBool::new(false));
                    self.cancelled = Some(Arc::clone(&cancelled));
                    Ok(PrepareJob {
                        generation: self.generation,
                        snapshot,
                        bindings: self.bindings.clone(),
                        roots: self.roots.clone(),
                        config: GlVirtualTextureConfig {
                            max_texture_side: side as u32,
                            ..Default::default()
                        },
                        cancelled,
                    })
                })();
                match result {
                    Ok(job) => self.pending = Some(job),
                    Err(error) => self.error = Some(error),
                }
            }
        }
        if let Some(worker) = &self.worker {
            if let Some(job) = self.pending.take() {
                match worker.jobs.try_send(job) {
                    Ok(()) => (),
                    Err(TrySendError::Full(job)) => self.pending = Some(job),
                    Err(TrySendError::Disconnected(_)) => {
                        self.error = Some("Virtual texture worker stopped".into())
                    }
                }
            }
            while let Ok((generation, result)) = worker.results.try_recv() {
                if generation != self.generation {
                    continue;
                }
                let result = result.and_then(|prepared| unsafe {
                    let (api, sub_image) = gl_api()?;
                    Ok(GlVirtualTextureInstall::new(api, sub_image, prepared))
                });
                match result {
                    Ok(install) => self.installing = Some(install),
                    Err(error) => self.error = Some(error),
                }
            }
        }
        if let Some(install) = &mut self.installing {
            match unsafe { install.advance(2, 8 * 1024 * 1024) } {
                Ok(false) => (),
                Ok(true) => {
                    match self
                        .installing
                        .take()
                        .expect("active installation")
                        .finish()
                    {
                        Ok(textures) => self.textures = Some(textures),
                        Err(error) => self.error = Some(error),
                    }
                }
                Err(error) => {
                    self.installing = None;
                    self.error = Some(error);
                }
            }
        }
        if let Some(textures) = &mut self.textures {
            match textures.prepare_frame(scene, scene, batches, matrix, viewport) {
                Ok(stats) => self.uploaded = self.uploaded.saturating_add(stats.uploaded),
                Err(error) => {
                    self.error = Some(error);
                    self.textures = None;
                }
            }
        }
        let revision = self.textures.as_ref().map(|textures| textures.revision());
        let changed = rebuilt || self.revision != revision;
        self.revision = revision;
        changed
    }

    pub fn has(&self, mesh: u64, slot: Option<u32>, channel: MaterialTextureChannel) -> bool {
        self.textures.as_ref().is_some_and(|t| {
            slot.and_then(|slot| t.registry().texture(mesh, slot, channel))
                .is_some()
        })
    }

    pub fn bind(
        &mut self,
        mesh: u64,
        slot: Option<u32>,
        depth: bool,
    ) -> Vec<(MaterialTextureChannel, VirtualTextureInfo, u32)> {
        let (Some(textures), Some(slot)) = (&self.textures, slot) else {
            return Vec::new();
        };
        let mut maps = Vec::new();
        for (channel, unit) in [
            (MaterialTextureChannel::BaseColor, 0),
            (MaterialTextureChannel::Normal, 1),
            (MaterialTextureChannel::MetallicRoughness, 3),
            (MaterialTextureChannel::Emissive, 6),
            (MaterialTextureChannel::Occlusion, 7),
        ] {
            if depth && channel != MaterialTextureChannel::BaseColor {
                continue;
            }
            match textures.bind_material_at(mesh, slot, channel, unit, 10 + channel.index() as u32)
            {
                Ok(Some((info, columns))) => maps.push((channel, info, columns)),
                Ok(None) => (),
                Err(error) => self.error = Some(error),
            }
        }
        maps
    }

    pub fn warning(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn uploaded_pages(&self) -> usize {
        self.uploaded
    }
}
