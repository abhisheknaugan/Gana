# Scene audio scale

Authored scenes no longer reject more than 1,024 clips or emitters,
2,000,000 combined samples, or 128 reverb zones. Scene validation still
checks unique references and valid PCM and zone parameters. The editor and
scene codec use the same rules.

The runtime mixer grows its voice pool during resident-scene synchronization.
Existing voices retain their handles when the pool grows. Rendering still
performs no allocation. A caller can explicitly size a mixer and receive a
capacity error when playing beyond that allocation.

Workspace tests cover a scene with 1,025 emitters, 129 zones and 2,000,001
samples, plus streamed pool growth with an active voice. Workspace tests and
strict Clippy passed on Windows.

Resident clips and authored records remain in memory. File-backed WAV and Ogg
Vorbis streaming is documented in [buffered audio streaming](streamed-audio.md).
The mixer virtualizes exactly silent voices when their bus, spatial attenuation
or settled voice gain is zero. Their clocks, pitch, looping and gain ramps
continue to advance. Stream workers stop requesting blocks until the voice
becomes audible, then refill at the current cursor. Scene streams start
suspended until the first audible render. Resume can briefly produce silence
while the worker refills.

The ignored `benchmark_virtual_voices` release test measured 23.39 ms for
512 near-silent resident voices and 97.9 us for 512 virtual voices over
40 buffers of 256 frames, median of five runs on the local Windows workstation.
Run `cargo test -p gana_runtime --release benchmark_virtual_voices --lib -- --ignored --nocapture`.
The test excludes device output and stream IO.

Mixing and zone lookup still scan their collections. Voice priority budgets,
near-silent threshold policies, shared decoder workers and representative
real-time profiling remain open. An in-progress source read cannot be cancelled.
