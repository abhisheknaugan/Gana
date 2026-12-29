//! Connect persistent scene material channels to asynchronous virtual pages.
use super::{
    AsyncVirtualTextureStreamer, TexturePage, VirtualPageTable, VirtualPageUpload,
    VirtualTextureInfo,
};
use gana_core::{
    MaterialTextureChannel, Scene, TextureUsage, VirtualTextureBinding, VirtualTextureSource,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// A scene-local registration table. IDs remain stable for this instance and
/// are shared by all material channels referencing the same manifest.
pub struct SceneVirtualTextures {
    bindings: BTreeMap<(u64, u32, MaterialTextureChannel), u64>,
    manifests: BTreeMap<String, u64>,
    info: BTreeMap<u64, VirtualTextureInfo>,
    usage: BTreeMap<u64, TextureUsage>,
    stream: AsyncVirtualTextureStreamer,
}

/// A validated, lightweight snapshot that can cross to an IO worker without
/// copying scene geometry or texture pixels.
#[derive(Clone)]
pub struct SceneVirtualTextureBindings {
    bindings: Vec<VirtualTextureBinding>,
}

impl SceneVirtualTextureBindings {
    pub fn from_scene(scene: &Scene) -> Result<Self, String> {
        scene.validate_virtual_texture_bindings()?;
        Ok(Self {
            bindings: scene.virtual_texture_bindings.clone(),
        })
    }
}

impl SceneVirtualTextures {
    /// Load each distinct manifest once. The loader can use the asset layer's
    /// checked project-relative resolver. No page pixels are read here.
    pub fn new(
        scene: &Scene,
        slots: usize,
        max_in_flight: usize,
        load: impl FnMut(&str) -> Result<Arc<dyn VirtualTextureSource>, String>,
    ) -> Result<Self, String> {
        Self::from_bindings(
            SceneVirtualTextureBindings::from_scene(scene)?,
            slots,
            max_in_flight,
            load,
        )
    }

    pub fn from_bindings(
        snapshot: SceneVirtualTextureBindings,
        slots: usize,
        max_in_flight: usize,
        mut load: impl FnMut(&str) -> Result<Arc<dyn VirtualTextureSource>, String>,
    ) -> Result<Self, String> {
        let scene_bindings = snapshot.bindings;
        let mut stream = AsyncVirtualTextureStreamer::new(slots, max_in_flight)?;
        let mut manifests = BTreeMap::new();
        for binding in &scene_bindings {
            manifests.insert(binding.manifest.as_str(), None);
        }
        let mut info = BTreeMap::new();
        let mut usages = BTreeMap::new();
        for (index, (manifest, id)) in manifests.iter_mut().enumerate() {
            let texture = index as u64 + 1;
            let source = load(manifest)?;
            let (width, height, tile) = source.dimensions();
            let usage = source.usage();
            usages.insert(texture, usage);
            if !stream.register(texture, source) {
                return Err(format!(
                    "Cannot register virtual texture {manifest} within the residency budget"
                ));
            }
            *id = Some((texture, usage));
            info.insert(
                texture,
                VirtualTextureInfo {
                    width,
                    height,
                    tile,
                },
            );
        }
        let mut bindings = BTreeMap::new();
        for binding in &scene_bindings {
            let (texture, usage) =
                manifests[binding.manifest.as_str()].expect("registered manifest");
            if usage != binding.channel.usage() {
                return Err(format!(
                    "Virtual texture usage does not match {:?}: {}",
                    binding.channel, binding.manifest
                ));
            }
            bindings.insert((binding.mesh, binding.material, binding.channel), texture);
        }
        Ok(Self {
            bindings,
            manifests: manifests
                .into_iter()
                .map(|(path, entry)| (path.to_owned(), entry.expect("registered manifest").0))
                .collect(),
            info,
            usage: usages,
            stream,
        })
    }

    /// Rebuild the registry when scene bindings change. Material factors and
    /// unrelated scene edits do not require rebuilding it.
    pub fn matches_scene(&self, scene: &Scene) -> bool {
        if self.bindings.len() != scene.virtual_texture_bindings.len() {
            return false;
        }
        let mut seen = BTreeSet::new();
        scene.virtual_texture_bindings.iter().all(|binding| {
            let key = (binding.mesh, binding.material, binding.channel);
            seen.insert(key)
                && self
                    .bindings
                    .get(&key)
                    .is_some_and(|id| self.manifests.get(&binding.manifest) == Some(id))
        })
    }

    /// Switch the active bindings without discarding resident pages. Returns
    /// false when a new manifest requires a new registry. Failure leaves the
    /// existing bindings unchanged.
    pub fn rebind_scene(&mut self, scene: &Scene) -> Result<bool, String> {
        scene.validate_virtual_texture_bindings()?;
        let mut bindings = BTreeMap::new();
        for binding in &scene.virtual_texture_bindings {
            let Some(&id) = self.manifests.get(&binding.manifest) else {
                return Ok(false);
            };
            if self.usage.get(&id) != Some(&binding.channel.usage()) {
                return Err(format!(
                    "Virtual texture usage mismatch: {}",
                    binding.manifest
                ));
            }
            bindings.insert((binding.mesh, binding.material, binding.channel), id);
        }
        self.bindings = bindings;
        Ok(true)
    }

    pub fn texture(
        &self,
        mesh: u64,
        material: u32,
        channel: MaterialTextureChannel,
    ) -> Option<u64> {
        self.bindings.get(&(mesh, material, channel)).copied()
    }

    pub fn info(&self, texture: u64) -> Option<VirtualTextureInfo> {
        self.info.get(&texture).copied()
    }

    pub fn textures(&self) -> impl Iterator<Item = (u64, VirtualTextureInfo, TextureUsage)> + '_ {
        self.info
            .iter()
            .map(|(&id, &info)| (id, info, self.usage[&id]))
    }

    pub fn is_resident(&self, page: TexturePage) -> bool {
        self.stream
            .resolve(page)
            .is_some_and(|(resident, _)| resident == page)
    }

    pub(crate) fn prime_roots_until(
        &mut self,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<VirtualPageUpload>, String> {
        self.stream.prime_roots_until(cancelled)
    }

    pub fn begin_frame(&mut self) {
        self.stream.begin_frame();
    }

    pub fn request(&mut self, page: TexturePage, priority: f32) -> bool {
        self.stream.request(page, priority)
    }

    /// Reconcile the pending queue with the current camera's visible pages.
    pub(crate) fn replace_requests(
        &mut self,
        requests: &[(TexturePage, f32)],
        visible: &[TexturePage],
    ) {
        self.stream.replace_requests(requests, visible);
    }

    pub fn schedule(&mut self, limit: usize) -> Result<usize, String> {
        self.stream.schedule(limit)
    }

    /// The caller must upload each returned page or invalidate it.
    pub fn poll(&mut self, limit: usize) -> Vec<VirtualPageUpload> {
        self.stream.poll(limit)
    }

    pub fn invalidate(&mut self, page: TexturePage) -> Option<usize> {
        self.stream.invalidate(page)
    }

    pub fn page_table(&self, texture: u64, max_texels: usize) -> Result<VirtualPageTable, String> {
        self.stream.page_table(texture, max_texels)
    }

    pub(crate) fn page_table_regions(
        &self,
        page: TexturePage,
    ) -> Result<Vec<super::VirtualPageTableRegion>, String> {
        let info = self.info(page.texture).ok_or("Unknown virtual texture")?;
        super::page_table_regions(info, page, |entry| self.stream.resolve(entry))
    }

    pub(crate) fn page_table_until(
        &self,
        texture: u64,
        max_texels: usize,
        cancelled: impl FnMut() -> bool,
    ) -> Result<VirtualPageTable, String> {
        self.stream.page_table_until(texture, max_texels, cancelled)
    }

    pub fn revision(&self) -> u64 {
        self.stream.revision()
    }

    pub fn errors(&self) -> &BTreeMap<TexturePage, String> {
        self.stream.errors()
    }

    pub fn retry(&mut self, page: TexturePage) -> bool {
        self.stream.retry(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{Material, Mesh, MeshAsset, Texture, TextureUsage, VirtualTextureBinding};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Source {
        usage: TextureUsage,
        reads: Arc<AtomicUsize>,
    }

    impl VirtualTextureSource for Source {
        fn dimensions(&self) -> (u32, u32, u32) {
            (64, 32, 32)
        }

        fn usage(&self) -> TextureUsage {
            self.usage
        }

        fn read_page(&self, _: u8, _: u32, _: u32) -> Result<Texture, String> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            Texture::new(32, 32, [20, 40, 60, 255].repeat(32 * 32))
        }
    }

    fn scene() -> Scene {
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Material::default()], vec![0])
            .unwrap();
        let asset = MeshAsset::new("Triangle".into(), mesh).unwrap();
        let mut scene = Scene::default();
        let id = asset.id;
        scene.assets.push(asset);
        for channel in [
            MaterialTextureChannel::BaseColor,
            MaterialTextureChannel::Emissive,
        ] {
            scene
                .set_virtual_texture_binding(VirtualTextureBinding {
                    mesh: id,
                    material: 0,
                    channel,
                    manifest: "textures/shared.gvt".into(),
                })
                .unwrap();
        }
        scene
    }

    #[test]
    fn shared_manifests_register_once_without_reading_pages() {
        let scene = scene();
        let reads = Arc::new(AtomicUsize::new(0));
        let mut loads = 0;
        let mut textures = SceneVirtualTextures::new(&scene, 4, 2, |_| {
            loads += 1;
            Ok(Arc::new(Source {
                usage: TextureUsage::Color,
                reads: Arc::clone(&reads),
            }))
        })
        .unwrap();
        let mesh = scene.assets[0].id;
        let id = textures
            .texture(mesh, 0, MaterialTextureChannel::BaseColor)
            .unwrap();
        assert_eq!(
            textures.texture(mesh, 0, MaterialTextureChannel::Emissive),
            Some(id)
        );
        assert_eq!(loads, 1);
        assert!(textures.matches_scene(&scene));
        let mut reordered = scene.clone();
        reordered.virtual_texture_bindings.reverse();
        assert!(textures.matches_scene(&reordered));
        reordered.virtual_texture_bindings[0].manifest = "textures/changed.gvt".into();
        assert!(!textures.matches_scene(&reordered));
        reordered.virtual_texture_bindings[0] = reordered.virtual_texture_bindings[1].clone();
        assert!(!textures.matches_scene(&reordered));
        assert_eq!(reads.load(Ordering::SeqCst), 0);
        assert_eq!(textures.info(id).unwrap().width, 64);
        assert_eq!(textures.schedule(1).unwrap(), 1);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if !textures.poll(1).is_empty() {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert!(textures.page_table(id, 64).is_ok());
    }

    #[test]
    fn rejects_wrong_usage_and_loader_errors() {
        let scene = scene();
        assert!(SceneVirtualTextures::new(&scene, 4, 2, |_| {
            Ok(Arc::new(Source {
                usage: TextureUsage::Data,
                reads: Arc::default(),
            }))
        })
        .is_err());
        assert!(SceneVirtualTextures::new(&scene, 4, 2, |_| Err("missing".into())).is_err());
    }

    #[test]
    fn streamed_rebinding_reuses_pages_and_is_atomic() {
        let scene = scene();
        let reads = Arc::new(AtomicUsize::new(0));
        let mut loads = 0;
        let mut textures = SceneVirtualTextures::new(&scene, 4, 2, |_| {
            loads += 1;
            Ok(Arc::new(Source {
                usage: TextureUsage::Color,
                reads: Arc::clone(&reads),
            }))
        })
        .unwrap();
        let id = textures
            .texture(scene.assets[0].id, 0, MaterialTextureChannel::BaseColor)
            .unwrap();
        assert_eq!(textures.schedule(1).unwrap(), 1);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while textures.poll(1).is_empty() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let resident = textures.revision();
        let mut unloaded = scene.clone();
        unloaded.virtual_texture_bindings.clear();
        assert!(textures.rebind_scene(&unloaded).unwrap());
        assert!(textures.matches_scene(&unloaded));
        assert!(textures.rebind_scene(&scene).unwrap());
        assert_eq!(
            textures.texture(scene.assets[0].id, 0, MaterialTextureChannel::BaseColor),
            Some(id)
        );
        let mut missing = scene.clone();
        missing.virtual_texture_bindings[0].manifest = "textures/new.gvt".into();
        assert!(!textures.rebind_scene(&missing).unwrap());
        assert!(textures.matches_scene(&scene));
        let mut wrong_usage = scene.clone();
        wrong_usage.virtual_texture_bindings[0].channel = MaterialTextureChannel::Normal;
        assert!(textures.rebind_scene(&wrong_usage).is_err());
        assert!(textures.matches_scene(&scene));
        assert_eq!(loads, 1);
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert_eq!(textures.revision(), resident);
    }
}
