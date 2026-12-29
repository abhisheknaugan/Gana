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

The Windows editor audio preview and content browser use streaming for WAV.
`AudioPreview::play_stream` plays until the voice completes and reports source
errors through the output worker. A programmatic scene can also
play a stream through `AudioMixer::play_stream`. Persistent scene asset references,
editor browsing for persistent streamed assets and compressed streaming remain
open. Existing embedded scene clips still use resident PCM.

## Verification

Run `cargo test -p gana_runtime audio_stream::tests --lib` and
`cargo test -p gana_assets wav::tests --lib`. Tests cover bounded reads on a
million-frame WAV, sparse RF64 seeks beyond 4 GiB, 5.1 and 7.1 speaker routing,
malformed channel masks and resident decode parity. Runtime tests cover seek
and resampling parity, looping, refill, source failure and recovery, and a
blocked source that does not block mixing. Device playback
smoke testing passed with silent PCM on the Windows output path using
`cargo run -p gana_editor -- --audio-smoke-test`. Audible quality and
long-duration underrun qualification remain open.

The ignored `benchmark_surround_stream` release test decoded one million
synthetic 7.1 PCM frames to stereo in 58.57 ms median over five runs on the
local Windows workstation. Run it with
`cargo test -p gana_assets --release benchmark_surround_stream --lib -- --ignored --nocapture`.
The fixture is memory-backed and excludes disk throughput and device output.
