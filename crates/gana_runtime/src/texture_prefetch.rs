//! Bounded background reads for texture mip providers.
use gana_core::{Texture, TextureMipSource, TextureUsage, MAX_TEXTURE_SIDE};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{mpsc, Arc, Mutex},
    thread::{self, JoinHandle},
};

struct State {
    responses: mpsc::Receiver<(u8, Result<Texture, String>)>,
    pending: BTreeSet<u8>,
    ready: BTreeMap<u8, Result<Texture, String>>,
    order: VecDeque<u8>,
    reserved: usize,
}

struct Job {
    source: Arc<dyn TextureMipSource>,
    usage: TextureUsage,
    dimensions: (u32, u32),
    level: u8,
    results: mpsc::Sender<(u8, Result<Texture, String>)>,
}

/// A bounded worker pool shared by many texture sources. Dropping the pool
/// waits for queued reads to finish.
pub struct TextureMipWorkers {
    jobs: Option<mpsc::SyncSender<Job>>,
    workers: Vec<JoinHandle<()>>,
}

impl TextureMipWorkers {
    pub fn new(worker_count: usize, queue_capacity: usize) -> Result<Self, String> {
        if worker_count == 0 || worker_count > 64 || queue_capacity == 0 {
            return Err("Invalid texture worker configuration".into());
        }
        let (jobs, receiver) = mpsc::sync_channel::<Job>(queue_capacity);
        let receiver = Arc::new(Mutex::new(receiver));
        let mut workers = Vec::new();
        for index in 0..worker_count {
            let receiver = receiver.clone();
            let worker = thread::Builder::new()
                .name(format!("gana-texture-mips-{index}"))
                .spawn(move || loop {
                    let job = match receiver.lock() {
                        Ok(receiver) => receiver.recv(),
                        Err(_) => return,
                    };
                    let Ok(job) = job else { return };
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        job.source.read_mip(job.usage, job.level).and_then(|image| {
                            if (image.width(), image.height())
                                != level_dimensions(job.dimensions, job.level)?
                            {
                                Err("Texture source returned incorrect mip dimensions".into())
                            } else {
                                Ok(image)
                            }
                        })
                    }))
                    .unwrap_or_else(|_| Err("Texture source panicked".into()));
                    let _ = job.results.send((job.level, result));
                })
                .map_err(|e| e.to_string())?;
            workers.push(worker);
        }
        Ok(Self {
            jobs: Some(jobs),
            workers,
        })
    }
}

impl Drop for TextureMipWorkers {
    fn drop(&mut self) {
        self.jobs.take();
        let current = thread::current().id();
        for worker in self.workers.drain(..) {
            // A provider may own the last pool reference on a worker thread.
            if worker.thread().id() != current {
                let _ = worker.join();
            }
        }
    }
}

/// Wrap a provider for nonblocking fine-mip reads. Share a worker pool across
/// sources. Roots are still read synchronously when registered.
pub struct AsyncTextureMipSource {
    source: Arc<dyn TextureMipSource>,
    usage: TextureUsage,
    workers: Arc<TextureMipWorkers>,
    results: mpsc::Sender<(u8, Result<Texture, String>)>,
    state: Mutex<State>,
    max_levels: usize,
    max_bytes: usize,
}

fn level_dimensions(dimensions: (u32, u32), level: u8) -> Result<(u32, u32), String> {
    let (mut w, mut h) = dimensions;
    if w == 0
        || h == 0
        || w > MAX_TEXTURE_SIDE
        || h > MAX_TEXTURE_SIDE
        || u32::from(level) > w.max(h).ilog2()
    {
        return Err("Invalid texture mip dimensions or level".into());
    }
    for _ in 0..level {
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }
    Ok((w, h))
}

impl AsyncTextureMipSource {
    pub fn new(
        source: Arc<dyn TextureMipSource>,
        usage: TextureUsage,
        max_levels: usize,
        max_bytes: usize,
    ) -> Result<Self, String> {
        let workers = Arc::new(TextureMipWorkers::new(1, max_levels)?);
        Self::with_workers(source, usage, max_levels, max_bytes, workers)
    }

