# Viewport render targets

The Windows editor allocates floating-point color and depth targets for HDR
post-processing. Eligibility follows the OpenGL texture, renderbuffer and
viewport dimension limits. The previous fixed pixel ceiling could disable
post-processing on a supported large viewport.

Framebuffer completeness and OpenGL errors are checked during allocation.
On failure the editor uses its direct rendering path. The same allocation
is retried after two seconds to allow recovery from transient pressure.
The target is retained while its dimensions and feature settings match.

The dimension unit test covers large supported sizes and individual device
limits without allocating large textures. The Windows viewport smoke tests
exercise actual allocation and post-processing on the local GPU. Large
viewport memory pressure and editor versus player color matching remain
unqualified under R05.
