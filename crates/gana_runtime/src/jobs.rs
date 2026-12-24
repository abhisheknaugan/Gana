//! Bounded worker pool for independent CPU jobs.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, Mutex,
};
use std::thread::{self, JoinHandle};

type Work = Box<dyn FnOnce() + Send + 'static>;

#[derive(Clone)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum JobError {
    Cancelled,
    Panicked,
    Disconnected,
}

pub struct Job<T> {
    result: mpsc::Receiver<Result<T, JobError>>,
    token: CancelToken,
}

impl<T> Job<T> {
    /// Running jobs may observe cancellation through their token.
    pub fn cancel(&self) {
        self.token.0.store(true, Ordering::Release);
    }
    pub fn wait(self) -> Result<T, JobError> {
        self.result.recv().unwrap_or(Err(JobError::Disconnected))
    }

    /// Poll without blocking. An unfinished job is returned to the caller for later polling.
    pub fn try_wait(self) -> Result<Result<T, JobError>, Self> {
        match self.result.try_recv() {
            Ok(value) => Ok(value),
            Err(mpsc::TryRecvError::Empty) => Err(self),
            Err(mpsc::TryRecvError::Disconnected) => Ok(Err(JobError::Disconnected)),
        }
    }
}

pub struct JobPool {
    sender: Option<mpsc::SyncSender<Work>>,
    workers: Vec<JoinHandle<()>>,
}

impl JobPool {
    /// Queue capacity bounds pending work. Submission returns an error when full.
    pub fn new(workers: usize, capacity: usize) -> std::io::Result<Self> {
        if !(1..=64).contains(&workers) || capacity == 0 || capacity > 65536 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid job pool size",
            ));
        }
        let (sender, receiver) = mpsc::sync_channel::<Work>(capacity);
        let receiver = Arc::new(Mutex::new(receiver));
        let mut pool = Self {
            sender: Some(sender),
            workers: Vec::new(),
        };
        for index in 0..workers {
            let receiver = Arc::clone(&receiver);
            let worker = thread::Builder::new()
                .name(format!("gana-worker-{index}"))
                .spawn(move || loop {
                    let work = receiver.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    match work {
                        Ok(work) => work(),
                        Err(_) => break,
                    }
                })?;
            pool.workers.push(worker);
        }
        Ok(pool)
    }

    pub fn submit<T: Send + 'static>(
        &self,
        work: impl FnOnce(CancelToken) -> T + Send + 'static,
    ) -> Result<Job<T>, &'static str> {
        let token = CancelToken(Arc::new(AtomicBool::new(false)));
        let task_token = token.clone();
        let (sender, result) = mpsc::channel();
        let task = Box::new(move || {
            let value = if task_token.cancelled() {
                Err(JobError::Cancelled)
            } else {
                match catch_unwind(AssertUnwindSafe(|| work(task_token.clone()))) {
                    Ok(_) if task_token.cancelled() => Err(JobError::Cancelled),
                    Ok(value) => Ok(value),
                    Err(_) => Err(JobError::Panicked),
                }
            };
            let _ = sender.send(value);
        });
        self.sender
            .as_ref()
            .ok_or("pool closed")?
            .try_send(task)
            .map_err(|e| match e {
                mpsc::TrySendError::Full(_) => "job queue full",
                mpsc::TrySendError::Disconnected(_) => "pool closed",
            })?;
        Ok(Job { result, token })
    }
}

impl Drop for JobPool {
    fn drop(&mut self) {
        self.sender.take();
        for worker in self.workers.drain(..) {
            if worker.thread().id() != thread::current().id() {
                let _ = worker.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polling_preserves_unfinished_jobs() {
        let pool = JobPool::new(1, 2).unwrap();
        let (release, wait) = mpsc::channel();
        let job = pool
            .submit(move |_| {
                wait.recv().unwrap();
                42
            })
            .unwrap();
        let job = match job.try_wait() {
            Err(job) => job,
            Ok(_) => panic!("job finished early"),
        };
        release.send(()).unwrap();
        assert_eq!(job.wait(), Ok(42));
    }

    #[test]
    fn jobs_return_results_and_workers_survive_panics() {
        let pool = JobPool::new(2, 8).unwrap();
        assert_eq!(pool.submit(|_| 21 * 2).unwrap().wait(), Ok(42));
        let panic = pool.submit::<()>(|_| panic!("test panic")).unwrap();
        assert_eq!(panic.wait(), Err(JobError::Panicked));
        assert_eq!(pool.submit(|_| 7).unwrap().wait(), Ok(7));
    }

    #[test]
    fn queued_jobs_can_be_cancelled_and_queue_is_bounded() {
        let pool = JobPool::new(1, 1).unwrap();
        let (started, start) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let first = pool
            .submit(move |_| {
                started.send(()).unwrap();
                released.recv().unwrap();
            })
            .unwrap();
        start.recv().unwrap();
        let second = pool.submit(|_| 1).unwrap();
        second.cancel();
        assert!(pool.submit(|_| 2).is_err());
        release.send(()).unwrap();
        assert_eq!(first.wait(), Ok(()));
        assert_eq!(second.wait(), Err(JobError::Cancelled));
    }

    #[test]
    fn running_jobs_resolve_as_cancelled_after_cooperative_stop() {
        let pool = JobPool::new(1, 1).unwrap();
        let (started, start) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let job = pool
            .submit(move |token| {
                started.send(()).unwrap();
                released.recv().unwrap();
                token.cancelled()
            })
            .unwrap();
        start.recv().unwrap();
        job.cancel();
        release.send(()).unwrap();
        assert_eq!(job.wait(), Err(JobError::Cancelled));
    }

    #[test]
    fn dropping_pool_drains_queued_jobs_before_returning() {
        use std::sync::atomic::AtomicUsize;

        let pool = JobPool::new(1, 4).unwrap();
        let completed = Arc::new(AtomicUsize::new(0));
        for _ in 0..4 {
            let completed = Arc::clone(&completed);
            pool.submit(move |_| completed.fetch_add(1, Ordering::Relaxed))
                .unwrap();
        }
        drop(pool);
        assert_eq!(completed.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn rejects_invalid_sizes() {
        assert!(JobPool::new(0, 1).is_err());
        assert!(JobPool::new(1, 0).is_err());
    }
}
