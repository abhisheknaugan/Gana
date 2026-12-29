/// Per-frame limit for texture transfers to the GPU.
pub struct UploadBudget {
    limit: usize,
    used: usize,
    pub frame: u64,
    pub deferred: bool,
}

impl UploadBudget {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            used: 0,
            frame: 0,
            deferred: false,
        }
    }

    pub fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
        self.used = 0;
        self.deferred = false;
    }

    pub fn reserve(&mut self, bytes: usize) -> bool {
        if self.used != 0 && bytes > self.limit.saturating_sub(self.used) {
            self.deferred = true;
            return false;
        }
        self.used = self.used.saturating_add(bytes);
        true
    }

    /// Live edits must fit a frame without relying on the oversized-upload escape.
    pub fn fits_frame(&self, bytes: usize) -> bool {
        bytes <= self.limit
    }
}

/// Start with a small but complete set of coarse mip levels.
pub fn first_resident_level(levels: &[(u32, u32)]) -> usize {
    levels
        .iter()
        .position(|&(w, h)| w <= 64 && h <= 64)
        .unwrap_or(0)
}

/// Dimensions of the complete mip chain, including non-power-of-two images.
pub fn mip_dimensions(mut width: u32, mut height: u32) -> Vec<(u32, u32)> {
    let mut levels = vec![(width, height)];
    while width > 1 || height > 1 {
        width = (width / 2).max(1);
        height = (height / 2).max(1);
        levels.push((width, height));
    }
    levels
}

use gana_core::{Texture, TextureUsage};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Find the smallest changed rectangle in equally sized RGBA images.
pub fn changed_rect(before: &Texture, after: &Texture) -> Option<TextureRect> {
    if (before.width(), before.height()) != (after.width(), after.height()) {
        return None;
    }
    let width = before.width() as usize;
    let mut lo = [width, before.height() as usize];
    let mut hi = [0, 0];
    let mut found = false;
    for (i, (a, b)) in before
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(after.pixels().as_chunks::<4>().0.iter())
        .enumerate()
    {
        if a != b {
            let (x, y) = (i % width, i / width);
            lo[0] = lo[0].min(x);
            lo[1] = lo[1].min(y);
            hi[0] = hi[0].max(x + 1);
            hi[1] = hi[1].max(y + 1);
            found = true;
        }
    }
    found.then_some(TextureRect {
        x: lo[0] as u32,
        y: lo[1] as u32,
        width: hi[0].saturating_sub(lo[0]) as u32,
        height: hi[1].saturating_sub(lo[1]) as u32,
    })
}

pub fn rect_pixels(texture: &Texture, rect: TextureRect) -> Vec<u8> {
    let mut pixels = Vec::with_capacity(rect.width as usize * rect.height as usize * 4);
    for y in rect.y..rect.y + rect.height {
        let start = (y as usize * texture.width() as usize + rect.x as usize) * 4;
        pixels.extend_from_slice(&texture.pixels()[start..start + rect.width as usize * 4]);
    }
    pixels
}

/// Update a power-of-two mip chain using the same filter as full mip generation.
/// Each returned rectangle covers every texel affected at that level.
/// The caller supplies a rectangle containing all differences from the previous base.
pub fn update_mips(
    previous: &[Texture],
    after: &Texture,
    usage: TextureUsage,
    changed: TextureRect,
) -> Option<(Vec<Texture>, Vec<TextureRect>)> {
    let first = previous.first()?;
    let (width, height) = (after.width(), after.height());
    if !width.is_power_of_two()
        || !height.is_power_of_two()
        || (first.width(), first.height()) != (width, height)
        || !previous
            .iter()
            .map(|m| (m.width(), m.height()))
            .eq(mip_dimensions(width, height))
        || changed.width == 0
        || changed.height == 0
        || changed.x.checked_add(changed.width)? > width
        || changed.y.checked_add(changed.height)? > height
    {
        return None;
    }
    let mut levels = vec![after.clone()];
    let mut rectangles = vec![changed];
    for old in &previous[1..] {
        let parent = *rectangles.last()?;
        let x = parent.x / 2;
        let y = parent.y / 2;
        let end_x = (parent.x + parent.width).div_ceil(2).min(old.width());
        let end_y = (parent.y + parent.height).div_ceil(2).min(old.height());
        let rect = TextureRect {
            x,
            y,
            width: end_x - x,
            height: end_y - y,
        };
        let source = levels.last()?;
        let source_rect = TextureRect {
            x: x * 2,
            y: y * 2,
            width: (rect.width * 2).min(source.width() - x * 2),
            height: (rect.height * 2).min(source.height() - y * 2),
        };
        let patch = Texture::new(
            source_rect.width,
            source_rect.height,
            rect_pixels(source, source_rect),
        )
        .ok()?
        .next_mip(usage);
        if (patch.width(), patch.height()) != (rect.width, rect.height) {
            return None;
        }
        let mut pixels = old.pixels().to_vec();
        for row in 0..rect.height as usize {
            let dest = ((rect.y as usize + row) * old.width() as usize + rect.x as usize) * 4;
            let start = row * rect.width as usize * 4;
            let len = rect.width as usize * 4;
            pixels[dest..dest + len].copy_from_slice(&patch.pixels()[start..start + len]);
        }
        levels.push(Texture::new(old.width(), old.height(), pixels).ok()?);
        rectangles.push(rect);
    }
    Some((levels, rectangles))
}

