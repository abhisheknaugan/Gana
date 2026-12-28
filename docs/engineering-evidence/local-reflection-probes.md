# Local reflection probes

## Implementation

The OpenGL runtime can capture six views into an RGBA16F atlas and sample
them for local, box-projected material reflections. The probe is explicitly
refreshed. Static scenes do not incur six additional renders per frame.
The caller chooses the capture resolution, clip range, influence box and
allocation budget. The target reports its color and depth payload bytes.

`GlReflectionProbe::capture_scene` uses the production static mesh renderer,
camera frustum culling and scene lighting. A background callback can draw
the sky for each face. The installed probe is temporarily disabled during
capture to prevent sampling the target being written. The lower-level
`capture` callback supports specialized terrain and other passes. Its caller
must prevent feedback, clear the full attachment and restore any additional
graphics state it changes. Capture restores the default framebuffer and the
provided output viewport. Failed captures invalidate the probe.

The shader corrects reflection directions against the influence box and
fades at its boundary. It uses a single sample for sharp reflections and
a small face-clamped filter for rougher surfaces. This is an approximation,
with possible face-edge seams. While a probe is active its atlas shares the
cloud lookup texture unit, so the fallback outside its box uses the broad
sky and ground colors.

## Verification

Run `cargo test -p gana_runtime --lib --offline` for camera orientation and
input validation. Run `cargo run -p gana_runtime --example gl_draw_smoke --offline`
on Windows with an OpenGL 3.3 or newer context for framebuffer capture,
material readback, real scene mesh capture and failed-capture invalidation.
The smoke passed on the local Windows GPU. Workspace tests and strict Clippy
are also part of the change checks.

## Remaining work

Editor placement and persistence, automatic refresh scheduling, multiple
overlapping probes, authored HDR environments, production terrain and
vegetation capture, prefiltered roughness levels, cross-backend parity and
representative GPU timing remain open. The runtime API is available for
integration. The default editor and player do not yet create probes.