    /// Use a shared pool to avoid creating a thread per texture.
    pub fn with_workers(
        source: Arc<dyn TextureMipSource>,
        usage: TextureUsage,
        max_levels: usize,
        max_bytes: usize,
        workers: Arc<TextureMipWorkers>,
    ) -> Result<Self, String> {
        if max_levels == 0 || max_bytes == 0 {
            return Err("Invalid texture prefetch budget".into());
        }
        level_dimensions(source.dimensions(), 0)?;
        let (results, responses) = mpsc::channel();
        Ok(Self {
            source,
            usage,
            workers,
            results,
            state: Mutex::new(State {
                responses,
                pending: BTreeSet::new(),
                ready: BTreeMap::new(),
                order: VecDeque::new(),
                reserved: 0,
            }),
            max_levels,
            max_bytes,
        })
    }

    fn size(&self, level: u8) -> Result<usize, String> {
        let (w, h) = level_dimensions(self.source.dimensions(), level)?;
        Ok(w as usize * h as usize * 4)
    }
}

impl TextureMipSource for AsyncTextureMipSource {
    fn content_id(&self) -> u64 {
        self.source.content_id()
    }
    fn dimensions(&self) -> (u32, u32) {
        self.source.dimensions()
    }
    fn read_mip(&self, usage: TextureUsage, level: u8) -> Result<Texture, String> {
        if usage != self.usage {
            return Err("Texture prefetch usage mismatch".into());
        }
        self.source.read_mip(usage, level)
    }

