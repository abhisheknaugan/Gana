//! Opt-in frame capture with asynchronous GPU results.
use crate::gl;
use crate::pass_timer::PassTimer;
use gana_runtime::{
    GlFrameTimer, GlTextureMemory, GlTransferCapture, GlTransferStats, GlVegetationFrame,
    GlVirtualTextureFrame, GlVirtualTextureMemory, WorldStreamMetrics,
};
use std::{
    collections::BTreeMap,
    ffi::CStr,
    time::{Duration, Instant},
};

pub(crate) struct FrameProfile {
    timer: GlFrameTimer,
    target: usize,
    cpu: Vec<u64>,
    wall: Vec<u64>,
    residency: Vec<u64>,
    shadow: Vec<u64>,
    shadow_ns: u64,
    shadow_timer: Option<PassTimer>,
    shadow_gpu: BTreeMap<u64, u64>,
    vegetation_cpu: Vec<u64>,
    vegetation_ns: u64,
    vegetation_timer: Option<PassTimer>,
    vegetation_gpu: BTreeMap<u64, u64>,
    vegetation_work: Vec<VegetationWork>,
    current_vegetation: VegetationWork,
    virtual_work: Vec<Option<(GlVirtualTextureFrame, GlVirtualTextureMemory)>>,
    current_virtual: Option<(GlVirtualTextureFrame, GlVirtualTextureMemory)>,
    texture_memory: Vec<GlTextureMemory>,
    current_texture_memory: GlTextureMemory,
    transfers: Vec<GlTransferStats>,
    capture: Option<GlTransferCapture>,
    gpu: BTreeMap<u64, u64>,
    start: Option<Instant>,
    cycle: Option<Instant>,
    residency_ns: u64,
    querying: bool,
}

#[derive(Clone, Copy, Default)]
struct VegetationWork {
    pending: usize,
    loaded: usize,
    tested: usize,
    visible: usize,
    instance_bytes: usize,
}

impl FrameProfile {
    /// The current GL context must outlive the profile.
    pub(crate) unsafe fn new(target: Option<usize>) -> Result<Option<Self>, String> {
        let Some(target) = target else {
            return Ok(None);
        };
        let api = unsafe { gl::frame_timer_api()? };
        let timer = unsafe { GlFrameTimer::new(api)? };
        let vegetation_timer =
            unsafe { gl::timestamp_api().ok().and_then(|api| PassTimer::new(api)) };
        let shadow_timer = unsafe { gl::timestamp_api().ok().and_then(|api| PassTimer::new(api)) };
        if shadow_timer.is_none() {
            eprintln!("Shadow GPU timestamps unavailable");
        }
        if vegetation_timer.is_none() {
            eprintln!("Vegetation GPU timestamps unavailable");
        }
        let gl_string = |name| {
            let ptr = unsafe { gana_win32::glGetString(name) };
            if ptr.is_null() {
                "unknown".into()
            } else {
                unsafe { CStr::from_ptr(ptr.cast()) }
                    .to_string_lossy()
                    .into_owned()
            }
        };
        eprintln!(
            "Frame profile OpenGL vendor {}, renderer {}, version {}, debug assertions {}",
            gl_string(0x1f00),
            gl_string(0x1f01),
            gl_string(0x1f02),
            cfg!(debug_assertions)
        );
        Ok(Some(Self {
            timer,
            target,
            cpu: Vec::with_capacity(target),
            wall: Vec::with_capacity(target),
            residency: Vec::with_capacity(target),
            shadow: Vec::with_capacity(target),
            shadow_ns: 0,
            shadow_timer,
            shadow_gpu: BTreeMap::new(),
            vegetation_cpu: Vec::with_capacity(target),
            vegetation_ns: 0,
            vegetation_timer,
            vegetation_gpu: BTreeMap::new(),
            vegetation_work: Vec::with_capacity(target),
            current_vegetation: VegetationWork::default(),
            virtual_work: Vec::with_capacity(target),
            current_virtual: None,
            texture_memory: Vec::with_capacity(target),
            current_texture_memory: GlTextureMemory::default(),
            transfers: Vec::with_capacity(target),
            capture: None,
            gpu: BTreeMap::new(),
            start: None,
            cycle: None,
            residency_ns: 0,
            querying: false,
        }))
    }

