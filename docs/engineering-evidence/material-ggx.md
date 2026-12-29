# Material GGX response

The shared instanced material fragment shader uses height-correlated Smith GGX
visibility for directional, point and spot lights. Its GGX distribution keeps
the narrow peak at low roughness without the previous fixed denominator floor.
Screen-space normal variation broadens the distribution to reduce subpixel
specular shimmer. The filtered roughness also controls the environment lookup.

The editor runtime smoke renders a flat surface into an HDR target and compares
linear pixels against the analytic response. It covers four light angles, four
roughness values and both metallic and dielectric materials. The comparison
allows 0.003 absolute error plus 1.5 percent of the expected value for HDR
storage and shader precision.

The editor preview uses the runtime's direct lighting normalization,
independent environment reflection strength and filtered roughness. Editor
color textures use sRGB GPU storage so filtering occurs in linear light, as in
the runtime. Data and normal textures remain linear. The GPU smoke compares
editor and runtime linear HDR pixels across 768 settings covering ambient
intensity, reflection strength, metallic and roughness with and without
base color, normal, metallic roughness, emissive and occlusion maps. It also
exercises point and spot lights, height fog, wetness, cloud coverage and a
half-turn of the camera and scene. The editor now uses the runtime's directional
cloud lookup and world-space environment shader for reflections.
On NVIDIA GeForce RTX 4070 with OpenGL 4.6 and driver 621.14, the maximum
absolute difference was 0. The test requires shaded samples and allows 0.004
absolute error plus 2 percent per channel. Run it with
`gana_editor.exe --runtime-tone-map-smoke-test` on Windows.

The release `--viewport-profile` run on the same GPU measured world GPU
medians of 0.391 ms in overview and 0.681 ms in detail at 1200 by 780.
These 24-sample synthetic views provide a local baseline, not a representative
open-world performance qualification.

The comparison uses flat geometry with tilted normals. It checks that textures
and cloud reflections change the result. Shadowed and moving scenes still need
matched editor and runtime captures.
An additional pixel comparison checks that varying vertex normals broaden a
highlight relative to a constant normal at the same sampled orientation.
The red-channel HDR samples were 635.0 and 3.1836 respectively on the local GPU.
Normal mip generation now preserves the length of averaged vectors. The shader
uses that length to broaden highlights lost through minification. The same
filter is used for virtual texture pages. The GPU check measured 371.5 for a
constant normal map and 0.2544 for an alternating normal map after minification.
The mip cache version was advanced. Existing manually generated mip archives
and virtual page products need rebuilding to retain normal variance.

The release synthetic benchmark `cargo test --release -p gana_core
benchmark_normal_mip_variance -- --ignored --nocapture` generated five 1024 by
1024 chains in 51.5 ms with variance preservation and 58.9 ms with per-level
normalization on this machine. This is a single run with alternating normal
texels and fixed execution order. It does not measure GPU frame cost.

## Verification

On 26 December 2026, `cargo run -p gana_editor -- --runtime-tone-map-smoke-test`
passed on Windows with NVIDIA OpenGL 4.6.0, driver 621.14. All 32 material and
light settings passed and the viewport reported OpenGL error zero. Workspace
tests also passed.

This checks direct lighting and a normal-filter response on a flat surface.
Motion captures are still needed to evaluate specular stability on textured
and curved surfaces. Environment
lighting remains an approximation and needs calibrated reference comparisons.
GPU frame cost and behavior on other drivers remain unqualified.