    fn try_read_mip(&self, usage: TextureUsage, level: u8) -> Result<Option<Texture>, String> {
        if usage != self.usage {
            return Err("Texture prefetch usage mismatch".into());
        }
        let size = self.size(level)?;
        if size > self.max_bytes {
            return Err("Texture mip exceeds prefetch byte budget".into());
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Texture prefetch lock poisoned")?;
        loop {
            match state.responses.try_recv() {
                Ok((done, result)) => {
                    state.pending.remove(&done);
                    state.ready.insert(done, result);
                    state.order.push_back(done);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err("Texture prefetch worker stopped".into());
                }
            }
        }
        if let Some(result) = state.ready.remove(&level) {
            state.order.retain(|&key| key != level);
            state.reserved -= size;
            return result.map(Some);
        }
        if state.pending.contains(&level) {
            return Ok(None);
        }
        // Unclaimed completed reads may be discarded to make room for new demand.
        while state.pending.len() + state.ready.len() >= self.max_levels
            || state.reserved > self.max_bytes - size
        {
            let Some(old) = state.order.pop_front() else {
                return Ok(None);
            };
            state.ready.remove(&old);
            state.reserved -= self.size(old)?;
        }
        let job = Job {
            source: self.source.clone(),
            usage,
            dimensions: self.source.dimensions(),
            level,
            results: self.results.clone(),
        };
        match self
            .workers
            .jobs
            .as_ref()
            .ok_or("Texture prefetch stopped")?
            .try_send(job)
        {
            Ok(()) => {
                state.pending.insert(level);
                state.reserved += size;
                Ok(None)
            }
            Err(mpsc::TrySendError::Full(_)) => Ok(None),
            Err(mpsc::TrySendError::Disconnected(_)) => {
                Err("Texture prefetch worker stopped".into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn image() -> Texture {
        Texture::new(8, 8, [20, 40, 80, 255].repeat(64)).unwrap()
    }

    #[test]
    fn pool_can_be_released_from_its_worker() {
        struct HeldSource {
            _pool: Arc<TextureMipWorkers>,
            started: mpsc::Sender<()>,
            release: Mutex<mpsc::Receiver<()>>,
        }
        impl TextureMipSource for HeldSource {
            fn content_id(&self) -> u64 {
                1
            }
            fn dimensions(&self) -> (u32, u32) {
                (8, 8)
            }
            fn read_mip(&self, usage: TextureUsage, level: u8) -> Result<Texture, String> {
                self.started.send(()).unwrap();
                self.release.lock().unwrap().recv().unwrap();
                image().read_mip(usage, level)
            }
        }
        let pool = Arc::new(TextureMipWorkers::new(2, 4).unwrap());
        let weak = Arc::downgrade(&pool);
        let (started, wait_started) = mpsc::channel();
        let (release, wait_release) = mpsc::channel();
        let source = Arc::new(HeldSource {
            _pool: pool.clone(),
            started,
            release: Mutex::new(wait_release),
        });
        let prefetch = AsyncTextureMipSource::with_workers(
            source.clone(),
            TextureUsage::Data,
            1,
            256,
            pool.clone(),
        )
        .unwrap();
        assert!(prefetch
            .try_read_mip(TextureUsage::Data, 1)
            .unwrap()
            .is_none());
        wait_started.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(prefetch);
        drop(source);
        drop(pool);
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while weak.upgrade().is_some() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn shared_workers_isolate_provider_panics() {
        struct Panics;
        impl TextureMipSource for Panics {
            fn content_id(&self) -> u64 {
                1
            }
            fn dimensions(&self) -> (u32, u32) {
                (8, 8)
            }
            fn read_mip(&self, _: TextureUsage, _: u8) -> Result<Texture, String> {
                panic!("test provider")
            }
        }
        assert!(TextureMipWorkers::new(0, 1).is_err());
        assert!(TextureMipWorkers::new(1, 0).is_err());
        let workers = Arc::new(TextureMipWorkers::new(2, 4).unwrap());
        let bad = AsyncTextureMipSource::with_workers(
            Arc::new(Panics),
            TextureUsage::Data,
            1,
            256,
            workers.clone(),
        )
        .unwrap();
        let good = AsyncTextureMipSource::with_workers(
            Arc::new(image()),
            TextureUsage::Data,
            1,
            256,
            workers,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let (mut bad_done, mut good_done) = (false, false);
        while !bad_done || !good_done {
            if !bad_done {
                match bad.try_read_mip(TextureUsage::Data, 1) {
                    Err(error) => {
                        assert!(error.contains("panicked"));
                        bad_done = true;
                    }
                    Ok(None) => {}
                    Ok(Some(_)) => panic!("expected provider error"),
                }
            }
            if !good_done && good.try_read_mip(TextureUsage::Data, 1).unwrap().is_some() {
                good_done = true;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn prefetch_polls_without_blocking_and_respects_budgets() {
        let image = image();
        let source =
            AsyncTextureMipSource::new(Arc::new(image.clone()), TextureUsage::Color, 1, 64)
                .unwrap();
        assert!(source.try_read_mip(TextureUsage::Normal, 1).is_err());
        assert!(source.try_read_mip(TextureUsage::Color, 0).is_err());
        assert!(source.try_read_mip(TextureUsage::Color, 99).is_err());
        assert!(source
            .try_read_mip(TextureUsage::Color, 1)
            .unwrap()
            .is_none());
        let deadline = Instant::now() + Duration::from_secs(5);
        let result = loop {
            if let Some(result) = source.try_read_mip(TextureUsage::Color, 1).unwrap() {
                break result;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(result, image.mip_level(TextureUsage::Color, 1).unwrap());
        assert_eq!(source.read_mip(TextureUsage::Color, 3).unwrap().width(), 1);
    }

    #[test]
    fn stream_uses_fallback_while_prefetching() {
        use crate::{TextureMip, TextureMipStream};
        let image = image();
        let source = Arc::new(
            AsyncTextureMipSource::new(Arc::new(image.clone()), TextureUsage::Data, 2, 256)
                .unwrap(),
        );
        let mut stream = TextureMipStream::new(512);
        let root = stream
            .register_source(1, source, TextureUsage::Data)
            .unwrap()
            .key;
        let key = TextureMip {
            texture: 1,
            level: 0,
        };
        stream.begin_frame();
        stream.request(key, 1.);
        assert!(stream.update(1).is_empty());
        assert_eq!(stream.resolve(key).unwrap().0, root);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let uploads = stream.update(1);
            if let Some(upload) = uploads.first() {
                assert_eq!(upload.image, image);
                break;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        assert!(stream.take_errors().is_empty());
    }

    #[test]
    fn invalid_prefetch_configuration_is_rejected() {
        let image: Arc<dyn TextureMipSource> = Arc::new(image());
        assert!(AsyncTextureMipSource::new(image.clone(), TextureUsage::Data, 0, 4).is_err());
        assert!(AsyncTextureMipSource::new(image, TextureUsage::Data, 1, 0).is_err());
    }
}
