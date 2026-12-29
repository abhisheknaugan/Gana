# Buffered audio streaming

`gana_assets::WavStream` scans RIFF and RF64 chunk headers and reads only
requested PCM frames. It supports 8, 16, 24 and 32-bit PCM and 32-bit float.
It accepts a seekable reader or opens a file. RF64 uses the leading `ds64`
record for the data size. Extended sizes for other chunks are rejected.

WAVE_FORMAT_EXTENSIBLE files with explicit supported speaker masks can contain
up to eight channels. The reader folds these into stereo using speaker positions,
omits LFE and applies a common gain to prevent clipping. Mono and conventional
stereo retain their original channels. Ambiguous multichannel layouts and valid
bit depths differing from the container width are rejected. This is a stereo
playback fold-down. Discrete surround device output remains open.

`gana_runtime::AudioStream` accepts a `gana_core::PcmSource` and buffers a
caller-selected number of frames per block and blocks per voice. A background
worker performs reads and validation. The mixer uses a nonblocking lock and
holds the cursor during underruns, producing silence until data arrives. Seeking
invalidates old work. Looping and resampling use the same voice settings as
resident clips. Source errors are available through `AudioMixer::stream_status`.
Dropping a stream signals the worker to stop. An in-progress source read must
return before that worker can exit.

Exactly silent scene voices suspend stream reads and advance their playback
clock. When audible again, the worker refills at the current cursor. A read
already in progress can finish after suspension and its result is discarded.
The mixer never waits for the worker to resume. See [scene audio scale](audio-scene-scale.md).

Ogg Vorbis streams use a seekable decoder with a decoded packet buffer.
Opening reads the header and the final Ogg pages to obtain the frame count.
Seeking uses page granules and decoder preroll, with a rewind fallback when
a page cannot establish a safe position. Mono and stereo at 8 to 192 kHz
are supported. Chained and multiplexed streams are unsupported.

The Windows editor attaches WAV and Ogg Vorbis files as project-relative stream references.
Save the scene first. Files already inside its directory are referenced in place.
External files are copied into its `audio` folder. The scene stores metadata and
the path, and the mixer opens a bounded stream on playback. The inspector can
preview the same product. Existing embedded clips remain supported.

Scene format 70 records SHA-256 fingerprints for newly attached streams.
Format 69 references remain readable without fingerprints. Bundle saves and standalone exports
copy products before publishing the scene. Existing destinations must match.
The player checks paths and decoded metadata when loading. Scene audio retains
its resolver through session resets and streamed world residency changes.
The host supplies the resolver through `SceneAudio::new_with_resolver`.
The editor copies external files synchronously. Packaging checks fingerprinted
products and removes newly copied files on mismatch. On the first playback read,
the audio worker hashes the complete file, then decodes from that same handle.
This adds startup latency proportional to file size and repeats for each opened
stream. The file must remain unchanged during playback. Legacy references have
metadata checks only. Other compressed codecs and discrete surround output
remain open.

## Verification

Run `cargo test -p gana_runtime audio_stream::tests --lib` and
`cargo test -p gana_assets wav::tests --lib`. Tests cover bounded reads on a
million-frame WAV, sparse RF64 seeks beyond 4 GiB, 5.1 and 7.1 speaker routing,
malformed channel masks and resident decode parity. Runtime tests cover seek
and resampling parity, looping, refill, source failure and recovery, and a
blocked source that does not block mixing. Device playback
smoke testing passed with silent PCM on the Windows output path using
`cargo run -p gana_editor -- --audio-smoke-test`. The test also starts a
looping scene through the Windows output device using a persisted reference.
Audible quality and
long-duration underrun qualification remain open.

Additional tests cover reference serialization, unsafe paths, bundle copying,
metadata mismatch, conflicting destinations, runtime restart and interaction,
and playback data from an export after removing the source project.
The Ogg tests compare sequential and randomized seeks against resident decoding
and reopen bundled and exported streams after removing the source project.
`examples/assets/audio-stream-test.ogg` is a synthetic stereo chirp and
two sine tones encoded with FFmpeg and libvorbis at quality 9. It contains no
recorded or externally sourced audio.
Fingerprint tests cover format compatibility, malformed hashes, same-metadata
content changes, playback rejection and failed-copy cleanup.
The ignored `benchmark_audio_fingerprint` release test hashed 64 MiB of
memory-backed data in 173.53 ms median over five runs on the local Windows
workstation. Disk IO is excluded. Run
`cargo test -p gana_assets --release benchmark_audio_fingerprint --lib -- --ignored --nocapture`.

The ignored `benchmark_vorbis_stream` release test decoded the 15-second
stereo fixture in 16.17 ms median and performed 32 seeks in 73.96 ms median
over five runs on the local Windows workstation. The input is memory-backed
and excludes disk and device costs. Run
`cargo test -p gana_assets --release benchmark_vorbis_stream --lib -- --ignored --nocapture`.

The ignored `benchmark_surround_stream` release test decoded one million
synthetic 7.1 PCM frames to stereo in 58.57 ms median over five runs on the
local Windows workstation. Run it with
`cargo test -p gana_assets --release benchmark_surround_stream --lib -- --ignored --nocapture`.
The fixture is memory-backed and excludes disk throughput and device output.
