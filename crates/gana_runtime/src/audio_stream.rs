//! Bounded background PCM buffering for the real-time mixer.
use gana_core::PcmSource;
use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Condvar, Mutex, MutexGuard,
};

struct Block {
    start: u64,
    samples: Vec<f32>,
}

pub(crate) struct StreamBuffer {
    blocks: VecDeque<Block>,
    channels: usize,
    first: Option<[f32; 2]>,
    requested: u64,
    next: u64,
    generation: u64,
    reset: bool,
    suspended: bool,
    error: Option<String>,
}

impl StreamBuffer {
    pub(crate) fn sample(&self, frame: u64, channel: usize) -> Option<f32> {
        if frame == 0 {
            if let Some(first) = self.first {
                return first.get(channel).copied();
            }
        }
        if self.reset {
            return None;
        }
        self.blocks.iter().find_map(|block| {
            let offset = frame.checked_sub(block.start)?;
            let index = usize::try_from(offset)
                .ok()?
                .checked_mul(self.channels)?
                .checked_add(channel)?;
            block.samples.get(index).copied()
        })
    }

    fn request(&mut self, frame: u64) {
        self.requested = frame;
        if frame < self.blocks.front().map_or(self.next, |b| b.start) || frame > self.next {
            self.reset = true;
            self.next = frame;
            self.generation = self.generation.wrapping_add(1);
        }
    }
}

struct Shared {
    buffer: Mutex<StreamBuffer>,
    wake: Condvar,
    stopped: AtomicBool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioStreamStatus {
    pub buffered_frames: u64,
    pub next_frame: u64,
    pub error: Option<String>,
    pub suspended: bool,
}

/// Owns a background reader. The mixer never performs source I/O or waits for it.
pub struct AudioStream {
    shared: Arc<Shared>,
    rate: u32,
    channels: usize,
    frames: u64,
}

impl AudioStream {
    pub fn new(source: impl PcmSource, block_frames: usize, blocks: usize) -> Result<Self, String> {
        Self::with_suspension(source, block_frames, blocks, false)
    }

    pub(crate) fn new_suspended(
        source: impl PcmSource,
        block_frames: usize,
        blocks: usize,
    ) -> Result<Self, String> {
        Self::with_suspension(source, block_frames, blocks, true)
    }

