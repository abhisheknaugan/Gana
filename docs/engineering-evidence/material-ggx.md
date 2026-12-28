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
An additional pixel comparison checks that varying vertex normals broaden a
highlight relative to a constant normal at the same sampled orientation.
The red-channel HDR samples were 635.0 and 3.1836 respectively on the local GPU.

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