    fn poll(&mut self) -> Result<(), String> {
        self.gpu.extend(self.timer.poll()?);
        if let Some(timer) = &mut self.shadow_timer {
            self.shadow_gpu.extend(timer.poll()?);
        }
        if let Some(timer) = &mut self.vegetation_timer {
            self.vegetation_gpu.extend(timer.poll()?);
        }
        Ok(())
    }

    /// Keep the start across iterations that wait for streamed content.
    pub(crate) fn start_cycle(&mut self) {
        self.cycle.get_or_insert_with(Instant::now);
    }

    pub(crate) fn measure_residency<T>(&mut self, work: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let result = work();
        self.residency_ns = self.residency_ns.saturating_add(nanos(start.elapsed()));
        result
    }

    pub(crate) fn measure_shadow<T>(
        &mut self,
        work: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let querying = match &mut self.shadow_timer {
            Some(timer) => timer.begin(self.cpu.len() as u64)?,
            None => false,
        };
        let start = Instant::now();
        let result = work();
        self.shadow_ns = self.shadow_ns.saturating_add(nanos(start.elapsed()));
        if querying {
            self.shadow_timer
                .as_mut()
                .expect("active shadow timer")
                .end()?;
        }
        result
    }

    /// Measure CPU preparation and GPU commands without nesting elapsed queries.
    pub(crate) fn measure_vegetation<T>(
        &mut self,
        work: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let querying = match &mut self.vegetation_timer {
            Some(timer) => timer.begin(self.cpu.len() as u64)?,
            None => false,
        };
        let start = Instant::now();
        let result = work();
        self.vegetation_ns = self.vegetation_ns.saturating_add(nanos(start.elapsed()));
        if querying {
            self.vegetation_timer
                .as_mut()
                .expect("active pass timer")
                .end()?;
        }
        result
    }

    pub(crate) fn record_vegetation(&mut self, frame: &GlVegetationFrame) {
        let culling = frame.culling.unwrap_or_default();
        self.current_vegetation = VegetationWork {
            pending: frame.streaming.pending,
            loaded: frame.streaming.loaded.len(),
            tested: culling.tested,
            visible: culling.visible,
            instance_bytes: frame.memory.instance_bytes,
        };
    }

    pub(crate) fn record_virtual_textures(
        &mut self,
        frame: GlVirtualTextureFrame,
        memory: GlVirtualTextureMemory,
    ) {
        self.current_virtual = Some((frame, memory));
    }

    pub(crate) fn record_texture_memory(&mut self, memory: GlTextureMemory) {
        self.current_texture_memory = memory;
    }

    pub(crate) fn presented(&mut self) -> Result<(), String> {
        let start = self.cycle.take().ok_or("Frame cycle was not started")?;
        if self.cpu.len() != self.wall.len() + 1 {
            return Err("Frame profile presentation out of order".into());
        }
        self.wall.push(nanos(start.elapsed()));
        self.residency.push(std::mem::take(&mut self.residency_ns));
        Ok(())
    }

    pub(crate) fn begin(&mut self) -> Result<(), String> {
        self.poll()?;
        if self.start.is_some() || self.cpu.len() >= self.target {
            return Err("Invalid frame profile state".into());
        }
        self.querying = self.timer.begin(self.cpu.len() as u64)?;
        self.capture = Some(GlTransferCapture::start()?);
        self.start = Some(Instant::now());
        Ok(())
    }

