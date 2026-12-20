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
}

/// Start with a small but complete set of coarse mip levels.
pub fn first_resident_level(levels: &[(u32, u32)]) -> usize {
    levels
        .iter()
        .position(|&(w, h)| w <= 64 && h <= 64)
        .unwrap_or(0)
}

use gana_core::{Texture, TextureUsage};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};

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
    jobs: Option<mpsc::SyncSender<(Key, Texture)>>,
    results: mpsc::Receiver<(Key, Vec<Texture>)>,
    pending: HashSet<Key>,
    ready: HashMap<Key, Vec<Texture>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl MipWorker {
    pub fn new() -> Result<Self, String> {
        let (jobs, incoming) = mpsc::sync_channel::<(Key, Texture)>(32);
        let (completed, results) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("gana-texture-mips".into())
            .spawn(move || {
                while let Ok((key, texture)) = incoming.recv() {
                    if stopped.load(Ordering::Acquire) {
                        break;
                    }
                    if completed.send((key, texture.mipmaps(key.1))).is_err() {
                        break;
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            jobs: Some(jobs),
            results,
            pending: HashSet::new(),
            ready: HashMap::new(),
            stop,
            thread: Some(thread),
        })
    }

    pub fn poll(&mut self) {
        while let Ok((key, levels)) = self.results.try_recv() {
            self.pending.remove(&key);
            self.ready.insert(key, levels);
        }
    }

    pub fn request(&mut self, texture: &Texture, usage: TextureUsage) -> Option<Vec<Texture>> {
        let key = (texture.content_id(), usage);
        if let Some(levels) = self.ready.get(&key) {
            return Some(levels.clone());
        }
        if !self.pending.contains(&key) && self.pending.len() < 64 {
            if let Some(jobs) = &self.jobs {
                if jobs.try_send((key, texture.clone())).is_ok() {
                    self.pending.insert(key);
                }
            }
        }
        None
    }

    pub fn forget(&mut self, key: Key) {
        self.ready.remove(&key);
    }

    pub fn retain(&mut self, active: &HashSet<u64>) {
        self.ready.retain(|(id, _), _| active.contains(id));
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
