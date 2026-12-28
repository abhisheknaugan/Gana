//! Bounded scene residency and OpenGL atlas ownership for virtual materials.
use crate::virtual_texture_projection::{RequestPlanner, RequestView};
use crate::{
    GlTexSubImage2D, GlTextureApi, GlVirtualAtlas, SceneVirtualTextures, TexturePage,
    VirtualMaterialMap, VirtualPageUpload,
};
use gana_core::{Scene, TextureUsage, VirtualTextureSource};
use std::{
    collections::{BTreeMap, BTreeSet},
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

/// Owns a shared physical slot space, grouped GPU atlases and per-texture tables.
/// All OpenGL operations and destruction require the original context on this thread.
pub struct GlSceneVirtualTextures {
    registry: SceneVirtualTextures,
    atlases: BTreeMap<AtlasKey, GlVirtualAtlas>,
    groups: BTreeMap<u64, AtlasKey>,
    dirty: BTreeSet<u64>,
    planner: RequestPlanner,
    config: GlVirtualTextureConfig,
    memory: GlVirtualTextureMemory,
}

impl GlSceneVirtualTextures {
    /// # Safety
    /// The API and current context must remain valid until this object is dropped.
    /// Pixel unpack state must be default.
    pub unsafe fn new(
        api: GlTextureApi,
        sub_image: GlTexSubImage2D,
        config: GlVirtualTextureConfig,
        scene: &Scene,
        load: impl FnMut(&str) -> Result<Arc<dyn VirtualTextureSource>, String>,
    ) -> Result<Self, String> {
        if config.requests_per_frame == 0
            || config.requests_per_frame > 65536
            || config.uploads_per_frame == 0
        {
            return Err("Invalid virtual texture frame budgets".into());
        }
        let mut registry = SceneVirtualTextures::new(scene, config.slots, config.in_flight, load)?;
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
        let mut atlases = BTreeMap::new();
        for ((tile, usage), columns) in layouts {
            let atlas = unsafe {
                GlVirtualAtlas::new(
                    api,
                    sub_image,
                    tile,
                    config.slots,
                    columns,
                    config.max_texture_side,
                    usage,
                )?
            };
            atlases.insert((tile, usage), atlas);
        }
        let roots = registry.prime_roots()?;
        let mut result = Self {
            registry,
            atlases,
            groups,
            dirty: BTreeSet::new(),
            planner: RequestPlanner::default(),
            config,
            memory: GlVirtualTextureMemory {
                atlas_bytes,
                table_bytes,
                slots: config.slots,
            },
        };
        result.install(roots)?;
        result.refresh_tables()?;
        Ok(result)
    }

    pub fn registry(&self) -> &SceneVirtualTextures {
        &self.registry
    }

    pub fn revision(&self) -> u64 {
        self.registry.revision()
    }

    pub fn memory(&self) -> GlVirtualTextureMemory {
        self.memory
    }

    fn install(&mut self, uploads: Vec<VirtualPageUpload>) -> Result<usize, String> {
        let count = uploads.len();
        let mut failure = None;
        for mut upload in uploads {
            let key = self.groups[&upload.page.texture];
            let slot = upload.install.slot;
            if let Some(old) = upload.install.evicted {
                let old_key = self.groups[&old.texture];
                self.dirty.insert(old.texture);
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
            } else {
                self.dirty.insert(upload.page.texture);
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        Ok(count)
    }

    fn refresh_tables(&mut self) -> Result<usize, String> {
        let mut count = 0;
        for id in self.dirty.clone() {
            let table = self.registry.page_table(id, self.config.table_bytes / 4)?;
            self.atlases
                .get_mut(&self.groups[&id])
                .expect("registered atlas")
                .set_table(&table)?;
            self.dirty.remove(&id);
            count += 1;
        }
        Ok(count)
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
        for (page, priority) in requests {
            self.registry.request(page, priority);
        }
        stats.scheduled = self.registry.schedule(self.config.in_flight)?;
        let uploads = self.registry.poll(self.config.uploads_per_frame);
        stats.uploaded = self.install(uploads)?;
        stats.tables_uploaded = self.refresh_tables()?;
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

#[cfg(test)]
mod tests {
    use super::*;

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
