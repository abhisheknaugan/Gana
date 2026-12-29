# Buffered audio streaming

`gana_assets::WavStream` scans RIFF chunk headers and reads only requested PCM
frames. It supports mono and stereo 8, 16, 24 and 32-bit PCM and 32-bit float.
It accepts a seekable reader or opens a file. RF64 and compressed formats are
outside this reader's scope.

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
editor browsing and compressed streaming remain open. The current reader supports
mono and stereo, so the multichannel acceptance requirement remains open.

## Verification

Run `cargo test -p gana_runtime audio_stream::tests --lib` and
`cargo test -p gana_assets wav::tests --lib`. Tests cover bounded reads on a
million-frame WAV, seek and resampling parity, looping, refill, source failure
and recovery, and a blocked source that does not block mixing. Device playback
smoke testing passed with silent PCM on the Windows output path using
`cargo run -p gana_editor -- --audio-smoke-test`. Audible quality and
long-duration underrun qualification remain open.
