//! CPU residency management for tiled textures. GPU page uploads are caller owned.
use gana_core::{Texture, TextureUsage, VirtualTextureSource};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[path = "virtual_texture_async.rs"]
mod async_stream;
pub use async_stream::AsyncVirtualTextureStreamer;
pub use gana_core::MaterialTextureChannel as VirtualMaterialMap;

#[path = "scene_virtual_textures.rs"]
mod scene_bindings;
pub use scene_bindings::{SceneVirtualTextureBindings, SceneVirtualTextures};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TexturePage {
    pub texture: u64,
    pub mip: u8,
    pub x: u32,
    pub y: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct VirtualTextureInfo {
    pub width: u32,
    pub height: u32,
    pub tile: u32,
}

impl VirtualTextureInfo {
    pub(crate) fn valid(self) -> bool {
        self.width > 0
            && self.height > 0
            && self.width <= 1 << 20
            && self.height <= 1 << 20
            && self.tile.is_power_of_two()
            && (4..=1024).contains(&self.tile)
    }

    pub(crate) fn root(self) -> u8 {
        let tiles = self.width.max(self.height).div_ceil(self.tile);
        (u32::BITS - (tiles - 1).leading_zeros()) as u8
    }

    fn contains(self, p: TexturePage) -> bool {
        if p.mip > self.root() {
            return false;
        }
        let size = u64::from(self.tile) << p.mip;
        u64::from(p.x) < u64::from(self.width).div_ceil(size)
            && u64::from(p.y) < u64::from(self.height).div_ceil(size)
    }
}

/// RGBA8 page-table texels store a 16-bit physical slot, resident mip and validity.
/// Mip grids are stacked vertically in ascending mip order.
pub struct VirtualPageTable {
    pub texture: u64,
    pub info: VirtualTextureInfo,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// A tightly packed rectangle in a virtual page table.
pub(crate) struct VirtualPageTableRegion {
    pub texture: u64,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Recompute the entries whose nearest resident ancestor can change when a
/// page is installed or evicted. Other entries remain valid on the GPU.
pub(crate) fn page_table_regions(
    info: VirtualTextureInfo,
    page: TexturePage,
    mut resolve: impl FnMut(TexturePage) -> Option<(TexturePage, usize)>,
) -> Result<Vec<VirtualPageTableRegion>, String> {
    if !info.valid() || !info.contains(page) {
        return Err("Invalid virtual page table region".into());
    }
    let mut regions = Vec::with_capacity(usize::from(page.mip) + 1);
    let mut row = 0;
    for mip in 0..=page.mip {
        let shift = page.mip - mip;
        let x = page.x << shift;
        let y = page.y << shift;
        let width = (1u32 << shift).min(info.width.div_ceil(info.tile << mip) - x);
        let height = (1u32 << shift).min(info.height.div_ceil(info.tile << mip) - y);
        let len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or("Page table region size overflow")?;
        let mut pixels = vec![0; len];
        for dy in 0..height {
            for dx in 0..width {
                if let Some((resident, slot)) = resolve(TexturePage {
                    texture: page.texture,
                    mip,
                    x: x + dx,
                    y: y + dy,
                }) {
                    let slot = u16::try_from(slot)
                        .map_err(|_| "Virtual slot overflow")?
                        .to_le_bytes();
                    let index = (dy as usize * width as usize + dx as usize) * 4;
                    pixels[index..index + 4].copy_from_slice(&[
                        slot[0],
                        slot[1],
                        resident.mip,
                        255,
                    ]);
                }
            }
        }
        regions.push(VirtualPageTableRegion {
            texture: page.texture,
            x,
            y: row + y,
            width,
            height,
            pixels,
        });
        row += info.height.div_ceil(info.tile << mip);
    }
    Ok(regions)
}

impl VirtualPageTable {
    /// Resolve a virtual texel to a physical slot and its local texel coordinates.
    /// Coordinates are wrapped at the requested mip, matching the material shader.
    pub fn address(&self, mip: u8, x: i32, y: i32) -> Option<(usize, u32, u32)> {
        if mip > self.info.root() {
            return None;
        }
        let scale = 1u32 << mip;
        let w = self.info.width.div_ceil(scale);
        let h = self.info.height.div_ceil(scale);
        let x = x.rem_euclid(w as i32) as u32;
        let y = y.rem_euclid(h as i32) as u32;
        let row: u32 = (0..mip)
            .map(|m| self.info.height.div_ceil(self.info.tile << m))
            .sum();
        let index = ((row + y / self.info.tile) as usize * self.width as usize
            + (x / self.info.tile) as usize)
            * 4;
        let p = self.pixels.get(index..index + 4)?;
        if p[3] == 0 || p[2] < mip {
            return None;
        }
        let shift = p[2] - mip;
        Some((
            usize::from(u16::from_le_bytes([p[0], p[1]])),
            (x >> shift) % self.info.tile,
            (y >> shift) % self.info.tile,
        ))
    }
}

#[derive(Clone, Copy, Debug)]
struct Resident {
    slot: usize,
    used: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageInstall {
    pub slot: usize,
    pub evicted: Option<TexturePage>,
}

pub struct VirtualTextureCache {
    textures: BTreeMap<u64, VirtualTextureInfo>,
    resident: BTreeMap<TexturePage, Resident>,
    requested: BTreeSet<TexturePage>,
    priorities: BTreeMap<TexturePage, f32>,
    free: BTreeSet<usize>,
    frame: u64,
    revision: u64,
}

impl VirtualTextureCache {
    pub fn new(slots: usize) -> Option<Self> {
        if slots == 0 || slots > 65536 {
            return None;
        }
        Some(Self {
            textures: BTreeMap::new(),
            resident: BTreeMap::new(),
            requested: BTreeSet::new(),
            priorities: BTreeMap::new(),
            free: (0..slots).collect(),
            frame: 0,
            revision: 0,
        })
    }

    pub fn register(&mut self, id: u64, info: VirtualTextureInfo) -> bool {
        if id == 0
            || !info.valid()
            || self.textures.contains_key(&id)
            || self.textures.len() >= self.free.len() + self.resident.len()
        {
            return false;
        }
        self.textures.insert(id, info);
        self.revision = self.revision.wrapping_add(1);
        self.requested.insert(TexturePage {
            texture: id,
            mip: info.root(),
            x: 0,
            y: 0,
        });
        true
    }

    /// Returned slots can be reclaimed by the GPU page table owner.
    pub fn unregister(&mut self, id: u64) -> Vec<usize> {
        if self.textures.remove(&id).is_some() {
            self.revision = self.revision.wrapping_add(1);
        }
        self.requested.retain(|p| p.texture != id);
        self.priorities.retain(|p, _| p.texture != id);
        let pages: Vec<_> = self
            .resident
            .keys()
            .filter(|p| p.texture == id)
            .copied()
            .collect();
        let mut slots = Vec::new();
        for page in pages {
            let slot = self.resident.remove(&page).unwrap().slot;
            self.free.insert(slot);
            slots.push(slot);
        }
        slots
    }

    pub fn begin_frame(&mut self) {
        self.frame = self.frame.saturating_add(1);
    }

    // Protect resident pages and ancestors in the visible working set even
    // when the per-frame upload request limit excludes their leaf pages.
    fn touch_resident(&mut self, mut page: TexturePage) {
        let Some(info) = self.textures.get(&page.texture).copied() else {
            return;
        };
        if !info.contains(page) {
            return;
        }
        loop {
            if let Some(resident) = self.resident.get_mut(&page) {
                resident.used = self.frame;
            }
            if page.mip == info.root() {
                break;
            }
            page = TexturePage {
                mip: page.mip + 1,
                x: page.x / 2,
                y: page.y / 2,
                ..page
            };
        }
    }

    /// Changes when page-table mappings change. Requests alone leave it stable.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Request a page and its ancestors. Existing ancestors provide a fallback.
    pub fn request(&mut self, page: TexturePage) -> bool {
        self.request_with_priority(page, 0.)
    }

    /// Prioritize a page and its ancestors, for example by projected screen coverage.
    pub fn request_with_priority(&mut self, mut page: TexturePage, priority: f32) -> bool {
        if !priority.is_finite() || priority < 0. {
            return false;
        }
        let Some(info) = self.textures.get(&page.texture).copied() else {
            return false;
        };
        if !info.contains(page) {
            return false;
        }
        loop {
            if let Some(r) = self.resident.get_mut(&page) {
                r.used = self.frame;
            } else if self.requested.len() < 65536 {
                self.requested.insert(page);
                self.priorities
                    .entry(page)
                    .and_modify(|p| *p = p.max(priority))
                    .or_insert(priority);
            }
            if page.mip == info.root() {
                break;
            }
            page = TexturePage {
                mip: page.mip + 1,
                x: page.x / 2,
                y: page.y / 2,
                ..page
            };
        }
        true
    }

    /// Returns the nearest resident ancestor and its physical slot.
    pub fn resolve(&self, mut page: TexturePage) -> Option<(TexturePage, usize)> {
        let info = *self.textures.get(&page.texture)?;
        if !info.contains(page) {
            return None;
        }
        loop {
            if let Some(r) = self.resident.get(&page) {
                return Some((page, r.slot));
            }
            if page.mip == info.root() {
                return None;
            }
            page = TexturePage {
                mip: page.mip + 1,
                x: page.x / 2,
                y: page.y / 2,
                ..page
            };
        }
    }

    /// Build a bounded shader page table from the current resident ancestors.
    /// Missing roots produce invalid entries. The caller supplies a GPU texel limit.
    pub fn page_table(&self, id: u64, max_texels: usize) -> Result<VirtualPageTable, String> {
        self.page_table_until(id, max_texels, || false)
    }

    pub(super) fn page_table_until(
        &self,
        id: u64,
        max_texels: usize,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<VirtualPageTable, String> {
        let info = *self.textures.get(&id).ok_or("Unknown virtual texture")?;
        let width = info.width.div_ceil(info.tile);
        let height: u32 = (0..=info.root())
            .map(|m| info.height.div_ceil(info.tile << m))
            .sum();
        let texels = (width as usize)
            .checked_mul(height as usize)
            .filter(|n| *n <= max_texels)
            .ok_or("Virtual page table exceeds the texel budget")?;
        let mut pixels = vec![0; texels.checked_mul(4).ok_or("Page table size overflow")?];
        let mut row = 0;
        for mip in 0..=info.root() {
            let cols = info.width.div_ceil(info.tile << mip);
            let rows = info.height.div_ceil(info.tile << mip);
            for y in 0..rows {
                if cancelled() {
                    return Err("Virtual texture preparation cancelled".into());
                }
                for x in 0..cols {
                    if let Some((resident, slot)) = self.resolve(TexturePage {
                        texture: id,
                        mip,
                        x,
                        y,
                    }) {
                        let slot = u16::try_from(slot)
                            .map_err(|_| "Virtual slot overflow")?
                            .to_le_bytes();
                        let index = ((row + y) as usize * width as usize + x as usize) * 4;
                        pixels[index..index + 4].copy_from_slice(&[
                            slot[0],
                            slot[1],
                            resident.mip,
                            255,
                        ]);
                    }
                }
            }
            row += rows;
        }
        Ok(VirtualPageTable {
            texture: id,
            info,
            width,
            height,
            pixels,
        })
    }

    /// Coarse pages are listed first. Limit bounds upload work per frame.
    pub fn pending(&self, limit: usize) -> Vec<TexturePage> {
        let mut pages: Vec<_> = self.requested.iter().copied().collect();
        pages.sort_by_key(|p| (std::cmp::Reverse(p.mip), *p));
        pages.truncate(limit);
        pages
    }

    /// Highest priority first, with ancestors first when priorities match.
    pub fn pending_prioritized(&self, limit: usize) -> Vec<TexturePage> {
        let mut pages: Vec<_> = self.requested.iter().copied().collect();
        pages.sort_by(|a, b| {
            self.priorities
                .get(b)
                .copied()
                .unwrap_or(0.)
                .total_cmp(&self.priorities.get(a).copied().unwrap_or(0.))
                .then(b.mip.cmp(&a.mip))
                .then(a.cmp(b))
        });
        pages.truncate(limit);
        pages
    }

    /// Call when a physical upload can be installed. Roots are never evicted.
    pub fn install(&mut self, page: TexturePage) -> Option<PageInstall> {
        if !self.requested.contains(&page) || !self.textures.get(&page.texture)?.contains(page) {
            return None;
        }
        let (slot, evicted) = if let Some(slot) = self.free.pop_first() {
            (slot, None)
        } else {
            let (&old, resident) = self
                .resident
                .iter()
                .filter(|(p, _)| {
                    p.mip != self.textures[&p.texture].root() && self.resident[p].used < self.frame
                })
                .min_by_key(|(p, r)| (r.used, **p))?;
            let slot = resident.slot;
            self.resident.remove(&old);
            (slot, Some(old))
        };
        self.requested.remove(&page);
        self.priorities.remove(&page);
        self.resident.insert(
            page,
            Resident {
                slot,
                used: self.frame,
            },
        );
        self.revision = self.revision.wrapping_add(1);
        Some(PageInstall { slot, evicted })
    }

    fn can_install(&self) -> bool {
        !self.free.is_empty()
            || self.resident.iter().any(|(page, resident)| {
                page.mip != self.textures[&page.texture].root() && resident.used < self.frame
            })
    }

    /// Remove a failed GPU upload and request the page again.
    pub fn invalidate(&mut self, page: TexturePage) -> Option<usize> {
        let resident = self.resident.remove(&page)?;
        self.revision = self.revision.wrapping_add(1);
        self.free.insert(resident.slot);
        self.requested.insert(page);
        Some(resident.slot)
    }
}

/// A checked page ready for the caller's physical page upload. The caller must
/// upload it before drawing, or invalidate it if the GPU operation fails.
pub struct VirtualPageUpload {
    pub page: TexturePage,
    pub install: PageInstall,
    pub usage: TextureUsage,
    pub image: Texture,
}

fn read_checked_page(
    source: &dyn VirtualTextureSource,
    page: TexturePage,
    tile: u32,
) -> Result<Texture, String> {
    let image = source.read_page(page.mip, page.x, page.y)?;
    if image.width() != tile || image.height() != tile {
        return Err("Invalid virtual texture page dimensions".into());
    }
    Ok(image)
}

/// Connect file-backed page sources to the existing virtual residency cache.
pub struct VirtualTextureStreamer {
    cache: VirtualTextureCache,
    sources: BTreeMap<u64, Arc<dyn VirtualTextureSource>>,
    errors: BTreeMap<TexturePage, String>,
}

impl VirtualTextureStreamer {
    pub fn new(slots: usize) -> Option<Self> {
        Some(Self {
            cache: VirtualTextureCache::new(slots)?,
            sources: BTreeMap::new(),
            errors: BTreeMap::new(),
        })
    }

    pub fn register(&mut self, id: u64, source: Arc<dyn VirtualTextureSource>) -> bool {
        let (width, height, tile) = source.dimensions();
        if tile > gana_core::MAX_TEXTURE_SIDE
            || !self.cache.register(
                id,
                VirtualTextureInfo {
                    width,
                    height,
                    tile,
                },
            )
        {
            return false;
        }
        self.sources.insert(id, source);
        true
    }

    pub fn begin_frame(&mut self) {
        self.cache.begin_frame();
    }

    pub fn request(&mut self, page: TexturePage, priority: f32) -> bool {
        self.cache.request_with_priority(page, priority)
    }

    pub fn resolve(&self, page: TexturePage) -> Option<(TexturePage, usize)> {
        self.cache.resolve(page)
    }

    pub fn page_table(&self, id: u64, max_texels: usize) -> Result<VirtualPageTable, String> {
        self.cache.page_table(id, max_texels)
    }

    pub(super) fn page_table_until(
        &self,
        id: u64,
        max_texels: usize,
        cancelled: impl FnMut() -> bool,
    ) -> Result<VirtualPageTable, String> {
        self.cache.page_table_until(id, max_texels, cancelled)
    }

    pub fn revision(&self) -> u64 {
        self.cache.revision()
    }

    /// Read at most `limit` pages. Failed reads do not evict resident pages.
    pub fn update(&mut self, limit: usize) -> Vec<VirtualPageUpload> {
        self.update_until(limit, || false)
    }

    pub(super) fn update_until(
        &mut self,
        limit: usize,
        mut cancelled: impl FnMut() -> bool,
    ) -> Vec<VirtualPageUpload> {
        let mut uploads = Vec::new();
        let mut attempts = 0;
        for page in self.cache.pending_prioritized(usize::MAX) {
            if cancelled() || attempts == limit || !self.cache.can_install() {
                break;
            }
            if self.errors.contains_key(&page) {
                continue;
            }
            attempts += 1;
            let source = &self.sources[&page.texture];
            let tile = source.dimensions().2;
            let image = read_checked_page(source.as_ref(), page, tile);
            match image {
                Ok(image) => {
                    if let Some(install) = self.cache.install(page) {
                        uploads.push(VirtualPageUpload {
                            page,
                            install,
                            usage: source.usage(),
                            image,
                        });
                    }
                }
                Err(error) => {
                    self.errors.insert(page, error);
                }
            }
        }
        uploads
    }

    pub fn errors(&self) -> &BTreeMap<TexturePage, String> {
        &self.errors
    }

    pub fn retry(&mut self, page: TexturePage) -> bool {
        self.errors.remove(&page).is_some()
    }

    pub fn invalidate(&mut self, page: TexturePage) -> Option<usize> {
        self.cache.invalidate(page)
    }

    pub fn unregister(&mut self, id: u64) -> Vec<usize> {
        self.sources.remove(&id);
        self.errors.retain(|page, _| page.texture != id);
        self.cache.unregister(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply_regions(cache: &VirtualTextureCache, table: &mut VirtualPageTable, page: TexturePage) {
        for region in page_table_regions(table.info, page, |p| cache.resolve(p)).unwrap() {
            assert_eq!(region.texture, table.texture);
            for row in 0..region.height as usize {
                let dst =
                    ((region.y as usize + row) * table.width as usize + region.x as usize) * 4;
                let src = row * region.width as usize * 4;
                let len = region.width as usize * 4;
                table.pixels[dst..dst + len].copy_from_slice(&region.pixels[src..src + len]);
            }
        }
    }

    #[test]
    fn incremental_regions_match_full_tables_through_evictions_and_failures() {
        let mut cache = VirtualTextureCache::new(6).unwrap();
        let info = VirtualTextureInfo {
            width: 129,
            height: 83,
            tile: 16,
        };
        assert!(cache.register(1, info));
        assert!(cache.register(2, info));
        for texture in 1..=2 {
            cache
                .install(TexturePage {
                    texture,
                    mip: info.root(),
                    x: 0,
                    y: 0,
                })
                .unwrap();
        }
        let mut tables = [
            cache.page_table(1, 1024).unwrap(),
            cache.page_table(2, 1024).unwrap(),
        ];
        for step in 0..120u32 {
            cache.begin_frame();
            let page = TexturePage {
                texture: u64::from(step % 2 + 1),
                mip: (step % 3) as u8,
                x: (step * 7) % info.width.div_ceil(info.tile << (step % 3)),
                y: (step * 11) % info.height.div_ceil(info.tile << (step % 3)),
            };
            cache.request(page);
            if let Some(install) = cache.install(page) {
                if let Some(old) = install.evicted {
                    apply_regions(&cache, &mut tables[(old.texture - 1) as usize], old);
                }
                apply_regions(&cache, &mut tables[(page.texture - 1) as usize], page);
                if step % 7 == 0 {
                    cache.invalidate(page).unwrap();
                    apply_regions(&cache, &mut tables[(page.texture - 1) as usize], page);
                }
            }
            for table in &tables {
                assert_eq!(
                    table.pixels,
                    cache.page_table(table.texture, 1024).unwrap().pixels,
                    "step {step}"
                );
            }
        }
        assert!(page_table_regions(
            info,
            TexturePage {
                texture: 1,
                mip: 0,
                x: 99,
                y: 0
            },
            |_| None
        )
        .is_err());
    }

    #[test]
    #[ignore = "release benchmark for virtual page table updates"]
    fn virtual_page_table_region_benchmark() {
        let info = VirtualTextureInfo {
            width: 4096,
            height: 4096,
            tile: 32,
        };
        let mut cache = VirtualTextureCache::new(1024).unwrap();
        assert!(cache.register(1, info));
        cache
            .install(TexturePage {
                texture: 1,
                mip: info.root(),
                x: 0,
                y: 0,
            })
            .unwrap();
        for i in 0..512 {
            let page = TexturePage {
                texture: 1,
                mip: 0,
                x: i % 128,
                y: i / 128,
            };
            cache.request(page);
            cache.install(page).unwrap();
        }
        let page = TexturePage {
            texture: 1,
            mip: 0,
            x: 12,
            y: 20,
        };
        let start = std::time::Instant::now();
        for _ in 0..20 {
            std::hint::black_box(cache.page_table(1, 65536).unwrap());
        }
        let full = start.elapsed() / 20;
        let start = std::time::Instant::now();
        for _ in 0..2000 {
            std::hint::black_box(page_table_regions(info, page, |p| cache.resolve(p)).unwrap());
        }
        let region = start.elapsed() / 2000;
        let coarse = TexturePage {
            mip: 6,
            x: 0,
            y: 0,
            ..page
        };
        let start = std::time::Instant::now();
        for _ in 0..20 {
            std::hint::black_box(page_table_regions(info, coarse, |p| cache.resolve(p)).unwrap());
        }
        let coarse_time = start.elapsed() / 20;
        eprintln!(
            "4096 square, 512 resident fine pages, CPU only: full {full:?}, fine region {region:?}, mip 6 regions {coarse_time:?}"
        );
    }

    #[test]
    fn page_table_generation_can_cancel_between_rows() {
        let mut cache = VirtualTextureCache::new(4).unwrap();
        assert!(cache.register(
            1,
            VirtualTextureInfo {
                width: 256,
                height: 256,
                tile: 32
            }
        ));
        let mut rows = 0;
        let result = cache.page_table_until(1, 4096, || {
            rows += 1;
            rows == 3
        });
        assert!(result.is_err());
        assert_eq!(rows, 3);
        assert!(cache.page_table(1, 4096).is_ok());
    }

    #[test]
    fn material_channels_require_matching_texture_usage() {
        for (map, usage, index) in [
            (VirtualMaterialMap::BaseColor, TextureUsage::Color, 0),
            (VirtualMaterialMap::Normal, TextureUsage::Normal, 1),
            (VirtualMaterialMap::MetallicRoughness, TextureUsage::Data, 2),
            (VirtualMaterialMap::Emissive, TextureUsage::Color, 3),
            (VirtualMaterialMap::Occlusion, TextureUsage::Data, 4),
        ] {
            assert_eq!(map.usage(), usage);
            assert_eq!(map.index(), index);
        }
    }

    #[test]
    #[ignore = "synthetic page-table construction benchmark"]
    fn virtual_page_table_scale_benchmark() {
        let mut cache = VirtualTextureCache::new(1024).unwrap();
        assert!(cache.register(
            1,
            VirtualTextureInfo {
                width: 4096,
                height: 4096,
                tile: 32
            }
        ));
        cache.begin_frame();
        for y in 0..16 {
            for x in 0..32 {
                assert!(cache.request(TexturePage {
                    texture: 1,
                    mip: 0,
                    x,
                    y
                }));
            }
        }
        for page in cache.pending_prioritized(1024) {
            cache.install(page).unwrap();
        }
        let start = std::time::Instant::now();
        for _ in 0..20 {
            let table = cache.page_table(1, 65536).unwrap();
            assert_eq!((table.width, table.height), (128, 255));
            std::hint::black_box(table);
        }
        eprintln!(
            "20 page tables, 4096x4096 source and 512 requested fine pages: {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn page_table_addresses_wrapped_texels_and_resident_ancestors() {
        let mut cache = VirtualTextureCache::new(4).unwrap();
        assert!(cache.register(
            7,
            VirtualTextureInfo {
                width: 70,
                height: 45,
                tile: 32
            }
        ));
        assert!(cache.page_table(7, 1).is_err());
        let empty = cache.page_table(7, 32).unwrap();
        assert_eq!(empty.address(0, 0, 0), None);
        let initial = cache.revision();
        let root = TexturePage {
            texture: 7,
            mip: 2,
            x: 0,
            y: 0,
        };
        cache.install(root).unwrap();
        assert_ne!(cache.revision(), initial);
        let installed = cache.revision();
        let fine = TexturePage {
            texture: 7,
            mip: 0,
            x: 2,
            y: 1,
        };
        assert!(cache.request(fine));
        assert_eq!(cache.revision(), installed);
        let slot = cache.install(fine).unwrap().slot;
        let table = cache.page_table(7, 32).unwrap();
        assert_eq!(table.address(0, -1, -1), Some((slot, 5, 12)));
        assert_eq!(table.address(0, 70, 45), Some((0, 0, 0)));
        assert_eq!(table.address(1, 34, 22), Some((0, 17, 11)));
        assert_eq!(table.address(3, 0, 0), None);
    }
    #[test]
    fn prioritized_requests_keep_ancestors_ahead_of_children() {
        let mut cache = VirtualTextureCache::new(8).unwrap();
        assert!(cache.register(
            1,
            VirtualTextureInfo {
                width: 128,
                height: 128,
                tile: 32
            }
        ));
        let low = TexturePage {
            texture: 1,
            mip: 0,
            x: 0,
            y: 0,
        };
        let high = TexturePage { x: 3, y: 3, ..low };
        assert!(cache.request_with_priority(low, 1.));
        assert!(cache.request_with_priority(high, 10.));
        assert!(!cache.request_with_priority(low, f32::NAN));
        let pages = cache.pending_prioritized(8);
        assert_eq!(pages[0].mip, 2);
        assert_eq!(
            pages[1],
            TexturePage {
                mip: 1,
                x: 1,
                y: 1,
                ..high
            }
        );
        assert_eq!(pages[2], high);
        assert_eq!(*pages.last().unwrap(), low);
    }

    #[test]
    fn fallback_and_eviction_preserve_roots() {
        let mut cache = VirtualTextureCache::new(2).unwrap();
        assert!(cache.register(
            1,
            VirtualTextureInfo {
                width: 128,
                height: 64,
                tile: 32
            }
        ));
        let root = TexturePage {
            texture: 1,
            mip: 2,
            x: 0,
            y: 0,
        };
        assert_eq!(cache.install(root).unwrap().slot, 0);
        let a = TexturePage {
            texture: 1,
            mip: 0,
            x: 0,
            y: 0,
        };
        assert!(cache.request(a));
        assert_eq!(cache.resolve(a), Some((root, 0)));
        assert!(cache.install(a).is_some());
        cache.begin_frame();
        let b = TexturePage { x: 1, ..a };
        cache.request(b);
        assert_eq!(cache.install(b).unwrap().evicted, Some(a));
        assert_eq!(cache.resolve(a), Some((root, 0)));
        assert_eq!(cache.unregister(1).len(), 2);
    }

    #[test]
    fn visible_pages_are_protected_without_consuming_request_slots() {
        let mut cache = VirtualTextureCache::new(3).unwrap();
        assert!(cache.register(
            1,
            VirtualTextureInfo {
                width: 128,
                height: 64,
                tile: 32
            }
        ));
        let root = TexturePage {
            texture: 1,
            mip: 2,
            x: 0,
            y: 0,
        };
        let a = TexturePage { mip: 0, ..root };
        let b = TexturePage { x: 1, ..a };
        let c = TexturePage { x: 2, ..a };
        assert!(cache.install(root).is_some());
        cache.request(a);
        cache.install(a).unwrap();
        cache.request(b);
        cache.install(b).unwrap();
        cache.begin_frame();
        cache.touch_resident(a);
        cache.request(c);
        assert!(!cache.requested.contains(&a));
        assert_eq!(cache.install(c).unwrap().evicted, Some(b));
        assert_eq!(cache.resolve(a).unwrap().0, a);
    }

    #[test]
    fn rejects_invalid_pages_and_overcommit() {
        let mut cache = VirtualTextureCache::new(1).unwrap();
        assert!(!cache.register(
            1,
            VirtualTextureInfo {
                width: 0,
                height: 1,
                tile: 32
            }
        ));
        assert!(cache.register(
            1,
            VirtualTextureInfo {
                width: 32,
                height: 32,
                tile: 32
            }
        ));
        assert!(!cache.register(
            2,
            VirtualTextureInfo {
                width: 1,
                height: 1,
                tile: 4
            }
        ));
        assert!(!cache.request(TexturePage {
            texture: 1,
            mip: 0,
            x: 1,
            y: 0
        }));
        assert_eq!(cache.pending(0).len(), 0);
    }
}
