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

PCM and authored records remain resident in memory. Mixing and zone lookup
still scan their respective collections. Voice prioritization, virtualization,
streamed audio decoding and representative real-time profiling remain open.
