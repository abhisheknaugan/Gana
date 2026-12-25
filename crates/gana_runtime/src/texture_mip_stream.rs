//! Budgeted CPU mip residency. Source images and GPU uploads remain caller-owned.
use gana_core::{Texture, TextureMipSource, TextureUsage, MAX_TEXTURE_SIDE};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextureMip {
    pub texture: u64,
    pub level: u8,
}

#[derive(Clone, Debug)]
pub struct MipUpload {
    pub key: TextureMip,
    pub usage: TextureUsage,
    pub image: Texture,
    pub evicted: Vec<TextureMip>,
}

/// Exact requested levels in the current frame. Waiting levels may be blocked
/// by upload budgets, residency capacity or an asynchronous source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextureMipDemand {
    pub requested: usize,
    pub resident: usize,
    pub waiting: usize,
    pub failed: usize,
}

struct Source {
    provider: Arc<dyn TextureMipSource>,
    dimensions: (u32, u32),
    usage: TextureUsage,
    root: u8,
}

struct Resident {
    image: Texture,
    used: u64,
}

/// Retains the coarsest mip for every registered texture. The byte budget covers
/// resident decoded mips, excluding source images and temporary generation buffers.
pub struct TextureMipStream {
    sources: BTreeMap<u64, Source>,
    resident: BTreeMap<TextureMip, Resident>,
    requests: BTreeMap<TextureMip, f32>,
    budget: usize,
    bytes: usize,
    frame: u64,
    errors: BTreeMap<TextureMip, String>,
    failed: BTreeSet<TextureMip>,
}

impl TextureMipStream {
    pub fn new(budget: usize) -> Self {
        Self {
            sources: BTreeMap::new(),
            resident: BTreeMap::new(),
            requests: BTreeMap::new(),
            budget,
            bytes: 0,
            frame: 0,
            errors: BTreeMap::new(),
            failed: BTreeSet::new(),
        }
    }

    pub fn resident_bytes(&self) -> usize {
        self.bytes
    }

    /// Report exact-level demand independently of available coarser fallbacks.
    pub fn demand(&self) -> TextureMipDemand {
        let mut demand = TextureMipDemand {
            requested: self.requests.len(),
            ..Default::default()
        };
        for key in self.requests.keys() {
            if self.resident.contains_key(key) {
                demand.resident += 1;
            } else if self.failed.contains(key) {
                demand.failed += 1;
            } else {
                demand.waiting += 1;
            }
        }
        demand
    }

    pub fn can_register(&self, count: usize) -> bool {
        self.sources
            .len()
            .checked_add(count)
            .and_then(|n| n.checked_mul(4))
            .is_some_and(|pinned| pinned <= self.budget)
    }

    /// Change the residency budget, evicting least-recently-used non-root
    /// mips as needed. A budget below the pinned roots leaves state unchanged.
    pub fn set_budget(&mut self, budget: usize) -> Result<Vec<TextureMip>, String> {
        let pinned = self
            .sources
            .len()
            .checked_mul(4)
            .ok_or("Mip budget overflow")?;
        if budget < pinned {
            return Err("Mip budget cannot hold pinned fallbacks".into());
        }
        if self.bytes <= budget {
            self.budget = budget;
            return Ok(Vec::new());
        }
        let mut candidates: Vec<_> = self
            .resident
            .iter()
            .filter(|(key, _)| key.level != self.sources[&key.texture].root)
            .map(|(&key, entry)| (entry.used, key))
            .collect();
        candidates.sort();
        let mut evicted = Vec::new();
        for (_, key) in candidates {
            if self.bytes <= budget {
                break;
            }
            self.bytes -= self.resident.remove(&key).unwrap().image.pixels().len();
            evicted.push(key);
        }
        self.budget = budget;
        Ok(evicted)
    }

    /// Registers an image and pins its 1 by 1 fallback. Returns the initial upload.
    pub fn register(
        &mut self,
        id: u64,
        image: Texture,
        usage: TextureUsage,
    ) -> Result<MipUpload, String> {
        self.register_source(id, Arc::new(image), usage)
    }

