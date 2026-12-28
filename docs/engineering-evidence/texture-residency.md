# Texture residency

The complete-chain GL cache selects the finest authored mip whose complete
chain fits the configured payload budget and GL integer dimensions. The
source image remains unchanged. `resident_base_mip` reports the selected level
and `GlTextureMemory.reduced_textures` reports the number of reduced entries.
Removing an entry updates the count. A budget below one RGBA texel still fails.

Increasing the budget permits reduced textures to promote on their next use
after the current frame. Promotion preserves the old texture on upload failure
and defers when the current frame protects other entries. The promotion count
is available through `GlTextureMemory`. Budget reductions below current payload
require callers to release entries first.

When a material introduces missing maps, the cache plans their mip chains
together with surface maps unused in the current frame. It reserves payload
for current-frame textures and reduces the largest adjustable chains until
the maps fit. Shared usage keys are counted once. Safe demotions are uploaded
before other maps. Failed demotions preserve the previous texture. The
demotion count is available through `GlTextureMemory`. If even the smallest
mips cannot fit, planning fails before any uploads. Maps can promote on later
safe use when space permits.

The static scene renderer now prepares the union of visible mesh material maps
before drawing, including both ordered passes. The texture device plans and
pins that working set against the remaining frame budget. Shared keys are
counted once. Planning uses a priority heap to reduce the largest chains and
performs safe demotions before uploads. Other consumers already used in the
frame remain pinned. Call `begin_frame` once per frame when sharing a device.

Directional depth rendering requests only the base-color map used for alpha
testing. Textured vegetation plans its visible maps through the same device.
Virtual-texture rendering plans only nonvirtual fallback channels, using the
same channel filtering for preparation and binding. Virtual atlas residency
is managed separately.

The player also prepares the unique visible particle sprites and UI images
before their draw loops. Sprite sources are resolved once per emitter list.
Clipped UI draws do not request images. Both consumers use the remaining frame
budget and preserve textures already pinned by earlier passes.

Managed scene, vegetation, particle and UI submissions release their new pins
after issuing their draws. OpenGL retains resources required by submitted
commands. Later submissions may reuse the budget or evict idle textures.
Nested scopes preserve outer pins and must be released in reverse order.
The explicit `prepare_frame_textures` API still pins until the next frame.

Eviction is planned before upload and committed after a successful upload.
Allocation or upload failure leaves previously cached textures usable. The
driver may temporarily hold the new chain alongside the old entries.

Tests cover rectangular and odd dimensions, exact budgets, oversized chains,
shared material budgets, protected frame entries and upload failure while
eviction is required. The budget measures payload
bytes and excludes driver overhead. The cache still rejects simultaneous
working sets whose minimum mip payload exceeds its budget. Active submissions
and explicitly frame-pinned textures remain protected. Separate consumers can
still incur reuploads under pressure.
Hardware maximum texture dimensions,
out-of-core decoding, projected quality selection and visual qualification
remain open. The separate mip streaming and virtual page paths support other
residency strategies.
