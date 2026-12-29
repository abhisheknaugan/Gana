use crate::{StreamAction, StreamRequest};
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq)]
pub enum LoadOutcome<T> {
    Loaded(T),
    Failed(String),
    Cancelled,
}

#[derive(Debug, PartialEq)]
pub struct LoadResult<T> {
    pub request: StreamRequest,
    pub outcome: LoadOutcome<T>,
    /// Queue and worker time for jobs that started. Cancelled queued jobs have none.
    pub timing: Option<LoadTiming>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadTiming {
    pub queue: Duration,
    pub work: Duration,
}

struct Job {
    request: StreamRequest,
    cancelled: Arc<AtomicBool>,
    submitted: Instant,
}

/// A bounded background worker for loading cell payloads. The caller installs results.
pub struct WorldLoader<T> {
    sender: Option<mpsc::Sender<Job>>,
    results: mpsc::Receiver<LoadResult<T>>,
    pending: BTreeMap<u64, Arc<AtomicBool>>,
    stop: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
    capacity: usize,
}

impl<T: Send + 'static> WorldLoader<T> {
    /// Outstanding requests, including completed results not yet polled.
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Cancelled work occupies a slot until its result has been polled.
    pub fn has_capacity(&self) -> bool {
        self.pending.len() < self.capacity
    }

    pub fn new(
        capacity: usize,
        mut load: impl FnMut(StreamRequest) -> Result<T, String> + Send + 'static,
    ) -> Result<Self, String> {
        Self::new_cancellable(capacity, move |request, _| load(request))
    }

    /// The loader may check cancellation between blocking operations. A single
    /// operation already in progress is allowed to finish before cancellation.
    pub fn new_cancellable(
        capacity: usize,
        load: impl FnMut(StreamRequest, &dyn Fn() -> bool) -> Result<T, String> + Send + 'static,
    ) -> Result<Self, String> {
        let mut load = Some(load);
        Self::with_worker_factory(capacity, 1, |_| load.take().unwrap())
    }

