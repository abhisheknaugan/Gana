//! Prepare streamed world material pages off the presentation thread.
use crate::gl;
use gana_core::{Scene, VirtualTextureBinding, VirtualTextureSource};
use gana_runtime::{
    GlSceneVirtualTextures, GlTextureApi, GlVirtualTextureConfig, GlVirtualTextureInstall,
    PreparedGlVirtualTextures, SceneVirtualTextureBindings,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
        Arc,
    },
};

struct Job {
    generation: u64,
    root: PathBuf,
    snapshot: SceneVirtualTextureBindings,
    bindings: Vec<VirtualTextureBinding>,
    config: GlVirtualTextureConfig,
    cancelled: Arc<AtomicBool>,
}

fn prepare(job: Job) -> Result<PreparedGlVirtualTextures, String> {
    let mut sources = BTreeMap::<String, Arc<dyn VirtualTextureSource>>::new();
    for binding in &job.bindings {
        if job.cancelled.load(Ordering::Acquire) {
            return Err("Virtual texture preparation cancelled".into());
        }
        if sources.contains_key(&binding.manifest) {
            continue;
        }
        let path = job
            .root
            .join(&binding.manifest)
            .canonicalize()
            .map_err(|e| format!("Cannot resolve {}: {e}", binding.manifest))?;
        if !path.starts_with(&job.root) || !path.is_file() {
            return Err(format!(
                "Virtual texture outside world: {}",
                binding.manifest
            ));
        }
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

struct Worker {
    jobs: SyncSender<Job>,
    results: Receiver<(u64, Result<PreparedGlVirtualTextures, String>)>,
}

impl Worker {
    fn new() -> Result<Self, String> {
        let (jobs, incoming) = mpsc::sync_channel::<Job>(1);
        let (completed, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("gana-world-virtual-textures".into())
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
            .map_err(|e| format!("Cannot start world texture worker: {e}"))?;
        Ok(Self { jobs, results })
    }
}

/// Owns the CPU preparation and incremental GPU installation for a world.
/// GPU resources must be dropped while the original GL context is current.
pub struct StreamedVirtualTextures {
    root: PathBuf,
    api: GlTextureApi,
    bindings: Vec<VirtualTextureBinding>,
    worker: Option<Worker>,
    pending: Option<Job>,
    cancelled: Option<Arc<AtomicBool>>,
    generation: u64,
    installing: Option<GlVirtualTextureInstall>,
}

impl StreamedVirtualTextures {
    pub fn new(root: &Path, api: GlTextureApi) -> Self {
        Self {
            root: root.to_owned(),
            api,
            bindings: Vec::new(),
            worker: None,
            pending: None,
            cancelled: None,
            generation: 0,
            installing: None,
        }
    }

    /// Call with the original GL context current, before drawing the scene.
    pub fn update(
        &mut self,
        scene: &Scene,
        active: &mut Option<GlSceneVirtualTextures>,
        profiling: bool,
    ) -> Result<(), String> {
        if self.bindings != scene.virtual_texture_bindings {
            if let Some(cancelled) = self.cancelled.take() {
                cancelled.store(true, Ordering::Release);
            }
            self.pending = None;
            self.installing = None;
            self.generation = self.generation.wrapping_add(1);
            self.bindings.clone_from(&scene.virtual_texture_bindings);
            let reused = match active.as_mut() {
                Some(textures) => textures.rebind_scene(scene)?,
                None => false,
            };
            if !reused {
                *active = None;
                if !self.bindings.is_empty() {
                    let snapshot = SceneVirtualTextureBindings::from_scene(scene)?;
                    let (mut side, mut units) = (0, 0);
                    unsafe {
                        gana_win32::glGetIntegerv(0x0d33, &mut side);
                        gana_win32::glGetIntegerv(0x8872, &mut units);
                    }
                    if side <= 0 || units < 15 {
                        return Err("Virtual textures require 15 fragment texture units".into());
                    }
                    if self.worker.is_none() {
                        self.worker = Some(Worker::new()?);
                    }
                    let cancelled = Arc::new(AtomicBool::new(false));
                    self.cancelled = Some(Arc::clone(&cancelled));
                    self.pending = Some(Job {
                        generation: self.generation,
                        root: self.root.clone(),
                        snapshot,
                        bindings: self.bindings.clone(),
                        cancelled,
                        config: GlVirtualTextureConfig {
                            max_texture_side: side as u32,
                            ..Default::default()
                        },
                    });
                }
            }
        }
        if let Some(worker) = &self.worker {
            if let Some(job) = self.pending.take() {
                match worker.jobs.try_send(job) {
                    Ok(()) => (),
                    Err(TrySendError::Full(job)) => self.pending = Some(job),
                    Err(TrySendError::Disconnected(_)) => {
                        return Err("World texture worker stopped".into())
                    }
                }
            }
            while let Ok((generation, result)) = worker.results.try_recv() {
                if generation == self.generation {
                    self.installing = Some(GlVirtualTextureInstall::new(
                        self.api,
                        unsafe { gl::virtual_sub_image()? },
                        result?,
                    ));
                }
            }
        }
        if let Some(install) = &mut self.installing {
            if unsafe { install.advance(2, 8 * 1024 * 1024)? } {
                let mut textures = self
                    .installing
                    .take()
                    .expect("active installation")
                    .finish()?;
                textures.set_profiling(profiling);
                *active = Some(textures);
            }
        }
        Ok(())
    }
}

impl Drop for StreamedVirtualTextures {
    fn drop(&mut self) {
        if let Some(cancelled) = &self.cancelled {
            cancelled.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{Material, MaterialTextureChannel, Mesh, MeshAsset, Texture, TextureUsage};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn world_preparation_checks_products_and_cancellation() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "gana-streamed-textures-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&root).unwrap();
        let image = Texture::new(2, 2, [20, 40, 80, 255].repeat(4)).unwrap();
        let source = root.join("source.png");
        std::fs::write(&source, gana_assets::encode_png_texture(&image)).unwrap();
        gana_assets::build_virtual_texture(&source, &root.join("product"), 32, TextureUsage::Color)
            .unwrap();
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Material::default()], vec![0])
            .unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        scene
            .set_virtual_texture_binding(VirtualTextureBinding {
                mesh,
                material: 0,
                channel: MaterialTextureChannel::BaseColor,
                manifest: "product/pages.gvt".into(),
            })
            .unwrap();
        let job = || Job {
            generation: 1,
            root: root.canonicalize().unwrap(),
            snapshot: SceneVirtualTextureBindings::from_scene(&scene).unwrap(),
            bindings: scene.virtual_texture_bindings.clone(),
            config: Default::default(),
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        assert!(prepare(job()).is_ok());
        let cancelled = job();
        cancelled.cancelled.store(true, Ordering::Release);
        assert!(prepare(cancelled).is_err());
        let mut missing = job();
        missing.bindings[0].manifest = "missing/pages.gvt".into();
        assert!(prepare(missing).is_err());
        let mut outside = job();
        outside.root = root.join("product").canonicalize().unwrap();
        outside.bindings[0].manifest = "../source.png".into();
        assert!(prepare(outside).err().unwrap().contains("outside world"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
