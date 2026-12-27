//! Opt-in frame capture with asynchronous GPU results.
use crate::gl;
use gana_runtime::GlFrameTimer;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

pub(crate) struct FrameProfile {
    timer: GlFrameTimer,
    target: usize,
    cpu: Vec<u64>,
    gpu: BTreeMap<u64, u64>,
    start: Option<Instant>,
    querying: bool,
}

impl FrameProfile {
    /// The current GL context must outlive the profile.
    pub(crate) unsafe fn new(target: Option<usize>) -> Result<Option<Self>, String> {
        let Some(target) = target else {
            return Ok(None);
        };
        let api = unsafe { gl::frame_timer_api()? };
        let timer = unsafe { GlFrameTimer::new(api)? };
        Ok(Some(Self {
            timer,
            target,
            cpu: Vec::with_capacity(target),
            gpu: BTreeMap::new(),
            start: None,
            querying: false,
        }))
    }

    fn poll(&mut self) -> Result<(), String> {
        self.gpu.extend(self.timer.poll()?);
        Ok(())
    }

    pub(crate) fn begin(&mut self) -> Result<(), String> {
        self.poll()?;
        if self.start.is_some() || self.cpu.len() >= self.target {
            return Err("Invalid frame profile state".into());
        }
        self.querying = self.timer.begin(self.cpu.len() as u64)?;
        self.start = Some(Instant::now());
        Ok(())
    }

    pub(crate) fn end(&mut self) -> Result<(), String> {
        let start = self.start.take().ok_or("Frame profile was not started")?;
        self.cpu
            .push(start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64);
        if self.querying {
            self.timer.end()?;
        }
        self.querying = false;
        Ok(())
    }

    pub(crate) fn complete(&self) -> bool {
        self.cpu.len() >= self.target
    }

    /// Call after presentation. Wait briefly for outstanding queries without
    /// forcing a GPU finish. Missing samples remain blank in the CSV.
    pub(crate) fn report(&mut self) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_millis(500);
        while self.timer.pending() != 0 && Instant::now() < deadline {
            self.poll()?;
            if self.timer.pending() != 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.poll()?;
        println!("frame,cpu_render_ns,gpu_render_ns");
        for (frame, cpu) in self.cpu.iter().enumerate() {
            let gpu = self
                .gpu
                .get(&(frame as u64))
                .map_or(String::new(), u64::to_string);
            println!("{frame},{cpu},{gpu}");
        }
        let summary = |values: &mut Vec<u64>| {
            values.sort_unstable();
            let p = |n: usize| {
                values
                    .get((values.len() * n).div_ceil(100).saturating_sub(1))
                    .copied()
                    .unwrap_or(0)
            };
            (p(50), p(95), p(99), values.last().copied().unwrap_or(0))
        };
        let cpu = summary(&mut self.cpu.clone());
        let gpu = summary(&mut self.gpu.values().copied().collect());
        eprintln!(
            "Frame profile ns p50/p95/p99/max: CPU {cpu:?}, GPU {gpu:?}, GPU samples {}/{}",
            self.gpu.len(),
            self.cpu.len()
        );
        Ok(())
    }
}