    /// Run independent loads concurrently. Each worker owns its factory-created
    /// state, so mutable caches can be isolated when appropriate.
    pub fn with_worker_factory<F>(
        capacity: usize,
        workers: usize,
        mut factory: impl FnMut(usize) -> F,
    ) -> Result<Self, String>
    where
        F: FnMut(StreamRequest, &dyn Fn() -> bool) -> Result<T, String> + Send + 'static,
    {
        if capacity == 0 || workers == 0 || workers > capacity {
            return Err("Invalid world loader capacity or worker count".into());
        }
        // The pending map enforces capacity without allocating a fixed queue
        // proportional to the configured maximum.
        let (sender, jobs) = mpsc::channel::<Job>();
        let jobs = Arc::new(Mutex::new(jobs));
        let (completed, results) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let mut handles = Vec::new();
        for index in 0..workers {
            let stopped = Arc::clone(&stop);
            let jobs = Arc::clone(&jobs);
            let completed = completed.clone();
            let mut load = factory(index);
            let worker = thread::Builder::new()
                .name(format!("gana-world-loader-{index}"))
                .spawn(move || {
                    loop {
                        // Release the receiver lock before performing IO or decoding.
                        let job = match jobs.lock() {
                            Ok(receiver) => receiver.recv(),
                            Err(_) => break,
                        };
                        let Ok(job) = job else { break };
                        let cancelled = || {
                            stopped.load(Ordering::Acquire) || job.cancelled.load(Ordering::Acquire)
                        };
                        let mut timing = None;
                        let outcome = if cancelled() {
                            LoadOutcome::Cancelled
                        } else {
                            let start = Instant::now();
                            let result =
                                catch_unwind(AssertUnwindSafe(|| load(job.request, &cancelled)));
                            timing = Some(LoadTiming {
                                queue: start.duration_since(job.submitted),
                                work: start.elapsed(),
                            });
                            if cancelled() {
                                LoadOutcome::Cancelled
                            } else {
                                match result {
                                    Ok(Ok(payload)) => LoadOutcome::Loaded(payload),
                                    Ok(Err(error)) => LoadOutcome::Failed(error),
                                    Err(_) => LoadOutcome::Failed("World loader panicked".into()),
                                }
                            }
                        };
                        if completed
                            .send(LoadResult {
                                request: job.request,
                                outcome,
                                timing,
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                });
            match worker {
                Ok(worker) => handles.push(worker),
                Err(error) => {
                    stop.store(true, Ordering::Release);
                    drop(sender);
                    for worker in handles {
                        let _ = worker.join();
                    }
                    return Err(error.to_string());
                }
            }
        }
        Ok(Self {
            sender: Some(sender),
            results,
            pending: BTreeMap::new(),
            stop,
            workers: handles,
            capacity,
        })
    }

    /// Capacity includes completed results until they are polled.
    pub fn submit(&mut self, request: StreamRequest) -> Result<(), String> {
        if request.action != StreamAction::Load
            || request.ticket == 0
            || self.pending.contains_key(&request.ticket)
        {
            return Err("Invalid or duplicate world load request".into());
        }
        if self.pending.len() >= self.capacity {
            return Err("World loader is full".into());
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        self.sender
            .as_ref()
            .ok_or("World loader is closed")?
            .send(Job {
                request,
                cancelled: Arc::clone(&cancelled),
                submitted: Instant::now(),
            })
            .map_err(|e| e.to_string())?;
        self.pending.insert(request.ticket, cancelled);
        Ok(())
    }

    /// Cancellation is cooperative. A running IO call may finish before its payload is discarded.
    pub fn cancel(&mut self, ticket: u64) -> bool {
        if let Some(flag) = self.pending.get(&ticket) {
            flag.store(true, Ordering::Release);
            true
        } else {
            false
        }
    }

    pub fn poll(&mut self) -> Option<LoadResult<T>> {
        let mut result = self.results.try_recv().ok()?;
        if let Some(flag) = self.pending.remove(&result.request.ticket) {
            if flag.load(Ordering::Acquire) {
                result.outcome = LoadOutcome::Cancelled;
            }
        }
        Some(result)
    }

    /// Wait for the current IO call to finish. Do not call on a latency-sensitive thread.
    pub fn shutdown(mut self) -> Result<(), String> {
        self.stop.store(true, Ordering::Release);
        self.sender.take();
        let mut failed = false;
        for worker in self.workers.drain(..) {
            failed |= worker.join().is_err();
        }
        if failed {
            Err("World worker stopped unexpectedly".into())
        } else {
            Ok(())
        }
    }
}

impl<T> Drop for WorldLoader<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.sender.take();
        // Dropping the handle detaches a potentially blocked IO call.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::CellCoord;
    use std::time::{Duration, Instant};

    fn request(ticket: u64) -> StreamRequest {
        StreamRequest {
            cell: CellCoord {
                x: ticket as i32,
                z: 0,
            },
            ticket,
            action: StreamAction::Load,
        }
    }

    #[test]
    fn large_capacity_does_not_preallocate_a_fixed_queue() {
        let mut loader = WorldLoader::new(usize::MAX, |r| Ok(r.ticket)).unwrap();
        loader.submit(request(1)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(result) = loader.poll() {
                assert_eq!(result.outcome, LoadOutcome::Loaded(1));
                break;
            }
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        loader.shutdown().unwrap();
        assert!(WorldLoader::<u64>::new(0, |r| Ok(r.ticket)).is_err());
    }

    #[test]
    fn workers_load_concurrently_and_preserve_cancellation() {
        let (started, wait_start) = mpsc::channel();
        let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let mut loader = WorldLoader::with_worker_factory(3, 2, |_| {
            let started = started.clone();
            let gate = Arc::clone(&gate);
            move |request: StreamRequest, _: &dyn Fn() -> bool| {
                started.send(request.ticket).unwrap();
                let (lock, signal) = &*gate;
                let _guard = signal
                    .wait_while(lock.lock().unwrap(), |open| !*open)
                    .unwrap();
                Ok(request.ticket)
            }
        })
        .unwrap();
        loader.submit(request(1)).unwrap();
        loader.submit(request(2)).unwrap();
        let first = wait_start.recv_timeout(Duration::from_secs(2));
        let second = wait_start.recv_timeout(Duration::from_secs(2));
        loader.cancel(1);
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        assert!(first.is_ok() && second.is_ok());
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut results = BTreeMap::new();
        while results.len() < 2 {
            if let Some(result) = loader.poll() {
                results.insert(result.request.ticket, result.outcome);
            } else {
                assert!(Instant::now() < deadline);
                thread::yield_now();
            }
        }
        assert_eq!(results[&1], LoadOutcome::Cancelled);
        assert_eq!(results[&2], LoadOutcome::Loaded(2));
        loader.shutdown().unwrap();
        assert!(WorldLoader::<u64>::with_worker_factory(1, 2, |_| |r, _| Ok(r.ticket)).is_err());
    }

    #[test]
    fn background_loader_bounds_work_and_discards_cancelled_results() {
        let (started, wait_start) = mpsc::channel();
        let (release, wait_release) = mpsc::channel();
        let mut loader = WorldLoader::new(1, move |r| {
            started.send(()).unwrap();
            wait_release.recv().unwrap();
            Ok(r.ticket)
        })
        .unwrap();
        loader.submit(request(1)).unwrap();
        wait_start.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(loader.submit(request(2)).is_err());
        assert!(loader.cancel(1));
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let result = loop {
            if let Some(result) = loader.poll() {
                break result;
            }
            assert!(Instant::now() < deadline);
            thread::yield_now();
        };
        assert_eq!(result.outcome, LoadOutcome::Cancelled);
        assert!(result.timing.is_some());
        loader.shutdown().unwrap();
    }

    #[test]
    fn loader_rejects_unloads_and_survives_loader_errors() {
        let mut loader =
            WorldLoader::<u64>::new(2, |r| Err(format!("missing {}", r.ticket))).unwrap();
        let mut invalid = request(1);
        invalid.action = StreamAction::Unload;
        assert!(loader.submit(invalid).is_err());
        loader.submit(request(2)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(result) = loader.poll() {
                assert_eq!(result.outcome, LoadOutcome::Failed("missing 2".into()));
                assert!(result.timing.is_some());
                break;
            }
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        loader.shutdown().unwrap();
    }

    #[test]
    fn cancellable_work_can_stop_between_operations() {
        let (started, wait_start) = mpsc::channel();
        let (release, wait_release) = mpsc::channel();
        let (stopped, wait_stop) = mpsc::channel();
        let mut loader = WorldLoader::new_cancellable(1, move |_, cancelled| {
            started.send(()).unwrap();
            wait_release.recv().unwrap();
            if cancelled() {
                stopped.send(()).unwrap();
                return Err("Cancelled between operations".into());
            }
            Ok(1u64)
        })
        .unwrap();
        loader.submit(request(1)).unwrap();
        wait_start.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(loader.cancel(1));
        release.send(()).unwrap();
        wait_stop.recv_timeout(Duration::from_secs(2)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(result) = loader.poll() {
                assert_eq!(result.outcome, LoadOutcome::Cancelled);
                break;
            }
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        loader.shutdown().unwrap();
    }
}
