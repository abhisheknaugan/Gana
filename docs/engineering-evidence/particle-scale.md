# Particle authoring scale

Scene validation, decoding and editor operations no longer reject projects at
256 emitters or 1,000,000 combined authored particles. Per-emitter capacity can
exceed 100,000. Validation still checks identities, settings and arithmetic.

Runtime emitters allocate storage as particles become live. A burst reserves
space for its requested live particles and reports reservation failure. This
avoids allocating every emitter's maximum capacity when loading a scene.

Windows workspace tests and strict Clippy passed. Tests cover scene round trips
with 257 emitters of capacity 100,001, linked prefab synchronization beyond
the former budget, and a 100,001 particle burst from a lazily allocated emitter.

CPU simulation, instance extraction, rendering and memory still scale with
live particles. GPU-driven simulation, residency management and measured
frame-time qualification remain open. Sprite texture and emission rate bounds
remain separate constraints.