    /// Register a potentially file-backed provider. A failed root read leaves
    /// the stream unchanged.
    pub fn register_source(
        &mut self,
        id: u64,
        provider: Arc<dyn TextureMipSource>,
        usage: TextureUsage,
    ) -> Result<MipUpload, String> {
        if id == 0 || self.sources.contains_key(&id) || !self.can_register(1) {
            return Err("Invalid texture ID or insufficient mip budget".into());
        }
        let dimensions = provider.dimensions();
        let root = source_root(dimensions)?;
        let coarse = read_source(&*provider, dimensions, usage, root)?;
        let mut evicted = Vec::new();
        while self.budget.saturating_sub(self.bytes) < coarse.pixels().len() {
            let key = self
                .resident
                .iter()
                .filter(|(key, _)| key.level != self.sources[&key.texture].root)
                .min_by_key(|(key, entry)| (entry.used, **key))
                .map(|(&key, _)| key)
                .expect("pinned capacity was checked");
            self.bytes -= self.resident.remove(&key).unwrap().image.pixels().len();
            evicted.push(key);
        }
        let key = TextureMip {
            texture: id,
            level: root,
        };
        self.bytes += coarse.pixels().len();
        self.resident.insert(
            key,
            Resident {
                image: coarse.clone(),
                used: self.frame,
            },
        );
        self.sources.insert(
            id,
            Source {
                provider,
                dimensions,
                usage,
                root,
            },
        );
        Ok(MipUpload {
            key,
            usage,
            image: coarse,
            evicted,
        })
    }

    /// Start a frame and discard requests from the previous one.
    pub fn begin_frame(&mut self) {
        self.frame = self.frame.saturating_add(1);
        self.requests.clear();
    }

    /// Replace a source after an asset reload. Evict the returned keys before
    /// uploading the new root, even if the root key appears in both lists.
    pub fn replace(
        &mut self,
        id: u64,
        image: Texture,
        usage: TextureUsage,
    ) -> Result<MipUpload, String> {
        self.replace_source(id, Arc::new(image), usage)
    }

    /// Replace a provider only after its fallback has been read successfully.
    pub fn replace_source(
        &mut self,
        id: u64,
        provider: Arc<dyn TextureMipSource>,
        usage: TextureUsage,
    ) -> Result<MipUpload, String> {
        if !self.sources.contains_key(&id) {
            return Err("Unknown texture ID".into());
        }
        let dimensions = provider.dimensions();
        let root = source_root(dimensions)?;
        let coarse = read_source(&*provider, dimensions, usage, root)?;
        let evicted = self.unregister(id);
        let key = TextureMip {
            texture: id,
            level: root,
        };
        self.bytes += coarse.pixels().len();
        self.resident.insert(
            key,
            Resident {
                image: coarse.clone(),
                used: self.frame,
            },
        );
        self.sources.insert(
            id,
            Source {
                provider,
                dimensions,
                usage,
                root,
            },
        );
        Ok(MipUpload {
            key,
            usage,
            image: coarse,
            evicted,
        })
    }

    pub fn request(&mut self, key: TextureMip, priority: f32) -> bool {
        if !priority.is_finite()
            || priority < 0.
            || self
                .sources
                .get(&key.texture)
                .is_none_or(|s| key.level > s.root)
        {
            return false;
        }
        if let Some(r) = self.resident.get_mut(&key) {
            r.used = self.frame;
        }
        self.requests
            .entry(key)
            .and_modify(|p| *p = p.max(priority))
            .or_insert(priority);
        true
    }

    /// Request the finest mip that can fit alongside every pinned fallback.
    /// Other requested mips can still prevent installation during this frame.
    pub fn request_best_fit(&mut self, mut key: TextureMip, priority: f32) -> Option<TextureMip> {
        let source = self.sources.get(&key.texture)?;
        if key.level > source.root || !priority.is_finite() || priority < 0. {
            return None;
        }
        let pinned = self.sources.len().checked_mul(4)?;
        let available = self.budget.saturating_sub(pinned);
        let (mut width, mut height) = source.dimensions;
        for _ in 0..key.level {
            width = (width / 2).max(1);
            height = (height / 2).max(1);
        }
        while key.level < source.root && width as usize * height as usize * 4 > available {
            key.level += 1;
            width = (width / 2).max(1);
            height = (height / 2).max(1);
        }
        self.request(key, priority).then_some(key)
    }

    /// Resolve to the nearest available coarser mip while a request is pending.
    pub fn resolve(&self, key: TextureMip) -> Option<(TextureMip, &Texture)> {
        let root = self.sources.get(&key.texture)?.root;
        (key.level..=root).find_map(|level| {
            let candidate = TextureMip { level, ..key };
            self.resident.get(&candidate).map(|r| (candidate, &r.image))
        })
    }