type Key = (u64, TextureUsage);

/// Choose old, unused entries to free before allocating a texture.
pub fn eviction_plan<K: Copy + Ord>(
    entries: impl IntoIterator<Item = (K, usize, u64)>,
    additional: usize,
    limit: usize,
    frame: u64,
) -> Option<Vec<K>> {
    let entries: Vec<_> = entries.into_iter().collect();
    let used = entries.iter().map(|entry| entry.1).sum::<usize>();
    let mut required = used.saturating_add(additional).saturating_sub(limit);
    if required == 0 {
        return Some(Vec::new());
    }
    let mut candidates: Vec<_> = entries
        .into_iter()
        .filter(|entry| entry.2 != frame)
        .collect();
    candidates.sort_by_key(|&(key, _, last_used)| (last_used, key));
    let mut evict = Vec::new();
    for (key, bytes, _) in candidates {
        evict.push(key);
        required = required.saturating_sub(bytes);
        if required == 0 {
            return Some(evict);
        }
    }
    None
}

/// Generates mip chains away from the viewport thread.
pub struct MipWorker {
    jobs: Option<mpsc::SyncSender<(Key, Texture, Arc<AtomicBool>)>>,
    results: mpsc::Receiver<(Key, Vec<Texture>, Arc<AtomicBool>)>,
    pending: HashMap<Key, Arc<AtomicBool>>,
    ready: HashMap<Key, Vec<Texture>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl MipWorker {
    pub fn new() -> Result<Self, String> {
        let (jobs, incoming) = mpsc::sync_channel::<(Key, Texture, Arc<AtomicBool>)>(32);
        let (completed, results) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("gana-texture-mips".into())
            .spawn(move || {
                while let Ok((key, texture, cancelled)) = incoming.recv() {
                    if stopped.load(Ordering::Acquire) {
                        break;
                    }
                    if cancelled.load(Ordering::Acquire) {
                        continue;
                    }
                    let mut levels = vec![texture];
                    while levels
                        .last()
                        .is_some_and(|m| m.width() > 1 || m.height() > 1)
                        && !cancelled.load(Ordering::Acquire)
                    {
                        levels.push(levels.last().unwrap().next_mip(key.1));
                    }
                    if cancelled.load(Ordering::Acquire) {
                        continue;
                    }
                    if completed.send((key, levels, cancelled)).is_err() {
                        break;
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            jobs: Some(jobs),
            results,
            pending: HashMap::new(),
            ready: HashMap::new(),
            stop,
            thread: Some(thread),
        })
    }

    pub fn poll(&mut self) {
        while let Ok((key, levels, cancelled)) = self.results.try_recv() {
            if self
                .pending
                .get(&key)
                .is_some_and(|token| Arc::ptr_eq(token, &cancelled))
            {
                self.pending.remove(&key);
                if !cancelled.load(Ordering::Acquire) {
                    self.ready.insert(key, levels);
                }
            }
        }
    }

    pub fn request(&mut self, texture: &Texture, usage: TextureUsage) -> Option<Vec<Texture>> {
        let key = (texture.content_id(), usage);
        if let Some(levels) = self.ready.get(&key) {
            return Some(levels.clone());
        }
        if !self.pending.contains_key(&key) && self.pending.len() < 64 {
            if let Some(jobs) = &self.jobs {
                let cancelled = Arc::new(AtomicBool::new(false));
                if jobs
                    .try_send((key, texture.clone(), cancelled.clone()))
                    .is_ok()
                {
                    self.pending.insert(key, cancelled);
                }
            }
        }
        None
    }

    pub fn forget(&mut self, key: Key) {
        self.ready.remove(&key);
        if let Some(cancelled) = self.pending.remove(&key) {
            cancelled.store(true, Ordering::Release);
        }
    }

    pub fn retain(&mut self, active: &HashSet<u64>) {
        self.ready.retain(|(id, _), _| active.contains(id));
        self.pending.retain(|(id, _), cancelled| {
            if active.contains(id) {
                true
            } else {
                cancelled.store(true, Ordering::Release);
                false
            }
        });
    }
}

impl Drop for MipWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.jobs.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localized_mips_match_full_filter_for_all_texture_usages() {
        for (width, height) in [(32u32, 16u32), (1, 32), (16, 1), (1, 1)] {
            let pixels: Vec<_> = (0..width * height * 4)
                .map(|i| (i.wrapping_mul(73) % 251) as u8)
                .collect();
            let before = Texture::new(width, height, pixels.clone()).unwrap();
            for (x, y) in [(0, 0), (width / 2, height / 2), (width - 1, height - 1)] {
                let mut edited = pixels.clone();
                let offset = ((y * width + x) * 4) as usize;
                edited[offset..offset + 4].copy_from_slice(&[15, 215, 80, 230]);
                let after = Texture::new(width, height, edited).unwrap();
                let rect = changed_rect(&before, &after).unwrap();
                for usage in [
                    TextureUsage::Color,
                    TextureUsage::Data,
                    TextureUsage::Normal,
                ] {
                    let previous = before.mipmaps(usage);
                    let (updated, rects) = update_mips(&previous, &after, usage, rect).unwrap();
                    assert_eq!(
                        updated,
                        after.mipmaps(usage),
                        "{width}x{height} {x},{y} {usage:?}"
                    );
                    assert_eq!(updated.len(), rects.len());
                }
            }
        }
        let odd = Texture::new(3, 2, vec![0; 24]).unwrap();
        assert!(update_mips(
            &odd.mipmaps(TextureUsage::Data),
            &odd,
            TextureUsage::Data,
            TextureRect {
                x: 0,
                y: 0,
                width: 1,
                height: 1
            }
        )
        .is_none());
    }

    #[test]
    fn mip_dimensions_match_texture_mipmaps() {
        for (width, height) in [(1, 1), (13, 7), (128, 65), (1, 19)] {
            let texture =
                Texture::new(width, height, vec![0; (width * height * 4) as usize]).unwrap();
            let actual: Vec<_> = texture
                .mipmaps(TextureUsage::Data)
                .iter()
                .map(|mip| (mip.width(), mip.height()))
                .collect();
            assert_eq!(mip_dimensions(width, height), actual);
        }
    }

    #[test]
    fn changed_rect_covers_only_changed_texels_and_packs_rows() {
        let before = Texture::new(5, 4, vec![0; 80]).unwrap();
        let mut pixels = vec![0; 80];
        pixels[7 * 4] = 9;
        pixels[(3 * 5 + 4) * 4 + 3] = 8;
        let after = Texture::new(5, 4, pixels).unwrap();
        let rect = changed_rect(&before, &after).unwrap();
        assert_eq!(
            rect,
            TextureRect {
                x: 2,
                y: 1,
                width: 3,
                height: 3
            }
        );
        let packed = rect_pixels(&after, rect);
        assert_eq!(packed.len(), 36);
        assert_eq!(packed[0], 9);
        assert_eq!(packed[35], 8);
        assert_eq!(changed_rect(&after, &after), None);
        assert_eq!(
            changed_rect(&before, &Texture::new(1, 1, vec![0; 4]).unwrap()),
            None
        );
    }

    #[test]
    fn eviction_keeps_current_frame_textures_and_is_deterministic() {
        let entries = [(3, 40, 5), (2, 30, 2), (1, 30, 2)];
        assert_eq!(eviction_plan(entries, 40, 100, 5), Some(vec![1, 2]));
        assert_eq!(eviction_plan(entries, 70, 100, 5), None);
        assert_eq!(eviction_plan(entries, 0, 100, 5), Some(vec![]));
    }

    #[test]
    fn mip_worker_returns_and_releases_shared_results() {
        let texture = Texture::new(128, 128, vec![128; 128 * 128 * 4]).unwrap();
        let mut worker = MipWorker::new().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let levels = loop {
            worker.poll();
            if let Some(levels) = worker.request(&texture, TextureUsage::Color) {
                break levels;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        };
        assert_eq!(levels.last().unwrap().width(), 1);
        worker.forget((texture.content_id(), TextureUsage::Color));
        assert!(worker.ready.is_empty());
    }

    #[test]
    fn obsolete_mip_jobs_cannot_replace_a_new_request() {
        let texture = Texture::new(128, 128, vec![93; 128 * 128 * 4]).unwrap();
        let key = (texture.content_id(), TextureUsage::Data);
        let mut worker = MipWorker::new().unwrap();
        assert!(worker.request(&texture, TextureUsage::Data).is_none());
        let cancelled = worker.pending[&key].clone();
        worker.retain(&HashSet::new());
        assert!(cancelled.load(Ordering::Acquire));
        assert!(worker.request(&texture, TextureUsage::Data).is_none());
        assert!(!Arc::ptr_eq(&cancelled, &worker.pending[&key]));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            worker.poll();
            if worker.request(&texture, TextureUsage::Data).is_some() {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
    }

    #[test]
    fn transfers_are_bounded_per_frame_and_allow_one_oversized_upload() {
        let mut budget = UploadBudget::new(100);
        budget.begin_frame();
        assert!(budget.reserve(80));
        assert!(!budget.reserve(21));
        assert!(budget.reserve(20));
        budget.begin_frame();
        assert!(budget.reserve(150));
        assert!(!budget.reserve(1));
        assert_eq!(budget.frame, 2);
    }

    #[test]
    fn initial_residency_keeps_a_complete_coarse_chain() {
        assert_eq!(
            first_resident_level(&[(256, 128), (128, 64), (64, 32), (32, 16)]),
            2
        );
        assert_eq!(first_resident_level(&[(32, 32), (16, 16)]), 0);
    }
}
