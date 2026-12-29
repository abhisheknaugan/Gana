//! Background page reads with render-thread residency and upload ownership.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::thread::{self, JoinHandle};

struct ReadJob {
    page: TexturePage,
    tile: u32,
    usage: TextureUsage,
    source: Arc<dyn VirtualTextureSource>,
    cancelled: Arc<AtomicBool>,
    obsolete: Arc<AtomicBool>,
}

struct ReadResult {
    page: TexturePage,
    usage: TextureUsage,
    cancelled: Arc<AtomicBool>,
    obsolete: Arc<AtomicBool>,
    image: Result<Texture, String>,
}

/// Reads pages on one background worker. Scheduling and polling never wait for IO.
/// GPU uploads and page-table changes remain owned by the calling render thread.
pub struct AsyncVirtualTextureStreamer {
    stream: VirtualTextureStreamer,
    registrations: BTreeMap<u64, Arc<AtomicBool>>,
    in_flight: BTreeMap<TexturePage, Arc<AtomicBool>>,
    ready: BTreeMap<TexturePage, (TextureUsage, Texture)>,
    max_in_flight: usize,
    jobs: Option<SyncSender<ReadJob>>,
    results: Option<Receiver<ReadResult>>,
    worker: Option<JoinHandle<()>>,
}

