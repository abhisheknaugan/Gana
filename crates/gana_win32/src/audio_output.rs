//! Windows audio output for editor previews and player sound.
use gana_core::AudioClip;
use gana_runtime::{AudioMixer, AudioStream, Listener, SceneAudio, VoiceHandle, VoiceSettings};
use std::{
    ffi::c_void,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

#[repr(C)]
struct WaveFormat {
    tag: u16,
    channels: u16,
    rate: u32,
    bytes_per_second: u32,
    block_align: u16,
    bits: u16,
    extra: u16,
}

#[repr(C)]
struct WaveHeader {
    data: *mut u8,
    length: u32,
    recorded: u32,
    user: usize,
    flags: u32,
    loops: u32,
    next: *mut WaveHeader,
    reserved: usize,
}

#[link(name = "winmm")]
extern "system" {
    fn waveOutOpen(
        handle: *mut usize,
        device: u32,
        format: *const WaveFormat,
        callback: usize,
        instance: usize,
        flags: u32,
    ) -> u32;
    fn waveOutPrepareHeader(handle: usize, header: *mut WaveHeader, size: u32) -> u32;
    fn waveOutUnprepareHeader(handle: usize, header: *mut WaveHeader, size: u32) -> u32;
    fn waveOutWrite(handle: usize, header: *mut WaveHeader, size: u32) -> u32;
    fn waveOutReset(handle: usize) -> u32;
    fn waveOutClose(handle: usize) -> u32;
}

const FRAMES: usize = 1024;
const DONE: u32 = 1;

struct Buffer {
    samples: Box<[i16]>,
    header: Box<WaveHeader>,
    prepared: bool,
}

impl Buffer {
    fn new() -> Self {
        let mut samples = vec![0i16; FRAMES * 2].into_boxed_slice();
        let header = Box::new(WaveHeader {
            data: samples.as_mut_ptr().cast::<c_void>().cast(),
            length: (samples.len() * 2) as u32,
            recorded: 0,
            user: 0,
            flags: 0,
            loops: 0,
            next: std::ptr::null_mut(),
            reserved: 0,
        });
        Self {
            samples,
            header,
            prepared: false,
        }
    }
}

enum Source {
    Preview {
        mixer: AudioMixer,
        frames: usize,
    },
    StreamPreview {
        mixer: AudioMixer,
        voice: VoiceHandle,
    },
    Scene {
        audio: Arc<Mutex<SceneAudio>>,
        paused: Arc<AtomicBool>,
    },
}

impl Source {
    fn render(&mut self, output: &mut [f32]) -> Result<(), String> {
        match self {
            Self::Preview { mixer, .. } => mixer.render(output),
            Self::StreamPreview { mixer, voice } => {
                if let Some(error) = mixer.stream_status(*voice).and_then(|s| s.error) {
                    return Err(error);
                }
                mixer.render(output)
            }
            Self::Scene { audio, paused } => {
                if paused.load(Ordering::Acquire) {
                    output.fill(0.);
                    return Ok(());
                }
                audio
                    .lock()
                    .map_err(|_| "Scene audio lock failed")?
                    .render(output)
            }
        }
    }
}

fn output(
    mut source: Source,
    stop: Arc<AtomicBool>,
    ready: mpsc::SyncSender<Result<(), String>>,
) -> Result<(), String> {
    let format = WaveFormat {
        tag: 1,
        channels: 2,
        rate: 48_000,
        bytes_per_second: 192_000,
        block_align: 4,
        bits: 16,
        extra: 0,
    };
    let mut device = 0usize;
    let result = unsafe { waveOutOpen(&mut device, u32::MAX, &format, 0, 0, 0) };
    if result != 0 {
        let error = format!("Audio device could not open ({result})");
        let _ = ready.send(Err(error.clone()));
        return Err(error);
    }
    let mut total = match &source {
        Source::Preview { frames, .. } => *frames,
        Source::Scene { .. } | Source::StreamPreview { .. } => usize::MAX,
    };
    let mut buffers: Vec<_> = (0..3).map(|_| Buffer::new()).collect();
    let mut mix = vec![0.; FRAMES * 2];
    let size = std::mem::size_of::<WaveHeader>() as u32;
    let mut failed = None;
    for b in &mut buffers {
        let code = unsafe { waveOutPrepareHeader(device, &mut *b.header, size) };
        if code != 0 {
            failed = Some(format!("Audio buffer could not prepare ({code})"));
            break;
        }
        b.prepared = true;
    }
    let _ = ready.send(failed.clone().map_or(Ok(()), Err));
    let mut submitted = 0usize;
    let mut pending = [false; 3];
    while failed.is_none() && !stop.load(Ordering::Acquire) {
        for (i, b) in buffers.iter_mut().enumerate() {
            // The driver updates the header when the buffer completes.
            let flags = unsafe { std::ptr::read_volatile(&b.header.flags) };
            if pending[i] && flags & DONE != 0 {
                pending[i] = false;
            }
            if pending[i] || submitted >= total {
                continue;
            }
            if let Err(error) = source.render(&mut mix) {
                failed = Some(error);
                break;
            }
            for (dst, src) in b.samples.iter_mut().zip(&mix) {
                *dst = (src.clamp(-1., 1.) * i16::MAX as f32) as i16;
            }
            let code = unsafe { waveOutWrite(device, &mut *b.header, size) };
            if code != 0 {
                failed = Some(format!("Audio buffer could not play ({code})"));
                break;
            }
            pending[i] = true;
            submitted = submitted.saturating_add(FRAMES);
            if let Source::StreamPreview { mixer, voice } = &source {
                if !mixer.is_playing(*voice) {
                    total = submitted;
                }
            }
        }
        if submitted >= total && pending.iter().all(|v| !*v) {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    unsafe {
        waveOutReset(device);
        for b in &mut buffers {
            if b.prepared {
                waveOutUnprepareHeader(device, &mut *b.header, size);
            }
        }
        waveOutClose(device);
    }
    failed.map_or(Ok(()), Err)
}

pub struct AudioPreview {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<(), String>>>,
}

impl AudioPreview {
    pub fn play(clip: AudioClip) -> Result<Self, String> {
        Self::play_with_settings(clip, VoiceSettings::default())
    }

    /// Audition a seekable stream until its voice finishes or the preview stops.
    pub fn play_stream(stream: AudioStream, settings: VoiceSettings) -> Result<Self, String> {
        let mut mixer = AudioMixer::new(48_000, 8)?;
        let voice = mixer.play_stream(
            stream,
            VoiceSettings {
                looping: false,
                spatial: None,
                ..settings
            },
        )?;
        Self::start(Source::StreamPreview { mixer, voice })
    }

    /// Audition one pass using the authored gain and pitch.
    pub fn play_with_settings(clip: AudioClip, settings: VoiceSettings) -> Result<Self, String> {
        let frames = (clip.duration() * 48_000. / f64::from(settings.pitch)).ceil() as usize;
        let mut mixer = AudioMixer::new(48_000, 8)?;
        mixer.play(
            clip,
            VoiceSettings {
                looping: false,
                spatial: None,
                ..settings
            },
        )?;
        Self::start(Source::Preview { mixer, frames })
    }

    fn start(source: Source) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let (tx, rx) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("gana-audio".into())
            .spawn(move || output(source, flag, tx))
            .map_err(|e| e.to_string())?;
        match rx.recv().map_err(|e| e.to_string())? {
            Ok(()) => Ok(Self {
                stop,
                worker: Some(worker),
            }),
            Err(error) => {
                let _ = worker.join();
                Err(error)
            }
        }
    }

    pub fn finish(mut self) -> Result<(), String> {
        match self.worker.take() {
            Some(worker) => worker
                .join()
                .map_err(|_| "Audio worker stopped unexpectedly".to_string())?,
            None => Ok(()),
        }
    }

    pub fn finished(&self) -> bool {
        self.worker
            .as_ref()
            .is_none_or(|worker| worker.is_finished())
    }
}

impl Drop for AudioPreview {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Live output for a play session. Control updates are shared with the audio worker.
pub struct SceneOutput {
    output: AudioPreview,
    audio: Arc<Mutex<SceneAudio>>,
    paused: Arc<AtomicBool>,
}

impl SceneOutput {
    /// Resolve streamed scene products relative to the scene or bundle directory.
    pub fn start_with_root(
        scene: &gana_core::Scene,
        root: &std::path::Path,
    ) -> Result<Self, String> {
        let root = root.to_owned();
        let resolver: gana_runtime::AudioStreamResolver = Arc::new(move |reference| {
            let stream = gana_assets::open_scene_audio_stream(reference, &[&root])?;
            Ok(Box::new(stream) as Box<dyn gana_core::PcmSource>)
        });
        let audio = Arc::new(Mutex::new(SceneAudio::new_with_resolver(
            scene,
            48_000,
            Some(resolver),
        )?));
        let paused = Arc::new(AtomicBool::new(false));
        let output = AudioPreview::start(Source::Scene {
            audio: Arc::clone(&audio),
            paused: Arc::clone(&paused),
        })?;
        Ok(Self {
            output,
            audio,
            paused,
        })
    }
    /// Pause the output worker while a host restores its streamed presentation.
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }

    /// Coordinate a frame-boundary operation with the audio worker.
    pub fn with_scene_audio<T>(
        &self,
        operation: impl FnOnce(&mut SceneAudio) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut audio = self.audio.lock().map_err(|_| "Scene audio lock failed")?;
        operation(&mut audio)
    }

    pub fn start_streamed(scene: &gana_core::Scene) -> Result<Self, String> {
        let audio = Arc::new(Mutex::new(SceneAudio::new_streamed(scene, 48_000)?));
        let paused = Arc::new(AtomicBool::new(false));
        let output = AudioPreview::start(Source::Scene {
            audio: Arc::clone(&audio),
            paused: Arc::clone(&paused),
        })?;
        Ok(Self {
            output,
            audio,
            paused,
        })
    }

    /// Update resident emitters under the same lock used by the audio worker.
    pub fn sync_resident(&self, scene: &gana_core::Scene) -> Result<(), String> {
        self.audio
            .lock()
            .map_err(|_| "Scene audio lock failed")?
            .sync_resident(scene)
    }

    pub fn start(scene: &gana_core::Scene) -> Result<Self, String> {
        let audio = Arc::new(Mutex::new(SceneAudio::new(scene, 48_000)?));
        let paused = Arc::new(AtomicBool::new(false));
        let output = AudioPreview::start(Source::Scene {
            audio: Arc::clone(&audio),
            paused: Arc::clone(&paused),
        })?;
        Ok(Self {
            output,
            audio,
            paused,
        })
    }

    pub fn update(
        &self,
        listener: Listener,
        interactions: &[u64],
        scene: Option<&gana_core::Scene>,
        seconds: f32,
        paused: bool,
    ) -> Result<(), String> {
        self.paused.store(paused, Ordering::Release);
        let mut audio = self.audio.lock().map_err(|_| "Scene audio lock failed")?;
        audio.set_listener(listener)?;
        if let Some(scene) = scene {
            if !paused && seconds.is_finite() && seconds > 0. && seconds <= 0.25 {
                audio.update_positions_timed(scene, seconds)?;
            } else {
                audio.update_positions(scene)?;
            }
        }
        for &object in interactions {
            audio.interact(object)?;
        }
        Ok(())
    }

    pub fn check(&self) -> Result<(), String> {
        if self.output.finished() {
            Err("Scene audio output stopped".into())
        } else {
            Ok(())
        }
    }
}
