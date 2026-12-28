//! Bounded editor previews assembled from checked virtual texture mip pages.
use gana_core::{
    MaterialTextureChannel, Scene, Texture, TextureUsage, VirtualTextureBinding,
    VirtualTextureSource,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};

const PREVIEW_SIDE: u32 = 1024;
const CACHE_ENTRIES: usize = 32;
const QUEUE_SIZE: usize = 8;

/// Decode only the mip needed for the editor preview.
fn assemble_preview(source: &dyn VirtualTextureSource) -> Result<Texture, String> {
    let (width, height, tile) = source.dimensions();
    if width == 0 || height == 0 || tile == 0 || tile > 1024 {
        return Err("Invalid virtual texture dimensions".into());
    }
    let mut scale = 1u32;
    let mut mip = 0u8;
    while width.div_ceil(scale) > PREVIEW_SIDE || height.div_ceil(scale) > PREVIEW_SIDE {
        scale = scale.checked_mul(2).ok_or("Virtual texture mip overflow")?;
        mip = mip.checked_add(1).ok_or("Virtual texture mip overflow")?;
    }
    let (w, h) = (width.div_ceil(scale), height.div_ceil(scale));
    let len = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or("Preview size overflow")?;
    let mut pixels = vec![0; len];
    for y in 0..h.div_ceil(tile) {
        for x in 0..w.div_ceil(tile) {
            let page = source.read_page(mip, x, y)?;
            if page.width() != tile || page.height() != tile {
                return Err("Invalid virtual texture page size".into());
            }
            let count = tile.min(w - x * tile) as usize * 4;
            for row in 0..tile.min(h - y * tile) as usize {
                let dst = ((y * tile) as usize + row) * w as usize * 4 + (x * tile) as usize * 4;
                let src = row * tile as usize * 4;
                pixels[dst..dst + count].copy_from_slice(&page.pixels()[src..src + count]);
            }
        }
    }
    Texture::new(w, h, pixels)
}

enum Entry {
    Pending,
    Ready(Texture),
    Failed(String),
}

struct Job {
    generation: u64,
    roots: Vec<PathBuf>,
    binding: VirtualTextureBinding,
}

type PreviewKey = (String, TextureUsage);
type ResultMessage = (u64, PreviewKey, Result<Texture, String>);

struct Worker {
    jobs: SyncSender<Job>,
    results: Receiver<ResultMessage>,
}

