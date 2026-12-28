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

When a material introduces multiple missing maps, the cache plans their mip
chains together. It reserves payload for current-frame textures and existing
maps on that surface, then reduces the largest missing chains until the maps
fit. Shared usage keys are counted once. If even the smallest mips cannot fit,
the bind fails before uploading any of the missing maps. Existing maps can
promote on later safe use when space permits.

Eviction is planned before upload and committed after a successful upload.
Allocation or upload failure leaves previously cached textures usable. The
driver may temporarily hold the new chain alongside the old entries.

Tests cover rectangular and odd dimensions, exact budgets, oversized chains,
shared material budgets, protected frame entries and upload failure while
eviction is required. The budget measures payload
bytes and excludes driver overhead. The cache still rejects simultaneous
working sets that exceed its budget. Existing surface maps are not demoted
to accommodate new maps. Hardware maximum texture dimensions,
out-of-core decoding, projected quality selection and visual qualification
remain open. The separate mip streaming and virtual page paths support other
residency strategies.