    /// Generate at most max_uploads requested mips in priority order.
    /// Pinned roots and mips requested this frame are never evicted.
    pub fn update(&mut self, max_uploads: usize) -> Vec<MipUpload> {
        self.update_budgeted(max_uploads, usize::MAX)
    }

    /// Bound source read attempts and generated payload bytes. One oversized mip
    /// may be generated when the byte budget is nonzero to ensure progress.
    pub fn update_budgeted(&mut self, max_uploads: usize, max_bytes: usize) -> Vec<MipUpload> {
        if max_bytes == 0 {
            return Vec::new();
        }
        let mut pending: Vec<_> = self
            .requests
            .iter()
            .filter(|(key, _)| !self.resident.contains_key(key) && !self.failed.contains(key))
            .map(|(&key, &priority)| (key, priority))
            .collect();
        pending.sort_by(|(a, pa), (b, pb)| pb.total_cmp(pa).then(a.cmp(b)));
        let mut uploads = Vec::new();
        let mut uploaded_bytes = 0usize;
        let mut attempts = 0usize;
        for (key, _) in pending {
            if attempts >= max_uploads {
                break;
            }
            let source = &self.sources[&key.texture];
            let (mut w, mut h) = source.dimensions;
            for _ in 0..key.level {
                w = (w / 2).max(1);
                h = (h / 2).max(1);
            }
            let size = w as usize * h as usize * 4;
            if size > self.budget {
                continue;
            }
            if !uploads.is_empty() && size > max_bytes.saturating_sub(uploaded_bytes) {
                break;
            }
            let mut victims: Vec<_> = self
                .resident
                .iter()
                .filter(|(k, _)| {
                    k.level != self.sources[&k.texture].root && !self.requests.contains_key(k)
                })
                .map(|(&k, r)| (r.used, k))
                .collect();
            victims.sort();
            let mut available = self.budget - self.bytes;
            let mut evicted = Vec::new();
            for (_, victim) in victims {
                if available >= size {
                    break;
                }
                available += self.resident[&victim].image.pixels().len();
                evicted.push(victim);
            }
            if available < size {
                continue;
            }
            attempts += 1;
            let image = match source
                .provider
                .try_read_mip(source.usage, key.level)
                .and_then(|image| {
                    image
                        .map(|image| validate_mip(image, source.dimensions, key.level))
                        .transpose()
                }) {
                Ok(Some(image)) => image,
                Ok(None) => continue,
                Err(error) => {
                    self.errors.insert(key, error);
                    self.failed.insert(key);
                    continue;
                }
            };
            self.errors.remove(&key);
            for victim in &evicted {
                self.bytes -= self.resident.remove(victim).unwrap().image.pixels().len();
            }
            self.bytes += size;
            self.resident.insert(
                key,
                Resident {
                    image: image.clone(),
                    used: self.frame,
                },
            );
            uploads.push(MipUpload {
                key,
                usage: source.usage,
                image,
                evicted,
            });
            uploaded_bytes = uploaded_bytes.saturating_add(size);
            if uploaded_bytes >= max_bytes {
                break;
            }
        }
        uploads
    }

    /// Drain read errors. Failed levels retain their fallback and remain
    /// quarantined until retry_failed is called or the source is replaced.
    pub fn take_errors(&mut self) -> BTreeMap<TextureMip, String> {
        std::mem::take(&mut self.errors)
    }

    /// Permit a failed level to be read again after the caller repairs its source.
    pub fn retry_failed(&mut self, key: TextureMip) -> bool {
        self.errors.remove(&key);
        self.failed.remove(&key)
    }

    /// Remove a source and return all resident mip keys for GPU cleanup.
    pub fn unregister(&mut self, id: u64) -> Vec<TextureMip> {
        self.sources.remove(&id);
        self.errors.retain(|k, _| k.texture != id);
        self.failed.retain(|k| k.texture != id);
        self.requests.retain(|k, _| k.texture != id);
        let keys: Vec<_> = self
            .resident
            .keys()
            .filter(|k| k.texture == id)
            .copied()
            .collect();
        for key in &keys {
            self.bytes -= self.resident.remove(key).unwrap().image.pixels().len();
        }
        keys
    }
}

fn source_root((width, height): (u32, u32)) -> Result<u8, String> {
    if width == 0 || height == 0 || width > MAX_TEXTURE_SIDE || height > MAX_TEXTURE_SIDE {
        return Err("Invalid texture source dimensions".into());
    }
    Ok(width.max(height).ilog2() as u8)
}

