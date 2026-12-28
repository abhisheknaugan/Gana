//! Bounded scene residency and OpenGL atlas ownership for virtual materials.
use crate::virtual_texture_projection::{RequestPlanner, RequestView};
use crate::{
    GlTexSubImage2D, GlTextureApi, GlVirtualAtlas, SceneVirtualTextureBindings,
    SceneVirtualTextures, TexturePage, VirtualMaterialMap, VirtualPageUpload,
};
use gana_core::{Scene, TextureUsage, VirtualTextureSource};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Arc,
};

#[derive(Clone, Copy, Debug)]
pub struct GlVirtualTextureConfig {
    pub slots: usize,
    pub in_flight: usize,
    pub requests_per_frame: usize,
    pub uploads_per_frame: usize,
    pub atlas_bytes: usize,
    pub table_bytes: usize,
    pub max_texture_side: u32,
}

impl Default for GlVirtualTextureConfig {
    fn default() -> Self {
        Self {
            slots: 64,
            in_flight: 16,
            requests_per_frame: 16,
            uploads_per_frame: 4,
            atlas_bytes: 128 * 1024 * 1024,
            table_bytes: 32 * 1024 * 1024,
            max_texture_side: 16384,
        }
    }
}

fn atlas_layout(tile: u32, slots: usize, max_side: u32) -> Result<(u32, u32, usize), String> {
    if !tile.is_power_of_two() || !(4..=1024).contains(&tile) || slots == 0 || slots > 65536 {
        return Err("Invalid virtual atlas layout".into());
    }
    let max_columns = max_side / tile;
    let columns = ((slots as f64).sqrt().ceil() as u32).min(max_columns);
    if columns == 0 {
        return Err("Virtual atlas exceeds the device limit".into());
    }
    let rows = (slots as u32).div_ceil(columns);
    if rows > max_columns {
        return Err("Virtual atlas exceeds the device limit".into());
    }
    let bytes = (columns as usize)
        .checked_mul(rows as usize)
        .and_then(|n| n.checked_mul(tile as usize))
        .and_then(|n| n.checked_mul(tile as usize))
        .and_then(|n| n.checked_mul(4))
        .ok_or("Virtual atlas size overflow")?;
    Ok((columns, rows, bytes))
}

