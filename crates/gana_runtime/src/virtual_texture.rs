//! CPU residency management for tiled textures. GPU page uploads are caller owned.
use gana_core::{Texture, TextureUsage, VirtualTextureSource};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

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
    fn valid(self) -> bool {
        self.width > 0
            && self.height > 0
            && self.width <= 1 << 20
            && self.height <= 1 << 20
            && self.tile.is_power_of_two()
            && (4..=1024).contains(&self.tile)
    }

    fn root(self) -> u8 {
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
        self.textures.remove(&id);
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

    /// Read at most `limit` pages. Failed reads do not evict resident pages.
    pub fn update(&mut self, limit: usize) -> Vec<VirtualPageUpload> {
        let mut uploads = Vec::new();
        let mut attempts = 0;
        for page in self.cache.pending_prioritized(usize::MAX) {
            if attempts == limit || !self.cache.can_install() {
                break;
            }
            if self.errors.contains_key(&page) {
                continue;
            }
            attempts += 1;
            let source = &self.sources[&page.texture];
            let tile = source.dimensions().2;
            let image = source
                .read_page(page.mip, page.x, page.y)
                .and_then(|image| {
                    if image.width() != tile || image.height() != tile {
                        return Err("Invalid virtual texture page dimensions".into());
                    }
                    Ok(image)
                });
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