    fn with_suspension(
        mut source: impl PcmSource,
        block_frames: usize,
        blocks: usize,
        suspended: bool,
    ) -> Result<Self, String> {
        let rate = source.sample_rate();
        let channels = source.channels();
        let frames = source.frames();
        if !(8_000..=192_000).contains(&rate)
            || !(1..=2).contains(&channels)
            || frames == 0
            || frames > (1u64 << 53)
            || block_frames == 0
            || blocks < 2
            || block_frames
                .checked_mul(channels)
                .and_then(|n| n.checked_mul(blocks))
                .and_then(|n| n.checked_mul(size_of::<f32>()))
                .is_none()
        {
            return Err("Invalid audio stream configuration".into());
        }
        let shared = Arc::new(Shared {
            buffer: Mutex::new(StreamBuffer {
                blocks: VecDeque::new(),
                channels,
                first: None,
                requested: 0,
                next: 0,
                generation: 0,
                reset: false,
                suspended,
                error: None,
            }),
            wake: Condvar::new(),
            stopped: AtomicBool::new(false),
        });
        let worker = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("gana-audio-stream".into())
            .spawn(move || loop {
                let mut state = worker.buffer.lock().unwrap_or_else(|e| e.into_inner());
                while !worker.stopped.load(Ordering::Acquire) {
                    if state.reset {
                        state.blocks.clear();
                        state.reset = false;
                    }
                    while state.blocks.front().is_some_and(|b| {
                        b.start + (b.samples.len() / channels) as u64 <= state.requested
                    }) {
                        state.blocks.pop_front();
                    }
                    if !state.suspended
                        && state.blocks.len() < blocks
                        && state.next < frames
                        && state.error.is_none()
                    {
                        break;
                    }
                    state = worker
                        .wake
                        .wait_timeout(state, std::time::Duration::from_millis(20))
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                }
                if worker.stopped.load(Ordering::Acquire) {
                    break;
                }
                let start = state.next;
                let generation = state.generation;
                let count = (frames - start).min(block_frames as u64) as usize;
                drop(state);
                let mut samples = Vec::new();
                let result = samples
                    .try_reserve_exact(count * channels)
                    .map_err(|_| "Insufficient audio buffer memory".to_owned())
                    .and_then(|()| {
                        samples.resize(count * channels, 0.);
                        let read = source.read_frames(start, &mut samples)?;
                        if read != count
                            || samples
                                .iter()
                                .any(|s| !s.is_finite() || !(-1. ..=1.).contains(s))
                        {
                            return Err("Invalid or truncated PCM stream".into());
                        }
                        Ok(())
                    });
                let mut state = worker.buffer.lock().unwrap_or_else(|e| e.into_inner());
                if state.generation != generation {
                    continue;
                }
                match result {
                    Ok(()) => {
                        if start == 0 {
                            let mut first = [0.; 2];
                            first[..channels].copy_from_slice(&samples[..channels]);
                            state.first = Some(first);
                        }
                        state.blocks.push_back(Block { start, samples });
                        state.next += count as u64;
                    }
                    Err(error) => state.error = Some(error),
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            shared,
            rate,
            channels,
            frames,
        })
    }

    pub fn status(&self) -> AudioStreamStatus {
        let state = self.shared.buffer.lock().unwrap_or_else(|e| e.into_inner());
        AudioStreamStatus {
            buffered_frames: state
                .blocks
                .iter()
                .map(|b| (b.samples.len() / self.channels) as u64)
                .sum(),
            next_frame: state.next,
            error: state.error.clone(),
            suspended: state.suspended,
        }
    }

    pub(crate) fn metadata(&self) -> (u32, usize, u64) {
        (self.rate, self.channels, self.frames)
    }
    pub(crate) fn try_buffer(&self) -> Option<MutexGuard<'_, StreamBuffer>> {
        self.shared.buffer.try_lock().ok()
    }
    pub(crate) fn request(&self, buffer: &mut StreamBuffer, frame: u64) {
        buffer.request(frame);
        self.shared.wake.notify_one();
    }
    /// Change playback residency without waiting for the decoder or mixer lock.
    pub(crate) fn try_set_suspended(&self, suspended: bool, frame: u64) -> bool {
        let Ok(mut state) = self.shared.buffer.try_lock() else {
            return false;
        };
        if state.suspended != suspended {
            state.suspended = suspended;
            state.reset = true;
            state.next = frame;
            state.requested = frame;
            state.generation = state.generation.wrapping_add(1);
            self.shared.wake.notify_one();
        }
        true
    }
    pub(crate) fn seek(&self, frame: u64) {
        let mut state = self.shared.buffer.lock().unwrap_or_else(|e| e.into_inner());
        state.blocks.clear();
        state.next = frame;
        state.requested = frame;
        state.generation = state.generation.wrapping_add(1);
        state.reset = false;
        state.error = None;
        self.shared.wake.notify_one();
    }
}

impl Drop for AudioStream {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::Release);
        self.shared.wake.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioMixer, VoiceSettings};
    use std::time::{Duration, Instant};

    fn wav(samples: &[i16]) -> Vec<u8> {
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + samples.len() as u32 * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(8000u32.to_le_bytes());
        bytes.extend(16000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((samples.len() as u32 * 2).to_le_bytes());
        for sample in samples {
            bytes.extend(sample.to_le_bytes());
        }
        bytes
    }

    fn wait_for(mixer: &AudioMixer, voice: crate::VoiceHandle, next: u64) {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let status = mixer.stream_status(voice).unwrap();
            assert!(status.error.is_none(), "{:?}", status.error);
            if status.next_frame >= next {
                return;
            }
            assert!(Instant::now() < deadline, "stream timed out: {status:?}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    struct CountingSource(Arc<std::sync::atomic::AtomicUsize>);
    impl PcmSource for CountingSource {
        fn sample_rate(&self) -> u32 {
            8_000
        }
        fn channels(&self) -> usize {
            1
        }
        fn frames(&self) -> u64 {
            1_000
        }
        fn read_frames(&mut self, frame: u64, output: &mut [f32]) -> Result<usize, String> {
            self.0.fetch_add(1, Ordering::Relaxed);
            for (i, sample) in output.iter_mut().enumerate() {
                *sample = ((frame + i as u64) % 100) as f32 / 200.;
            }
            Ok(output.len())
        }
    }

    fn wait_for_virtualization(mixer: &mut AudioMixer, voice: crate::VoiceHandle, expected: bool) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while mixer.is_virtualized(voice) != expected {
            mixer.render(&mut []).unwrap();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn virtual_stream_stops_reads_and_resumes_at_the_current_cursor() {
        use std::sync::atomic::AtomicUsize;
        let reads = Arc::new(AtomicUsize::new(0));
        let stream = AudioStream::new_suspended(CountingSource(reads.clone()), 16, 2).unwrap();
        let mut mixer = AudioMixer::new(8_000, 1).unwrap();
        let voice = mixer
            .play_suspended_stream(
                stream,
                VoiceSettings {
                    looping: true,
                    ..Default::default()
                },
            )
            .unwrap();
        mixer.set_bus(crate::AudioBus::Effects, 0.).unwrap();
        mixer.render(&mut [0.; 50]).unwrap();
        assert!(mixer.is_virtualized(voice));
        assert!(mixer.stream_status(voice).unwrap().suspended);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(reads.load(Ordering::Relaxed), 0);
        mixer.set_bus(crate::AudioBus::Effects, 1.).unwrap();
        wait_for_virtualization(&mut mixer, voice, false);
        wait_for(&mixer, voice, 57);
        let mut output = [0.; 8];
        mixer.render(&mut output).unwrap();
        assert!((output[0] - (25. / 200.) * std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        mixer.set_bus(crate::AudioBus::Effects, 0.).unwrap();
        wait_for_virtualization(&mut mixer, voice, true);
        mixer.render(&mut [0.; 40]).unwrap();
        assert!(mixer.stream_status(voice).unwrap().suspended);
        mixer.seek(voice, 100).unwrap();
        mixer.render(&mut [0.; 20]).unwrap();
        let count = reads.load(Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(reads.load(Ordering::Relaxed), count);
        mixer.set_bus(crate::AudioBus::Effects, 1.).unwrap();
        wait_for_virtualization(&mut mixer, voice, false);
        wait_for(&mixer, voice, 142);
        mixer.render(&mut output).unwrap();
        assert!((output[0] - (10. / 200.) * std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        assert!(!mixer.stream_status(voice).unwrap().suspended);
    }

    #[test]
    fn wav_stream_matches_resident_resampling_and_seeks() {
        let bytes = wav(&[0, 4096, -8192, 16384, 8192, -4096, 2000, 1000]);
        let clip = gana_assets::decode_wav(&bytes).unwrap();
        let source = gana_assets::WavStream::new(std::io::Cursor::new(bytes)).unwrap();
        let stream = AudioStream::new(source, 2, 4).unwrap();
        let mut resident = AudioMixer::new(16000, 1).unwrap();
        let mut streamed = AudioMixer::new(16000, 1).unwrap();
        let a = resident.play(clip, VoiceSettings::default()).unwrap();
        let b = streamed
            .play_stream(stream, VoiceSettings::default())
            .unwrap();
        wait_for(&streamed, b, 8);
        resident.seek(a, 2).unwrap();
        streamed.seek(b, 2).unwrap();
        wait_for(&streamed, b, 8);
        let mut expected = [0.; 24];
        let mut actual = [0.; 24];
        resident.render(&mut expected).unwrap();
        streamed.render(&mut actual).unwrap();
        for (a, b) in actual.iter().zip(expected) {
            assert!((a - b).abs() < 1e-6);
        }
        assert!(streamed.seek(b, 0).is_err());
    }

    #[test]
    fn stream_loops_and_refills_after_wrapping() {
        let bytes = wav(&[1000, 2000, 3000, 4000, 5000, 6000]);
        let source = gana_assets::WavStream::new(std::io::Cursor::new(bytes)).unwrap();
        let mut mixer = AudioMixer::new(8000, 1).unwrap();
        let voice = mixer
            .play_stream(
                AudioStream::new(source, 2, 2).unwrap(),
                VoiceSettings {
                    looping: true,
                    ..Default::default()
                },
            )
            .unwrap();
        wait_for(&mixer, voice, 4);
        let mut first = [0.; 4];
        mixer.render(&mut first).unwrap();
        wait_for(&mixer, voice, 6);
        let mut middle = [0.; 4];
        mixer.render(&mut middle).unwrap();
        wait_for(&mixer, voice, 6);
        let mut end = [0.; 4];
        mixer.render(&mut end).unwrap();
        wait_for(&mixer, voice, 4);
        let mut again = [0.; 4];
        mixer.render(&mut again).unwrap();
        assert!(middle.iter().chain(&end).all(|v| *v > 0.));
        assert_eq!(first, again);
        assert!(mixer.stop(voice));
    }

    #[test]
    fn fractional_loop_interpolation_matches_resident_audio() {
        let bytes = wav(&[1000, 2000, -3000]);
        let clip = gana_assets::decode_wav(&bytes).unwrap();
        let source = gana_assets::WavStream::new(std::io::Cursor::new(bytes)).unwrap();
        let mut resident = AudioMixer::new(16000, 1).unwrap();
        let mut streamed = AudioMixer::new(16000, 1).unwrap();
        let settings = VoiceSettings {
            looping: true,
            ..Default::default()
        };
        resident.play(clip, settings).unwrap();
        let voice = streamed
            .play_stream(AudioStream::new(source, 3, 2).unwrap(), settings)
            .unwrap();
        wait_for(&streamed, voice, 3);
        let mut expected = [0.; 24];
        let mut actual = [0.; 24];
        resident.render(&mut expected).unwrap();
        streamed.render(&mut actual).unwrap();
        for (a, b) in actual.iter().zip(expected) {
            assert!((a - b).abs() < 1e-6);
        }
    }

    struct SlowSource {
        started: std::sync::mpsc::Sender<()>,
        release: std::sync::mpsc::Receiver<()>,
    }

    struct FailingSource(Arc<AtomicBool>);
    impl PcmSource for FailingSource {
        fn sample_rate(&self) -> u32 {
            8000
        }
        fn channels(&self) -> usize {
            1
        }
        fn frames(&self) -> u64 {
            8
        }
        fn read_frames(&mut self, _: u64, output: &mut [f32]) -> Result<usize, String> {
            if self.0.load(Ordering::Acquire) {
                return Err("source unavailable".into());
            }
            output.fill(0.25);
            Ok(output.len())
        }
    }

    #[test]
    fn source_errors_are_reported_and_seek_can_retry() {
        let fail = Arc::new(AtomicBool::new(true));
        let mut mixer = AudioMixer::new(8000, 1).unwrap();
        let voice = mixer
            .play_stream(
                AudioStream::new(FailingSource(Arc::clone(&fail)), 4, 2).unwrap(),
                VoiceSettings::default(),
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if mixer.stream_status(voice).unwrap().error.is_some() {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        fail.store(false, Ordering::Release);
        mixer.seek(voice, 4).unwrap();
        wait_for(&mixer, voice, 8);
        let mut output = [0.; 4];
        mixer.render(&mut output).unwrap();
        assert!(output.iter().all(|v| *v > 0.));
    }
    impl PcmSource for SlowSource {
        fn sample_rate(&self) -> u32 {
            8000
        }
        fn channels(&self) -> usize {
            1
        }
        fn frames(&self) -> u64 {
            4
        }
        fn read_frames(&mut self, _: u64, output: &mut [f32]) -> Result<usize, String> {
            self.started.send(()).unwrap();
            self.release.recv().unwrap();
            output.fill(0.5);
            Ok(output.len())
        }
    }

    #[test]
    fn mixer_does_not_wait_for_source_io() {
        let (started, observe) = std::sync::mpsc::channel();
        let (release, gate) = std::sync::mpsc::channel();
        let stream = AudioStream::new(
            SlowSource {
                started,
                release: gate,
            },
            4,
            2,
        )
        .unwrap();
        observe.recv_timeout(Duration::from_secs(3)).unwrap();
        let mut mixer = AudioMixer::new(8000, 1).unwrap();
        let voice = mixer.play_stream(stream, VoiceSettings::default()).unwrap();
        let mut output = [1.; 4];
        mixer.render(&mut output).unwrap();
        assert_eq!(output, [0.; 4]);
        release.send(()).unwrap();
        wait_for(&mixer, voice, 4);
        mixer.render(&mut output).unwrap();
        assert!(output.iter().all(|v| *v > 0.));
    }
}