    pub(crate) fn end(&mut self) -> Result<(), String> {
        let start = self.start.take().ok_or("Frame profile was not started")?;
        self.cpu.push(nanos(start.elapsed()));
        self.shadow.push(std::mem::take(&mut self.shadow_ns));
        self.vegetation_cpu
            .push(std::mem::take(&mut self.vegetation_ns));
        self.vegetation_work
            .push(std::mem::take(&mut self.current_vegetation));
        self.virtual_work.push(self.current_virtual.take());
        self.texture_memory
            .push(std::mem::take(&mut self.current_texture_memory));
        self.transfers
            .push(self.capture.take().ok_or("No transfer capture")?.finish());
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
    pub(crate) fn report(
        &mut self,
        streaming: Option<WorldStreamMetrics>,
        shadows: (u64, u64),
    ) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_millis(500);
        let pending = |profile: &Self| {
            profile.timer.pending() != 0
                || profile
                    .shadow_timer
                    .as_ref()
                    .is_some_and(PassTimer::pending)
                || profile
                    .vegetation_timer
                    .as_ref()
                    .is_some_and(PassTimer::pending)
        };
        while pending(self) && Instant::now() < deadline {
            self.poll()?;
            if pending(self) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.poll()?;
        if self.wall.len() != self.cpu.len() || self.residency.len() != self.cpu.len() {
            return Err("Frame profile contains an unpresented frame".into());
        }
        println!("frame,cpu_render_ns,gpu_render_ns,wall_ns,residency_ns,mesh_bytes,instance_bytes,texture_bytes,cluster_bytes,mesh_upload_ns,instance_upload_ns,texture_upload_ns,cluster_upload_ns,mesh_uploads,instance_uploads,texture_uploads,cluster_uploads,shadow_cpu_ns,vegetation_cpu_ns,vegetation_gpu_ns,vegetation_pending,vegetation_loaded,vegetation_tested,vegetation_visible,vegetation_instance_bytes,shadow_gpu_ns,virtual_prepare_ns,virtual_requested,virtual_scheduled,virtual_uploaded,virtual_evicted,virtual_page_bytes,virtual_table_bytes,virtual_table_regions,virtual_atlas_payload,virtual_table_payload,virtual_coarsened_textures,virtual_max_mip_bias,texture_resident_bytes,texture_budget_bytes,texture_resident_count,texture_evictions,texture_pressure_failures");
        for (frame, cpu) in self.cpu.iter().enumerate() {
            let gpu = self
                .gpu
                .get(&(frame as u64))
                .map_or(String::new(), u64::to_string);
            let vegetation_gpu = self
                .vegetation_gpu
                .get(&(frame as u64))
                .map_or(String::new(), u64::to_string);
            let shadow_gpu = self
                .shadow_gpu
                .get(&(frame as u64))
                .map_or(String::new(), u64::to_string);
            let transfer = self.transfers[frame];
            let vegetation = self.vegetation_work[frame];
            let virtual_csv = virtual_csv(self.virtual_work[frame]);
            let texture = self.texture_memory[frame];
            let uploads = transfer
                .bytes
                .into_iter()
                .chain(transfer.cpu_ns)
                .chain(transfer.calls)
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join(",");
            println!(
                "{frame},{cpu},{gpu},{},{},{uploads},{},{},{vegetation_gpu},{},{},{},{},{},{shadow_gpu},{virtual_csv},{},{},{},{},{}",
                self.wall[frame],
                self.residency[frame],
                self.shadow[frame],
                self.vegetation_cpu[frame],
                vegetation.pending,
                vegetation.loaded,
                vegetation.tested,
                vegetation.visible,
                vegetation.instance_bytes,
                texture.resident_bytes,
                texture.budget_bytes,
                texture.resident_textures,
                texture.evictions,
                texture.pressure_failures
            );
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
        let wall = summary(&mut self.wall.clone());
        let residency = summary(&mut self.residency.clone());
        let shadow = summary(&mut self.shadow.clone());
        let shadow_gpu = summary(&mut self.shadow_gpu.values().copied().collect());
        let vegetation_cpu = summary(&mut self.vegetation_cpu.clone());
        let vegetation_gpu = summary(&mut self.vegetation_gpu.values().copied().collect());
        let virtual_cpu = summary(
            &mut self
                .virtual_work
                .iter()
                .flatten()
                .filter_map(|(frame, _)| frame.prepare_cpu_ns)
                .collect(),
        );
        let virtual_bytes = self
            .virtual_work
            .iter()
            .flatten()
            .fold(0usize, |sum, (frame, _)| {
                sum.saturating_add(frame.page_bytes)
                    .saturating_add(frame.table_bytes)
            });
        eprintln!(
            "Frame profile ns p50/p95/p99/max: CPU {cpu:?}, GPU {gpu:?}, wall {wall:?}, residency {residency:?}, shadow {shadow:?}, GPU samples {}/{}",
            self.gpu.len(),
            self.cpu.len()
        );
        eprintln!(
            "Shadow cache: {} reuses, {} refreshes",
            shadows.0, shadows.1
        );
        if let Some(last) = self.texture_memory.last() {
            let peak = self
                .texture_memory
                .iter()
                .map(|m| m.resident_bytes)
                .max()
                .unwrap_or(0);
            eprintln!(
                "Material texture cache: peak {peak}/{} bytes, {} evictions, {} pressure failures",
                last.budget_bytes, last.evictions, last.pressure_failures
            );
        }
        eprintln!(
            "Shadow GPU ns p50/p95/p99/max: {shadow_gpu:?}, GPU samples {}",
            self.shadow_gpu.len()
        );
        eprintln!(
            "Vegetation ns p50/p95/p99/max: CPU {vegetation_cpu:?}, GPU {vegetation_gpu:?}, GPU samples {}",
            self.vegetation_gpu.len()
        );
        if self.virtual_work.iter().any(Option::is_some) {
            eprintln!("Virtual texture preparation ns p50/p95/p99/max: {virtual_cpu:?}, submitted payload {virtual_bytes} bytes");
        }
        if let Some(stream) = streaming {
            eprintln!(
                "World streaming: loaded {}, failed {}, worker samples {}, queue p50/p95 {:?}/{:?}, worker p50/p95/max {:?}/{:?}/{:?}, load p50/p95/max {:?}/{:?}/{:?}",
                stream.loaded, stream.failed, stream.worker_samples,
                stream.queue_p50, stream.queue_p95,
                stream.worker_p50, stream.worker_p95, stream.worker_max,
                stream.latency_p50, stream.latency_p95, stream.latency_max
            );
        }
        Ok(())
    }
}

fn virtual_csv(work: Option<(GlVirtualTextureFrame, GlVirtualTextureMemory)>) -> String {
    let (frame, memory) = work.unwrap_or_default();
    let cpu = frame
        .prepare_cpu_ns
        .map_or(String::new(), |ns| ns.to_string());
    format!(
        "{cpu},{},{},{},{},{},{},{},{},{},{},{}",
        frame.requested,
        frame.scheduled,
        frame.uploaded,
        frame.evicted,
        frame.page_bytes,
        frame.table_bytes,
        frame.table_regions,
        memory.atlas_bytes,
        memory.table_bytes,
        frame.coarsened_textures,
        frame.max_mip_bias
    )
}

fn nanos(duration: Duration) -> u64 {
    duration.as_nanos().min(u128::from(u64::MAX)) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_csv_preserves_missing_timing_and_payload_units() {
        assert_eq!(virtual_csv(None), ",0,0,0,0,0,0,0,0,0,0,0");
        let frame = GlVirtualTextureFrame {
            requested: 4,
            scheduled: 3,
            uploaded: 2,
            evicted: 1,
            page_bytes: 8192,
            table_bytes: 128,
            table_regions: 3,
            coarsened_textures: 2,
            max_mip_bias: 1,
            prepare_cpu_ns: Some(900),
            ..Default::default()
        };
        let memory = GlVirtualTextureMemory {
            atlas_bytes: 65536,
            table_bytes: 4096,
            slots: 8,
        };
        assert_eq!(
            virtual_csv(Some((frame, memory))),
            "900,4,3,2,1,8192,128,3,65536,4096,2,1"
        );
    }
}
