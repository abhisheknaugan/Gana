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

Eviction is planned before upload and committed after a successful upload.
Allocation or upload failure leaves previously cached textures usable. The
driver may temporarily hold the new chain alongside the old entries.

Tests cover rectangular and odd dimensions, exact budgets, oversized chains,
and upload failure while eviction is required. The budget measures payload
bytes and excludes driver overhead. The cache still rejects simultaneous
working sets that exceed its budget. Hardware maximum texture dimensions,
out-of-core decoding, projected quality selection and visual qualification
remain open. The separate mip streaming and virtual page paths support other
residency strategies.