fn read_source(
    source: &dyn TextureMipSource,
    (width, height): (u32, u32),
    usage: TextureUsage,
    level: u8,
) -> Result<Texture, String> {
    let image = source.read_mip(usage, level)?;
    validate_mip(image, (width, height), level)
}

fn validate_mip(
    image: Texture,
    (mut width, mut height): (u32, u32),
    level: u8,
) -> Result<Texture, String> {
    for _ in 0..level {
        width = (width / 2).max(1);
        height = (height / 2).max(1);
    }
    if (image.width(), image.height()) != (width, height) {
        return Err("Texture source returned incorrect mip dimensions".into());
    }
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> Texture {
        Texture::new(4, 4, [40, 80, 120, 255].repeat(16)).unwrap()
    }

    #[test]
    fn failed_source_is_quarantined_until_explicit_retry() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        struct Flaky {
            image: Texture,
            fail: AtomicBool,
            reads: AtomicUsize,
        }
        impl TextureMipSource for Flaky {
            fn content_id(&self) -> u64 {
                self.image.content_id()
            }
            fn dimensions(&self) -> (u32, u32) {
                (4, 4)
            }
            fn read_mip(&self, usage: TextureUsage, level: u8) -> Result<Texture, String> {
                if level == 0 {
                    self.reads.fetch_add(1, Ordering::SeqCst);
                    if self.fail.load(Ordering::SeqCst) {
                        return Err("unavailable".into());
                    }
                }
                self.image.read_mip(usage, level)
            }
        }
        let source = Arc::new(Flaky {
            image: image(),
            fail: AtomicBool::new(true),
            reads: AtomicUsize::new(0),
        });
        let mut stream = TextureMipStream::new(128);
        let root = stream
            .register_source(1, source.clone(), TextureUsage::Data)
            .unwrap()
            .key;
        let key = TextureMip {
            texture: 1,
            level: 0,
        };
        for _ in 0..3 {
            stream.begin_frame();
            assert!(stream.request(key, 1.));
            assert!(stream.update(1).is_empty());
            assert_eq!(
                stream.demand(),
                TextureMipDemand {
                    requested: 1,
                    failed: 1,
                    ..Default::default()
                }
            );
        }
        assert_eq!(source.reads.load(Ordering::SeqCst), 1);
        assert!(stream.take_errors().contains_key(&key));
        assert_eq!(stream.resolve(key).unwrap().0, root);
        source.fail.store(false, Ordering::SeqCst);
        assert!(stream.retry_failed(key));
        assert!(!stream.retry_failed(key));
        stream.begin_frame();
        stream.request(key, 1.);
        assert_eq!(
            stream.demand(),
            TextureMipDemand {
                requested: 1,
                waiting: 1,
                ..Default::default()
            }
        );
        assert_eq!(stream.update(1)[0].key, key);
        assert_eq!(
            stream.demand(),
            TextureMipDemand {
                requested: 1,
                resident: 1,
                ..Default::default()
            }
        );
        stream.begin_frame();
        assert_eq!(stream.demand(), TextureMipDemand::default());
        assert_eq!(source.reads.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn streaming_prioritizes_requests_and_keeps_fallbacks_under_budget() {
        let mut stream = TextureMipStream::new(24);
        let a = stream.register(1, image(), TextureUsage::Color).unwrap();
        let b = stream.register(2, image(), TextureUsage::Data).unwrap();
        assert_eq!(a.key.level, 2);
        assert_eq!(stream.resident_bytes(), 8);
        assert!(stream.register(2, image(), TextureUsage::Data).is_err());
        let fine_a = TextureMip {
            texture: 1,
            level: 1,
        };
        let fine_b = TextureMip {
            texture: 2,
            level: 1,
        };
        stream.begin_frame();
        assert!(stream.request(fine_a, 1.));
        assert!(stream.request(fine_b, 2.));
        assert_eq!(stream.resolve(fine_a).unwrap().0, a.key);
        let uploads = stream.update(1);
        assert_eq!(uploads[0].key, fine_b);
        assert_eq!(stream.resident_bytes(), 24);
        assert!(stream.update(1).is_empty());
        stream.begin_frame();
        stream.request(fine_a, 1.);
        let uploads = stream.update(1);
        assert_eq!(uploads[0].evicted, vec![fine_b]);
        assert_eq!(stream.resolve(fine_b).unwrap().0, b.key);
        assert_eq!(stream.unregister(1).len(), 2);
        assert_eq!(stream.resident_bytes(), 4);
        assert!(stream.resolve(fine_a).is_none());
    }

    #[test]
    fn rejects_invalid_requests_and_oversized_mips_without_evicting() {
        let mut stream = TextureMipStream::new(20);
        stream.register(1, image(), TextureUsage::Normal).unwrap();
        let key = TextureMip {
            texture: 1,
            level: 0,
        };
        assert!(!stream.request(key, f32::NAN));
        assert!(!stream.request(TextureMip { level: 3, ..key }, 1.));
        assert!(stream.request(key, 1.));
        assert!(stream.update(1).is_empty());
        assert_eq!(stream.resident_bytes(), 4);
        assert!(stream.resolve(TextureMip { level: 3, ..key }).is_none());
    }

    #[test]
    fn reload_discards_old_mips_and_keeps_new_fallback() {
        let mut stream = TextureMipStream::new(80);
        stream.register(1, image(), TextureUsage::Color).unwrap();
        stream.begin_frame();
        let fine = TextureMip {
            texture: 1,
            level: 0,
        };
        stream.request(fine, 1.);
        stream.update(1);
        let replacement = Texture::new(2, 2, [255, 0, 0, 255].repeat(4)).unwrap();
        let upload = stream.replace(1, replacement, TextureUsage::Data).unwrap();
        assert_eq!(upload.evicted.len(), 2);
        assert_eq!(upload.key.level, 1);
        assert_eq!(stream.resolve(fine).unwrap().1.pixels(), &[255, 0, 0, 255]);
        assert_eq!(stream.resident_bytes(), 4);
        assert!(stream.replace(2, image(), TextureUsage::Data).is_err());
    }

    #[test]
    fn best_fit_requests_a_coarser_mip_when_full_resolution_cannot_fit() {
        let mut stream = TextureMipStream::new(20);
        stream.register(1, image(), TextureUsage::Data).unwrap();
        let key = TextureMip {
            texture: 1,
            level: 0,
        };
        stream.begin_frame();
        assert_eq!(stream.request_best_fit(key, 1.).unwrap().level, 1);
        assert_eq!(stream.update(1)[0].key.level, 1);
        assert_eq!(stream.resolve(key).unwrap().0.level, 1);
        assert!(stream.request_best_fit(key, f32::NAN).is_none());
    }

    #[test]
    fn generation_byte_budget_leaves_lower_priority_requests_pending() {
        let mut stream = TextureMipStream::new(160);
        stream.register(1, image(), TextureUsage::Data).unwrap();
        stream.register(2, image(), TextureUsage::Data).unwrap();
        stream.begin_frame();
        for (texture, priority) in [(1, 1.), (2, 2.)] {
            stream.request(TextureMip { texture, level: 0 }, priority);
        }
        assert!(stream.update_budgeted(2, 0).is_empty());
        let first = stream.update_budgeted(2, 64);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].key.texture, 2);
        let second = stream.update_budgeted(2, 4);
        assert_eq!(second[0].key.texture, 1);
    }

    #[test]
    fn resizing_evicts_fine_mips_but_preserves_pinned_roots() {
        let mut stream = TextureMipStream::new(160);
        let root = stream.register(1, image(), TextureUsage::Data).unwrap().key;
        stream.register(2, image(), TextureUsage::Data).unwrap();
        stream.begin_frame();
        let fine = TextureMip {
            texture: 1,
            level: 0,
        };
        stream.request(fine, 1.);
        stream.update(1);
        assert!(stream.set_budget(7).is_err());
        assert_eq!(stream.resident_bytes(), 72);
        assert_eq!(stream.set_budget(8).unwrap(), vec![fine]);
        assert_eq!(stream.resolve(fine).unwrap().0, root);
        stream.set_budget(80).unwrap();
        assert_eq!(stream.update(1)[0].key, fine);
    }

    #[test]
    fn registering_a_new_root_reclaims_fine_mips_when_possible() {
        let mut stream = TextureMipStream::new(68);
        stream.register(1, image(), TextureUsage::Data).unwrap();
        stream.begin_frame();
        let fine = TextureMip {
            texture: 1,
            level: 0,
        };
        stream.request(fine, 1.);
        stream.update(1);
        let upload = stream.register(2, image(), TextureUsage::Data).unwrap();
        assert_eq!(upload.evicted, vec![fine]);
        assert_eq!(stream.resident_bytes(), 8);
        assert_eq!(stream.resolve(fine).unwrap().0.level, 2);
        assert!(!stream.can_register(16));
    }
}