impl GlVirtualTextureConfig {
    /// Reduce the preferred slot count to fit the distinct atlas groups.
    /// Every registered texture needs one pinned root slot.
    pub fn fit_atlases(
        mut self,
        groups: impl IntoIterator<Item = (u32, TextureUsage)>,
        roots: usize,
    ) -> Result<Self, String> {
        let groups: BTreeSet<_> = groups.into_iter().collect();
        if self.slots == 0 || self.slots > 65536 || roots > 65536 {
            return Err("Virtual texture roots exceed the slot budget".into());
        }
        if groups.is_empty() {
            return Ok(self);
        }
        let mut bytes_per_slot = 0usize;
        let mut device_slots = 65536usize;
        for &(tile, _) in &groups {
            atlas_layout(tile, 1, self.max_texture_side)?;
            bytes_per_slot = bytes_per_slot
                .checked_add(
                    (tile as usize)
                        .checked_mul(tile as usize)
                        .and_then(|n| n.checked_mul(4))
                        .ok_or("Virtual atlas size overflow")?,
                )
                .ok_or("Virtual atlas size overflow")?;
            let side = (self.max_texture_side / tile) as usize;
            device_slots = device_slots.min(side.saturating_mul(side));
        }
        self.slots = self
            .slots
            .max(roots.saturating_add(1))
            .min(device_slots)
            .min(self.atlas_bytes / bytes_per_slot);
        while self.slots >= roots.max(1) {
            let bytes = groups.iter().try_fold(0usize, |sum, &(tile, _)| {
                let (_, _, bytes) = atlas_layout(tile, self.slots, self.max_texture_side)?;
                sum.checked_add(bytes)
                    .ok_or("Virtual atlas size overflow".to_string())
            });
            if bytes.is_ok_and(|bytes| bytes <= self.atlas_bytes) {
                return Ok(self);
            }
            self.slots -= 1;
        }
        Err("Virtual texture roots exceed the GPU atlas budget".into())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlVirtualTextureFrame {
    pub requested: usize,
    pub scheduled: usize,
    pub uploaded: usize,
    pub tables_uploaded: usize,
    /// RGBA payload submitted to the physical atlas and page tables.
    pub page_bytes: usize,
    pub table_bytes: usize,
    pub table_regions: usize,
    pub evicted: usize,
    /// Additional mip bias applied to fit combined visible texture demand.
    pub coarsened_textures: usize,
    pub max_mip_bias: u8,
    /// Render-thread preparation time, recorded only when profiling is enabled.
    pub prepare_cpu_ns: Option<u64>,
}

/// Estimated GPU payload, excluding driver overhead and CPU page buffers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlVirtualTextureMemory {
    pub atlas_bytes: usize,
    pub table_bytes: usize,
    pub slots: usize,
}

impl GlVirtualTextureMemory {
    pub fn total(self) -> usize {
        self.atlas_bytes.saturating_add(self.table_bytes)
    }
}

type AtlasKey = (u32, TextureUsage);

fn covered_by_dirty_ancestor(page: TexturePage, root: u8, dirty: &BTreeSet<TexturePage>) -> bool {
    (page.mip + 1..=root).any(|mip| {
        let shift = mip - page.mip;
        dirty.contains(&TexturePage {
            mip,
            x: page.x >> shift,
            y: page.y >> shift,
            ..page
        })
    })
}

/// CPU-side preparation that can run on an IO worker. No OpenGL context is used.
pub struct PreparedGlVirtualTextures {
    registry: SceneVirtualTextures,
    roots: Vec<VirtualPageUpload>,
    tables: Vec<crate::VirtualPageTable>,
    groups: BTreeMap<u64, AtlasKey>,
    layouts: BTreeMap<AtlasKey, u32>,
    config: GlVirtualTextureConfig,
    memory: GlVirtualTextureMemory,
}

/// Owns a shared physical slot space, grouped GPU atlases and per-texture tables.
/// All OpenGL operations and destruction require the original context on this thread.
pub struct GlSceneVirtualTextures {
    registry: SceneVirtualTextures,
    atlases: BTreeMap<AtlasKey, GlVirtualAtlas>,
    groups: BTreeMap<u64, AtlasKey>,
    dirty: BTreeSet<TexturePage>,
    planner: RequestPlanner,
    config: GlVirtualTextureConfig,
    memory: GlVirtualTextureMemory,
    profiling: bool,
}

impl PreparedGlVirtualTextures {
    pub fn new(
        snapshot: SceneVirtualTextureBindings,
        config: GlVirtualTextureConfig,
        mut load: impl FnMut(&str) -> Result<Arc<dyn VirtualTextureSource>, String>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Self, String> {
        if config.requests_per_frame == 0
            || config.requests_per_frame > 65536
            || config.uploads_per_frame == 0
        {
            return Err("Invalid virtual texture frame budgets".into());
        }
        let mut registry = SceneVirtualTextures::from_bindings(
            snapshot,
            config.slots,
            config.in_flight,
            |path| {
                if cancelled() {
                    return Err("Virtual texture preparation cancelled".into());
                }
                load(path)
            },
        )?;
        let mut groups = BTreeMap::new();
        let mut layouts = BTreeMap::new();
        let mut table_bytes = 0usize;
        let mut atlas_bytes = 0usize;
        for (id, info, usage) in registry.textures() {
            let key = (info.tile, usage);
            groups.insert(id, key);
            let width = info.width.div_ceil(info.tile);
            let height: u32 = (0..=info.root())
                .map(|m| info.height.div_ceil(info.tile << m))
                .sum();
            if width > config.max_texture_side || height > config.max_texture_side {
                return Err("Virtual page table exceeds the device limit".into());
            }
            let bytes = (width as usize)
                .checked_mul(height as usize)
                .and_then(|n| n.checked_mul(4))
                .ok_or("Virtual table size overflow")?;
            table_bytes = table_bytes
                .checked_add(bytes)
                .ok_or("Virtual table size overflow")?;
            if let std::collections::btree_map::Entry::Vacant(entry) = layouts.entry(key) {
                let (columns, _, bytes) =
                    atlas_layout(info.tile, config.slots, config.max_texture_side)?;
                atlas_bytes = atlas_bytes
                    .checked_add(bytes)
                    .ok_or("Virtual atlas size overflow")?;
                entry.insert(columns);
            }
        }
        if atlas_bytes > config.atlas_bytes || table_bytes > config.table_bytes {
            return Err("Virtual texture GPU budget exceeded".into());
        }
        let roots = registry.prime_roots_until(&mut cancelled)?;
        let mut tables = Vec::with_capacity(groups.len());
        for &id in groups.keys() {
            if cancelled() {
                return Err("Virtual texture preparation cancelled".into());
            }
            tables.push(registry.page_table_until(id, config.table_bytes / 4, &mut cancelled)?);
        }
        Ok(Self {
            registry,
            roots,
            tables,
            groups,
            layouts,
            config,
            memory: GlVirtualTextureMemory {
                atlas_bytes,
                table_bytes,
                slots: config.slots,
            },
        })
    }
}
impl GlSceneVirtualTextures {
    /// # Safety
    /// The API and context must remain valid on this thread through destruction.
    pub unsafe fn new(
        api: GlTextureApi,
        sub_image: GlTexSubImage2D,
        config: GlVirtualTextureConfig,
        scene: &Scene,
        load: impl FnMut(&str) -> Result<Arc<dyn VirtualTextureSource>, String>,
    ) -> Result<Self, String> {
        let prepared = PreparedGlVirtualTextures::new(
            SceneVirtualTextureBindings::from_scene(scene)?,
            config,
            load,
            || false,
        )?;
        unsafe { Self::from_prepared(api, sub_image, prepared) }
    }