impl AsyncVirtualTextureStreamer {
    /// Prime the initial root pages before any asynchronous requests are issued.
    pub(super) fn prime_roots_until(
        &mut self,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<VirtualPageUpload>, String> {
        if !self.in_flight.is_empty() || !self.ready.is_empty() || self.stream.cache.frame != 0 {
            return Err("Virtual roots must be primed before the first frame".into());
        }
        let uploads = self
            .stream
            .update_until(self.registrations.len(), &mut cancelled);
        if cancelled() {
            return Err("Virtual texture preparation cancelled".into());
        }
        if uploads.len() != self.registrations.len() {
            return Err(format!(
                "Cannot load all virtual texture roots: {:?}",
                self.stream.errors()
            ));
        }
        Ok(uploads)
    }
    pub fn new(slots: usize, max_in_flight: usize) -> Result<Self, String> {
        let stream = VirtualTextureStreamer::new(slots).ok_or("Invalid virtual slots")?;
        if max_in_flight == 0 || max_in_flight > 65536 {
            return Err("Invalid virtual read queue capacity".into());
        }
        let (job_tx, job_rx) = mpsc::sync_channel::<ReadJob>(max_in_flight);
        let (result_tx, result_rx) = mpsc::sync_channel::<ReadResult>(max_in_flight);
        let worker = thread::Builder::new()
            .name("gana-virtual-pages".into())
            .spawn(move || {
                while let Ok(job) = job_rx.recv() {
                    if job.cancelled.load(Ordering::Acquire) || job.obsolete.load(Ordering::Acquire)
                    {
                        continue;
                    }
                    let image = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        read_checked_page(job.source.as_ref(), job.page, job.tile)
                    }))
                    .unwrap_or_else(|_| Err("Virtual page source panicked".into()));
                    if job.cancelled.load(Ordering::Acquire) || job.obsolete.load(Ordering::Acquire)
                    {
                        continue;
                    }
                    if result_tx
                        .send(ReadResult {
                            page: job.page,
                            usage: job.usage,
                            cancelled: job.cancelled,
                            obsolete: job.obsolete,
                            image,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|e| format!("Cannot start virtual page worker: {e}"))?;
        Ok(Self {
            stream,
            registrations: BTreeMap::new(),
            in_flight: BTreeMap::new(),
            ready: BTreeMap::new(),
            max_in_flight,
            jobs: Some(job_tx),
            results: Some(result_rx),
            worker: Some(worker),
        })
    }

    pub fn register(&mut self, id: u64, source: Arc<dyn VirtualTextureSource>) -> bool {
        if !self.stream.register(id, source) {
            return false;
        }
        self.registrations
            .insert(id, Arc::new(AtomicBool::new(false)));
        true
    }

    pub fn begin_frame(&mut self) {
        self.stream.begin_frame();
    }

    pub fn request(&mut self, page: TexturePage, priority: f32) -> bool {
        self.stream.request(page, priority)
    }

    /// Replace the camera's pending requests while retaining reusable reads.
    /// Resident pages are touched by requesting their ancestors as usual.
    pub(crate) fn replace_requests(
        &mut self,
        requests: &[(TexturePage, f32)],
        visible: &[TexturePage],
    ) {
        self.stream.cache.requested.clear();
        self.stream.cache.priorities.clear();
        for &(page, priority) in requests {
            self.stream.request(page, priority);
        }
        for &page in visible {
            self.stream.cache.touch_resident(page);
        }
        // Completed reads outside the new view no longer occupy queue slots.
        let requested = &self.stream.cache.requested;
        self.ready.retain(|page, _| {
            let keep = requested.contains(page);
            if !keep {
                self.in_flight.remove(page);
            }
            keep
        });
        self.in_flight.retain(|page, token| {
            let keep = requested.contains(page);
            if !keep {
                token.store(true, Ordering::Release);
            }
            keep
        });
    }

    /// Queue up to `limit` reads in current priority order. A full queue returns
    /// immediately. Call `poll` each frame to release completed read capacity.
    pub fn schedule(&mut self, limit: usize) -> Result<usize, String> {
        let jobs = self.jobs.as_ref().ok_or("Virtual page worker stopped")?;
        let mut count = 0;
        for page in self.stream.cache.pending_prioritized(usize::MAX) {
            if count == limit
                || self.in_flight.len() >= self.max_in_flight
                || !self.stream.cache.can_install()
            {
                break;
            }
            if self.in_flight.contains_key(&page) || self.stream.errors.contains_key(&page) {
                continue;
            }
            let source = &self.stream.sources[&page.texture];
            let obsolete = Arc::new(AtomicBool::new(false));
            let job = ReadJob {
                page,
                tile: self.stream.cache.textures[&page.texture].tile,
                usage: source.usage(),
                source: Arc::clone(source),
                cancelled: Arc::clone(&self.registrations[&page.texture]),
                obsolete: Arc::clone(&obsolete),
            };
            match jobs.try_send(job) {
                Ok(()) => {
                    self.in_flight.insert(page, obsolete);
                    count += 1;
                }
                Err(TrySendError::Full(_)) => break,
                Err(TrySendError::Disconnected(_)) => {
                    return Err("Virtual page worker stopped".into())
                }
            }
        }
        Ok(count)
    }

    /// Collect completed reads and install at most `limit` pages in the CPU
    /// cache. The caller must upload each returned page or call `invalidate`.
    pub fn poll(&mut self, limit: usize) -> Vec<VirtualPageUpload> {
        if let Some(results) = &self.results {
            loop {
                match results.try_recv() {
                    Ok(result) => {
                        if result.cancelled.load(Ordering::Acquire)
                            || result.obsolete.load(Ordering::Acquire)
                        {
                            continue;
                        }
                        if !self.stream.cache.requested.contains(&result.page) {
                            self.in_flight.remove(&result.page);
                            continue;
                        }
                        match result.image {
                            Ok(image) => {
                                self.ready.insert(result.page, (result.usage, image));
                            }
                            Err(error) => {
                                self.in_flight.remove(&result.page);
                                self.stream.errors.insert(result.page, error);
                            }
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        for page in self
                            .in_flight
                            .keys()
                            .filter(|p| !self.ready.contains_key(p))
                        {
                            self.stream
                                .errors
                                .insert(*page, "Virtual page worker stopped".into());
                        }
                        self.in_flight.retain(|p, _| self.ready.contains_key(p));
                        break;
                    }
                }
            }
        }
        let mut uploads = Vec::new();
        for page in self.stream.cache.pending_prioritized(usize::MAX) {
            if uploads.len() == limit || !self.stream.cache.can_install() {
                break;
            }
            if self.ready.contains_key(&page) {
                if let Some(install) = self.stream.cache.install(page) {
                    let (usage, image) = self.ready.remove(&page).expect("checked ready page");
                    self.in_flight.remove(&page);
                    uploads.push(VirtualPageUpload {
                        page,
                        install,
                        usage,
                        image,
                    });
                }
            }
        }
        uploads
    }

    pub fn resolve(&self, page: TexturePage) -> Option<(TexturePage, usize)> {
        self.stream.resolve(page)
    }

    pub fn page_table(&self, id: u64, max_texels: usize) -> Result<VirtualPageTable, String> {
        self.stream.page_table(id, max_texels)
    }

    pub(super) fn page_table_until(
        &self,
        id: u64,
        max_texels: usize,
        cancelled: impl FnMut() -> bool,
    ) -> Result<VirtualPageTable, String> {
        self.stream.page_table_until(id, max_texels, cancelled)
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

    pub fn invalidate(&mut self, page: TexturePage) -> Option<usize> {
        self.stream.invalidate(page)
    }

    /// Cancel queued reads for this registration. An active source read may
    /// finish later, but its result is discarded even if the ID is reused.
    pub fn unregister(&mut self, id: u64) -> Vec<usize> {
        if let Some(token) = self.registrations.remove(&id) {
            token.store(true, Ordering::Release);
        }
        self.in_flight.retain(|p, token| {
            if p.texture == id {
                token.store(true, Ordering::Release);
                false
            } else {
                true
            }
        });
        self.ready.retain(|p, _| p.texture != id);
        self.stream.unregister(id)
    }

    fn disconnect(&mut self) {
        for token in self.registrations.values() {
            token.store(true, Ordering::Release);
        }
        self.jobs.take();
        self.results.take();
    }

    /// Stop and join the worker. This can wait for an active source read.
    pub fn shutdown(mut self) -> Result<(), String> {
        self.disconnect();
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| "Virtual page worker panicked".to_string())?;
        }
        Ok(())
    }
}

impl Drop for AsyncVirtualTextureStreamer {
    fn drop(&mut self) {
        // A source may be blocked in IO. Dropping the handle never stalls rendering.
        self.disconnect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::{mpsc::Sender, Mutex};
    use std::time::{Duration, Instant};

    struct Source {
        color: u8,
        gate: Option<(Sender<()>, Mutex<Receiver<()>>)>,
        fail_at: Option<usize>,
        panic_at: Option<usize>,
        reads: AtomicUsize,
    }

    impl VirtualTextureSource for Source {
        fn dimensions(&self) -> (u32, u32, u32) {
            (64, 64, 32)
        }
        fn usage(&self) -> TextureUsage {
            TextureUsage::Data
        }
        fn read_page(&self, _: u8, _: u32, _: u32) -> Result<Texture, String> {
            let read = self.reads.fetch_add(1, Ordering::SeqCst);
            assert_ne!(self.panic_at, Some(read), "Source failure");
            if let Some((started, release)) = &self.gate {
                started.send(()).unwrap();
                release.lock().unwrap().recv().unwrap();
            }
            if self.fail_at == Some(read) {
                return Texture::new(4, 4, vec![0; 4 * 4 * 4]);
            }
            Texture::new(32, 32, [self.color, 0, 0, 255].repeat(32 * 32))
        }
    }

    fn source(color: u8, fail_first: bool) -> Source {
        Source {
            color,
            gate: None,
            fail_at: fail_first.then_some(0),
            panic_at: None,
            reads: AtomicUsize::new(0),
        }
    }

    fn wait_until(mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition() {
            assert!(
                Instant::now() < deadline,
                "Timed out waiting for virtual worker"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn cancelled_reads_cannot_install_after_id_reuse() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let old = Source {
            gate: Some((started_tx, Mutex::new(release_rx))),
            ..source(12, false)
        };
        let mut stream = AsyncVirtualTextureStreamer::new(4, 1).unwrap();
        assert!(stream.register(1, Arc::new(old)));
        stream.begin_frame();
        assert_eq!(stream.schedule(10).unwrap(), 1);
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(stream.poll(10).is_empty());
        assert_eq!(stream.schedule(10).unwrap(), 0);
        assert!(stream.unregister(1).is_empty());
        assert!(stream.register(1, Arc::new(source(99, false))));
        assert_eq!(stream.schedule(1).unwrap(), 1);
        release_tx.send(()).unwrap();
        let mut uploads = Vec::new();
        wait_until(|| {
            uploads.extend(stream.poll(1));
            !uploads.is_empty()
        });
        assert_eq!(uploads.len(), 1);
        assert_eq!(uploads[0].image.pixels()[0], 99);
        assert_eq!(uploads[0].usage, TextureUsage::Data);
        stream.shutdown().unwrap();
    }

    #[test]
    fn invalid_pages_can_be_retried_without_installing() {
        let mut stream = AsyncVirtualTextureStreamer::new(4, 2).unwrap();
        assert!(stream.register(1, Arc::new(source(42, true))));
        stream.begin_frame();
        let root = TexturePage {
            texture: 1,
            mip: 1,
            x: 0,
            y: 0,
        };
        assert_eq!(stream.schedule(1).unwrap(), 1);
        wait_until(|| {
            assert!(stream.poll(1).is_empty());
            stream.errors().contains_key(&root)
        });
        assert!(stream.resolve(root).is_none());
        assert_eq!(stream.schedule(1).unwrap(), 0);
        assert!(stream.retry(root));
        assert_eq!(stream.schedule(1).unwrap(), 1);
        let mut uploads = Vec::new();
        wait_until(|| {
            uploads.extend(stream.poll(1));
            !uploads.is_empty()
        });
        assert_eq!(uploads[0].page, root);
        assert!(stream.resolve(root).is_some());
        assert_eq!(stream.invalidate(root), Some(uploads[0].install.slot));
        stream.shutdown().unwrap();
    }

    #[test]
    fn failed_fine_read_keeps_resident_ancestor() {
        let mut stream = AsyncVirtualTextureStreamer::new(4, 2).unwrap();
        let source = Source {
            fail_at: Some(1),
            ..source(42, false)
        };
        assert!(stream.register(1, Arc::new(source)));
        stream.begin_frame();
        let root = TexturePage {
            texture: 1,
            mip: 1,
            x: 0,
            y: 0,
        };
        let fine = TexturePage {
            texture: 1,
            mip: 0,
            x: 1,
            y: 1,
        };
        assert_eq!(stream.schedule(1).unwrap(), 1);
        wait_until(|| !stream.poll(1).is_empty());
        assert!(stream.request(fine, 1.));
        assert_eq!(stream.schedule(1).unwrap(), 1);
        wait_until(|| {
            assert!(stream.poll(1).is_empty());
            stream.errors().contains_key(&fine)
        });
        assert_eq!(stream.resolve(fine).unwrap().0, root);
        assert!(stream.retry(fine));
        assert_eq!(stream.schedule(1).unwrap(), 1);
        wait_until(|| !stream.poll(1).is_empty());
        assert_eq!(stream.resolve(fine).unwrap().0, fine);
        stream.shutdown().unwrap();
    }

    #[test]
    fn invalid_queue_configuration_is_rejected() {
        assert!(AsyncVirtualTextureStreamer::new(0, 1).is_err());
        assert!(AsyncVirtualTextureStreamer::new(1, 0).is_err());
        assert!(AsyncVirtualTextureStreamer::new(1, 65537).is_err());
    }

    #[test]
    fn camera_change_discards_stale_reads_without_losing_queue_capacity() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let source = Source {
            gate: Some((started_tx, Mutex::new(release_rx))),
            ..source(42, false)
        };
        let mut stream = AsyncVirtualTextureStreamer::new(4, 1).unwrap();
        assert!(stream.register(1, Arc::new(source)));
        stream.begin_frame();
        assert_eq!(stream.schedule(1).unwrap(), 1);
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        release_tx.send(()).unwrap();
        wait_until(|| !stream.poll(1).is_empty());
        let old = TexturePage {
            texture: 1,
            mip: 0,
            x: 0,
            y: 0,
        };
        let new = TexturePage { x: 1, y: 1, ..old };
        stream.replace_requests(&[(old, 1.)], &[old]);
        assert_eq!(stream.schedule(1).unwrap(), 1);
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        stream.begin_frame();
        stream.replace_requests(&[(new, 2.)], &[new]);
        release_tx.send(()).unwrap();
        wait_until(|| {
            assert!(stream.poll(1).is_empty());
            stream.in_flight.is_empty()
        });
        assert_ne!(stream.resolve(old).unwrap().0, old);
        assert_eq!(stream.schedule(1).unwrap(), 1);
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        release_tx.send(()).unwrap();
        let mut uploads = Vec::new();
        wait_until(|| {
            uploads.extend(stream.poll(1));
            !uploads.is_empty()
        });
        assert_eq!(uploads[0].page, new);
        stream.shutdown().unwrap();
    }

    #[test]
    fn camera_change_skips_obsolete_queued_reads() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let source = Arc::new(Source {
            gate: Some((started_tx, Mutex::new(release_rx))),
            ..source(42, false)
        });
        let mut stream = AsyncVirtualTextureStreamer::new(5, 2).unwrap();
        assert!(stream.register(1, source.clone()));
        stream.begin_frame();
        assert_eq!(stream.schedule(1).unwrap(), 1);
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        release_tx.send(()).unwrap();
        wait_until(|| !stream.poll(1).is_empty());
        let a = TexturePage {
            texture: 1,
            mip: 0,
            x: 0,
            y: 0,
        };
        let b = TexturePage { x: 1, ..a };
        let c = TexturePage { y: 1, ..b };
        stream.replace_requests(&[(a, 2.), (b, 1.)], &[a, b]);
        assert_eq!(stream.schedule(2).unwrap(), 2);
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        stream.begin_frame();
        stream.replace_requests(&[(c, 1.)], &[c]);
        release_tx.send(()).unwrap();
        wait_until(|| stream.schedule(1).unwrap() == 1);
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        release_tx.send(()).unwrap();
        let mut uploads = Vec::new();
        wait_until(|| {
            uploads.extend(stream.poll(1));
            !uploads.is_empty()
        });
        assert_eq!(uploads[0].page, c);
        assert_eq!(source.reads.load(Ordering::SeqCst), 3);
        stream.shutdown().unwrap();
    }

    #[test]
    fn panicking_source_does_not_stop_the_worker() {
        let mut stream = AsyncVirtualTextureStreamer::new(4, 1).unwrap();
        let source = Source {
            panic_at: Some(0),
            ..source(42, false)
        };
        assert!(stream.register(1, Arc::new(source)));
        stream.begin_frame();
        let root = TexturePage {
            texture: 1,
            mip: 1,
            x: 0,
            y: 0,
        };
        assert_eq!(stream.schedule(1).unwrap(), 1);
        wait_until(|| {
            assert!(stream.poll(1).is_empty());
            stream.errors().contains_key(&root)
        });
        assert_eq!(stream.errors()[&root], "Virtual page source panicked");
        assert!(stream.retry(root));
        assert_eq!(stream.schedule(1).unwrap(), 1);
        wait_until(|| !stream.poll(1).is_empty());
        stream.shutdown().unwrap();
    }
}