impl Worker {
    fn new() -> Result<Self, String> {
        let (jobs, incoming) = mpsc::sync_channel::<Job>(QUEUE_SIZE);
        let (completed, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("gana-virtual-preview".into())
            .spawn(move || {
                while let Ok(job) = incoming.recv() {
                    let result = (|| {
                        let root = job
                            .roots
                            .iter()
                            .find(|root| root.join(&job.binding.manifest).is_file())
                            .ok_or("Virtual texture manifest not found")?;
                        let path = root.join(&job.binding.manifest);
                        crate::virtual_texture_job::project_manifest(
                            root,
                            &path,
                            job.binding.channel,
                        )?;
                        let source = gana_assets::FileVirtualTexture::open(&path)?;
                        assemble_preview(&source)
                    })();
                    if completed
                        .send((
                            job.generation,
                            (job.binding.manifest, job.binding.channel.usage()),
                            result,
                        ))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { jobs, results })
    }
}

#[derive(Default)]
pub struct VirtualTexturePreview {
    roots: Vec<PathBuf>,
    bindings: Vec<VirtualTextureBinding>,
    lookup: BTreeMap<(u64, u32, MaterialTextureChannel), VirtualTextureBinding>,
    entries: BTreeMap<PreviewKey, (Entry, u64)>,
    worker: Option<Worker>,
    generation: u64,
    frame: u64,
    pressure: bool,
}

impl VirtualTexturePreview {
    /// Poll once per frame. Returns true when shadow or texture caches changed.
    pub fn begin_frame(&mut self, scene: &Scene, roots: &[PathBuf]) -> bool {
        self.frame = self.frame.wrapping_add(1);
        self.pressure = false;
        let mut changed = false;
        if self.roots != roots || self.bindings != scene.virtual_texture_bindings {
            self.roots = roots.to_owned();
            self.bindings.clone_from(&scene.virtual_texture_bindings);
            self.lookup = self
                .bindings
                .iter()
                .cloned()
                .map(|b| ((b.mesh, b.material, b.channel), b))
                .collect();
            self.entries.clear();
            self.generation = self.generation.wrapping_add(1);
            changed = true;
        }
        if let Some(worker) = &self.worker {
            while let Ok((generation, key, result)) = worker.results.try_recv() {
                if generation == self.generation {
                    if let Some((entry, _)) = self.entries.get_mut(&key) {
                        *entry = match result {
                            Ok(texture) => Entry::Ready(texture),
                            Err(error) => Entry::Failed(error),
                        };
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    /// Return a cached preview or schedule its checked pages in the background.
    pub fn request(
        &mut self,
        mesh: u64,
        slot: Option<u32>,
        channel: MaterialTextureChannel,
    ) -> (Option<Texture>, bool) {
        let Some(binding) = slot.and_then(|slot| self.lookup.get(&(mesh, slot, channel))) else {
            return (None, false);
        };
        if self.roots.is_empty() {
            return (None, false);
        }
        let key = (binding.manifest.clone(), channel.usage());
        if let Some((entry, used)) = self.entries.get_mut(&key) {
            *used = self.frame;
            return match entry {
                Entry::Ready(texture) => (Some(texture.clone()), false),
                Entry::Pending => (None, true),
                Entry::Failed(_) => (None, false),
            };
        }
        if self.entries.len() >= CACHE_ENTRIES {
            let victim = self
                .entries
                .iter()
                .filter(|(_, (entry, used))| {
                    !matches!(entry, Entry::Pending) && *used != self.frame
                })
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| key.clone());
            let Some(victim) = victim else {
                self.pressure = true;
                return (None, false);
            };
            self.entries.remove(&victim);
        }
        if self.worker.is_none() {
            match Worker::new() {
                Ok(worker) => self.worker = Some(worker),
                Err(error) => {
                    self.entries.insert(key, (Entry::Failed(error), self.frame));
                    return (None, false);
                }
            }
        }
        let Some(worker) = &self.worker else {
            return (None, false);
        };
        let job = Job {
            generation: self.generation,
            roots: self.roots.clone(),
            binding: binding.clone(),
        };
        match worker.jobs.try_send(job) {
            Ok(()) => {
                self.entries.insert(key, (Entry::Pending, self.frame));
                (None, true)
            }
            Err(TrySendError::Full(_)) => (None, true),
            Err(TrySendError::Disconnected(_)) => (None, false),
        }
    }

    pub fn texture_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.entries.values().filter_map(|(entry, _)| match entry {
            Entry::Ready(texture) => Some(texture.content_id()),
            _ => None,
        })
    }

    pub fn warning(&self) -> Option<String> {
        if self.roots.is_empty() && !self.bindings.is_empty() {
            return Some("Open the asset folder to preview virtual textures".into());
        }
        if self.pressure {
            return Some("Virtual texture preview cache is full".into());
        }
        self.entries
            .iter()
            .find_map(|((path, _), (entry, _))| match entry {
                Entry::Failed(error) => Some(format!(
                    "Virtual texture preview failed for {path}: {error}"
                )),
                _ => None,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant, SystemTime};

    struct Pages {
        reads: AtomicUsize,
        invalid: bool,
    }

    impl VirtualTextureSource for Pages {
        fn dimensions(&self) -> (u32, u32, u32) {
            (1537, 777, 256)
        }

        fn usage(&self) -> TextureUsage {
            TextureUsage::Color
        }

        fn read_page(&self, mip: u8, x: u32, y: u32) -> Result<Texture, String> {
            assert_eq!(mip, 1);
            self.reads.fetch_add(1, Ordering::SeqCst);
            if self.invalid {
                return Texture::new(1, 1, vec![0; 4]);
            }
            Texture::new(256, 256, [x as u8, y as u8, 0, 255].repeat(256 * 256))
        }
    }

    #[test]
    fn assembles_only_preview_mip_and_crops_edge_pages() {
        let pages = Pages {
            reads: AtomicUsize::new(0),
            invalid: false,
        };
        let preview = assemble_preview(&pages).unwrap();
        assert_eq!((preview.width(), preview.height()), (769, 389));
        assert_eq!(pages.reads.load(Ordering::SeqCst), 8);
        let last = ((389 * 769) - 1) * 4;
        assert_eq!(&preview.pixels()[last..last + 4], &[3, 1, 0, 255]);
        assert!(assemble_preview(&Pages {
            invalid: true,
            ..pages
        })
        .is_err());
    }

    #[test]
    fn preview_worker_loads_project_binding_and_clears_on_change() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "gana-virtual-preview-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&root).unwrap();
        let image = Texture::new(2, 2, [30, 60, 90, 255].repeat(4)).unwrap();
        let input = root.join("source.png");
        std::fs::write(&input, gana_assets::encode_png_texture(&image)).unwrap();
        gana_assets::build_virtual_texture(&input, &root.join("product"), 32, TextureUsage::Color)
            .unwrap();
        let mesh = gana_core::Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![gana_core::Material::default()], vec![0])
            .unwrap();
        let mut scene = Scene::default();
        let id = scene
            .add_asset(gana_core::MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        scene
            .set_virtual_texture_binding(VirtualTextureBinding {
                mesh: id,
                material: 0,
                channel: MaterialTextureChannel::BaseColor,
                manifest: "product/pages.gvt".into(),
            })
            .unwrap();
        let mut cache = VirtualTexturePreview::default();
        cache.begin_frame(&scene, std::slice::from_ref(&root));
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let (texture, pending) = cache.request(id, Some(0), MaterialTextureChannel::BaseColor);
            if let Some(texture) = texture {
                assert_eq!(texture, image);
                break;
            }
            assert!(pending && Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
            cache.begin_frame(&scene, std::slice::from_ref(&root));
        }
        scene.virtual_texture_bindings.clear();
        assert!(cache.begin_frame(&scene, std::slice::from_ref(&root)));
        assert!(cache.texture_ids().next().is_none());
        assert!(cache
            .request(id, Some(0), MaterialTextureChannel::BaseColor)
            .0
            .is_none());
        drop(cache);
        std::fs::remove_dir_all(root).unwrap();
    }
}