    /// Install a CPU-prepared set on the current OpenGL context.
    /// # Safety
    /// The API and context must remain valid on this thread through destruction.
    pub unsafe fn from_prepared(
        api: GlTextureApi,
        sub_image: GlTexSubImage2D,
        prepared: PreparedGlVirtualTextures,
    ) -> Result<Self, String> {
        let mut install = GlVirtualTextureInstall::new(api, sub_image, prepared);
        unsafe {
            install.advance(usize::MAX, usize::MAX)?;
        }
        install.finish()
    }

    pub fn registry(&self) -> &SceneVirtualTextures {
        &self.registry
    }

    /// Reuse the existing atlas and page cache when all manifests are known.
    pub fn rebind_scene(&mut self, scene: &Scene) -> Result<bool, String> {
        self.registry.rebind_scene(scene)
    }

    pub fn revision(&self) -> u64 {
        self.registry.revision()
    }

    pub fn memory(&self) -> GlVirtualTextureMemory {
        self.memory
    }

    /// Enable timing for explicit profiling runs. Normal rendering avoids clock reads.
    pub fn set_profiling(&mut self, enabled: bool) {
        self.profiling = enabled;
    }

    fn install(&mut self, uploads: Vec<VirtualPageUpload>) -> Result<usize, String> {
        let count = uploads.len();
        let mut failure = None;
        for mut upload in uploads {
            let key = self.groups[&upload.page.texture];
            let slot = upload.install.slot;
            self.dirty.insert(upload.page);
            if let Some(old) = upload.install.evicted {
                let old_key = self.groups[&old.texture];
                self.dirty.insert(old);
                if old_key != key {
                    self.atlases
                        .get_mut(&old_key)
                        .expect("registered atlas")
                        .remove(slot);
                    upload.install.evicted = None;
                }
            }
            let atlas = self.atlases.get_mut(&key).expect("registered atlas");
            if let Err(error) = atlas.install(&upload) {
                atlas.remove(slot);
                self.registry.invalidate(upload.page);
                failure.get_or_insert(error);
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        Ok(count)
    }

    fn refresh_tables(&mut self, stats: &mut GlVirtualTextureFrame) -> Result<(), String> {
        let mut textures = BTreeSet::new();
        for &page in &self.dirty {
            let info = self
                .registry
                .info(page.texture)
                .ok_or("Unknown virtual texture")?;
            // The ancestor's regions already include this page. All entries
            // are resolved against the final registry state for this frame.
            if covered_by_dirty_ancestor(page, info.root(), &self.dirty) {
                continue;
            }
            let atlas = self
                .atlases
                .get_mut(&self.groups[&page.texture])
                .expect("registered atlas");
            for region in self.registry.page_table_regions(page)? {
                atlas.upload_table_region(&region, info)?;
                stats.table_regions += 1;
                stats.table_bytes = stats.table_bytes.saturating_add(region.pixels.len());
            }
            textures.insert(page.texture);
        }
        // Do not publish any partially updated table. On failure all dirty
        // regions are retained and recomputed from the current registry.
        for &id in &textures {
            self.atlases
                .get_mut(&self.groups[&id])
                .expect("registered atlas")
                .finish_table_regions(id);
        }
        self.dirty.clear();
        stats.tables_uploaded = textures.len();
        Ok(())
    }

    /// Request visible pages, poll background reads and upload within frame budgets.
    pub fn prepare_frame(
        &mut self,
        scene: &Scene,
        geometry: &Scene,
        batches: &[crate::RenderBatch],
        matrix: [f32; 16],
        viewport: [u32; 2],
    ) -> Result<GlVirtualTextureFrame, String> {
        let start = self.profiling.then(std::time::Instant::now);
        if !self.registry.matches_scene(scene) {
            return Err("Rebuild virtual textures after changing scene bindings".into());
        }
        self.registry.begin_frame();
        let requests = self.planner.plan(
            &self.registry,
            RequestView {
                scene,
                geometry,
                batches,
                matrix,
                viewport,
            },
            self.config.requests_per_frame,
            self.config.slots,
        )?;
        let mut stats = GlVirtualTextureFrame {
            requested: requests.len(),
            ..Default::default()
        };
        (stats.coarsened_textures, stats.max_mip_bias) = self.planner.quality_pressure();
        for (page, priority) in requests {
            self.registry.request(page, priority);
        }
        stats.scheduled = self.registry.schedule(self.config.in_flight)?;
        let uploads = self.registry.poll(self.config.uploads_per_frame);
        for upload in &uploads {
            stats.page_bytes = stats.page_bytes.saturating_add(upload.image.pixels().len());
            stats.evicted += usize::from(upload.install.evicted.is_some());
        }
        stats.uploaded = self.install(uploads)?;
        self.refresh_tables(&mut stats)?;
        stats.prepare_cpu_ns =
            start.map(|start| start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64);
        Ok(stats)
    }

    /// Bind a current table and its physical atlas for one material channel.
    pub fn bind(&self, texture: u64, channel: VirtualMaterialMap) -> Result<u32, String> {
        let key = self.groups.get(&texture).ok_or("Unknown virtual texture")?;
        let atlas = self.atlases.get(key).ok_or("Missing virtual atlas")?;
        atlas.bind_map(texture, channel)?;
        Ok(atlas.columns())
    }

    pub fn errors(&self) -> &BTreeMap<TexturePage, String> {
        self.registry.errors()
    }

    /// Bind a scene material channel using the caller's texture unit layout.
    pub fn bind_material_at(
        &self,
        mesh: u64,
        slot: u32,
        channel: VirtualMaterialMap,
        atlas_unit: u32,
        table_unit: u32,
    ) -> Result<Option<(crate::VirtualTextureInfo, u32)>, String> {
        let Some(id) = self.registry.texture(mesh, slot, channel) else {
            return Ok(None);
        };
        let key = self.groups.get(&id).ok_or("Unknown virtual texture")?;
        let atlas = self.atlases.get(key).ok_or("Missing virtual atlas")?;
        atlas.bind_map_at(id, channel, atlas_unit, table_unit)?;
        Ok(Some((
            self.registry
                .info(id)
                .ok_or("Missing virtual texture metadata")?,
            atlas.columns(),
        )))
    }

    /// Retry a failed page while preserving its resident fallback.
    pub fn retry(&mut self, page: TexturePage) -> bool {
        self.registry.retry(page)
    }
}

/// Incremental render-thread installation of CPU-prepared virtual textures.
pub struct GlVirtualTextureInstall {
    api: GlTextureApi,
    sub_image: GlTexSubImage2D,
    result: GlSceneVirtualTextures,
    layouts: VecDeque<(AtlasKey, u32)>,
    roots: VecDeque<VirtualPageUpload>,
    tables: VecDeque<crate::VirtualPageTable>,
    failed: bool,
}

impl GlVirtualTextureInstall {
    /// The context must remain valid after the first advance through destruction.
    pub fn new(
        api: GlTextureApi,
        sub_image: GlTexSubImage2D,
        prepared: PreparedGlVirtualTextures,
    ) -> Self {
        let PreparedGlVirtualTextures {
            registry,
            roots,
            tables,
            groups,
            layouts,
            config,
            memory,
        } = prepared;
        Self {
            api,
            sub_image,
            layouts: layouts.into_iter().collect(),
            roots: roots.into(),
            tables: tables.into(),
            failed: false,
            result: GlSceneVirtualTextures {
                registry,
                atlases: BTreeMap::new(),
                groups,
                dirty: BTreeSet::new(),
                planner: RequestPlanner::default(),
                config,
                memory,
                profiling: false,
            },
        }
    }

    /// # Safety
    /// The original GL context must be current. One operation may exceed the
    /// byte budget to ensure a large atlas or table can make progress.
    pub unsafe fn advance(&mut self, max_ops: usize, max_bytes: usize) -> Result<bool, String> {
        if self.failed {
            return Err("Virtual texture installation failed".into());
        }
        let result = unsafe { self.advance_inner(max_ops, max_bytes) };
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    unsafe fn advance_inner(&mut self, max_ops: usize, max_bytes: usize) -> Result<bool, String> {
        if max_ops == 0 || max_bytes == 0 {
            return Err("Invalid virtual installation budget".into());
        }
        let mut ops = 0usize;
        let mut bytes = 0usize;
        loop {
            let next = if let Some(&((tile, _), _)) = self.layouts.front() {
                atlas_layout(
                    tile,
                    self.result.config.slots,
                    self.result.config.max_texture_side,
                )?
                .2
            } else if let Some(root) = self.roots.front() {
                root.image.pixels().len()
            } else if let Some(table) = self.tables.front() {
                table.pixels.len()
            } else {
                self.result.dirty.clear();
                return Ok(true);
            };
            if ops == max_ops || (ops > 0 && bytes.saturating_add(next) > max_bytes) {
                return Ok(false);
            }
            if let Some(((tile, usage), columns)) = self.layouts.pop_front() {
                let atlas = unsafe {
                    GlVirtualAtlas::new(
                        self.api,
                        self.sub_image,
                        tile,
                        self.result.config.slots,
                        columns,
                        self.result.config.max_texture_side,
                        usage,
                    )?
                };
                self.result.atlases.insert((tile, usage), atlas);
            } else if let Some(root) = self.roots.pop_front() {
                self.result.install(vec![root])?;
            } else if let Some(table) = self.tables.pop_front() {
                self.result
                    .atlases
                    .get_mut(&self.result.groups[&table.texture])
                    .expect("registered atlas")
                    .upload_prepared_table(&table)?;
            }
            ops += 1;
            bytes = bytes.saturating_add(next);
        }
    }

    pub fn finish(self) -> Result<GlSceneVirtualTextures, String> {
        if self.failed
            || !self.layouts.is_empty()
            || !self.roots.is_empty()
            || !self.tables.is_empty()
        {
            return Err("Virtual texture installation is incomplete or failed".into());
        }
        Ok(self.result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[test]
    fn dirty_ancestor_covers_only_its_own_subtree() {
        let parent = TexturePage {
            texture: 1,
            mip: 2,
            x: 1,
            y: 0,
        };
        let dirty = BTreeSet::from([parent]);
        let child = TexturePage {
            texture: 1,
            mip: 0,
            x: 5,
            y: 2,
        };
        assert!(covered_by_dirty_ancestor(child, 3, &dirty));
        assert!(!covered_by_dirty_ancestor(
            TexturePage { x: 3, ..child },
            3,
            &dirty
        ));
        assert!(!covered_by_dirty_ancestor(
            TexturePage {
                texture: 2,
                ..child
            },
            3,
            &dirty
        ));
        assert!(!covered_by_dirty_ancestor(parent, 3, &dirty));
    }

    struct RootSource {
        reads: Arc<AtomicUsize>,
        cancelled: Arc<AtomicBool>,
        cancel_after_read: bool,
    }

    impl VirtualTextureSource for RootSource {
        fn dimensions(&self) -> (u32, u32, u32) {
            (64, 64, 32)
        }
        fn usage(&self) -> TextureUsage {
            TextureUsage::Color
        }
        fn read_page(&self, _: u8, _: u32, _: u32) -> Result<gana_core::Texture, String> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            if self.cancel_after_read {
                self.cancelled.store(true, Ordering::SeqCst);
            }
            gana_core::Texture::new(32, 32, [42, 80, 120, 255].repeat(32 * 32))
        }
    }

    fn two_virtual_bindings() -> SceneVirtualTextureBindings {
        use gana_core::{Material, MaterialTextureChannel, Mesh, MeshAsset, VirtualTextureBinding};
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Material::default()], vec![0])
            .unwrap();
        let mut scene = Scene::default();
        let id = scene
            .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        for (channel, path) in [
            (MaterialTextureChannel::BaseColor, "base/pages.gvt"),
            (MaterialTextureChannel::Emissive, "emission/pages.gvt"),
        ] {
            scene
                .set_virtual_texture_binding(VirtualTextureBinding {
                    mesh: id,
                    material: 0,
                    channel,
                    manifest: path.into(),
                })
                .unwrap();
        }
        SceneVirtualTextureBindings::from_scene(&scene).unwrap()
    }

    #[test]
    fn cpu_preparation_primes_roots_and_builds_tables_without_gl() {
        let reads = Arc::new(AtomicUsize::new(0));
        let cancelled = Arc::new(AtomicBool::new(false));
        let source = Arc::new(RootSource {
            reads: Arc::clone(&reads),
            cancelled,
            cancel_after_read: false,
        });
        let prepared = PreparedGlVirtualTextures::new(
            two_virtual_bindings(),
            Default::default(),
            |_| Ok(source.clone()),
            || false,
        )
        .unwrap();
        assert_eq!(reads.load(Ordering::SeqCst), 2);
        assert_eq!(prepared.roots.len(), 2);
        assert_eq!(prepared.tables.len(), 2);
        for table in prepared.tables {
            assert!(table.address(0, 0, 0).is_some());
        }
    }

    #[test]
    fn cpu_preparation_cancels_between_root_reads() {
        let reads = Arc::new(AtomicUsize::new(0));
        let cancelled = Arc::new(AtomicBool::new(false));
        let source = Arc::new(RootSource {
            reads: Arc::clone(&reads),
            cancelled: Arc::clone(&cancelled),
            cancel_after_read: true,
        });
        let result = PreparedGlVirtualTextures::new(
            two_virtual_bindings(),
            Default::default(),
            |_| Ok(source.clone()),
            || cancelled.load(Ordering::SeqCst),
        );
        assert!(result.is_err());
        assert_eq!(reads.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn atlas_budget_accounts_for_group_layout_and_pinned_roots() {
        let config = GlVirtualTextureConfig {
            atlas_bytes: 16 * 1024 * 1024,
            ..Default::default()
        };
        let groups = [(1024, TextureUsage::Color), (1024, TextureUsage::Data)];
        let fitted = config.fit_atlases(groups, 2).unwrap();
        assert_eq!(fitted.slots, 2);
        assert!(config.fit_atlases(groups, 3).is_err());
        assert!(config
            .fit_atlases([(1024, TextureUsage::Color)], 65)
            .is_err());
        assert!(
            config
                .fit_atlases([(32, TextureUsage::Color)], 65)
                .unwrap()
                .slots
                > 65
        );
        assert!(atlas_layout(256, 64, 1024).is_err());
    }
}
