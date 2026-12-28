# Graphics backend evaluation

OpenGL currently drives the Windows editor and player. A modern backend should be evaluated with the same scenes and capture tests used for the current renderer.

## Candidate and platforms

Evaluate [wgpu](https://wgpu.rs/doc/wgpu/) first because it provides a Rust API over Vulkan, Direct3D 12 and Metal. Start with Vulkan and Direct3D 12 on Windows. Evaluate Metal when Apple platforms become a supported target. Keep the OpenGL path available during qualification.

The native APIs expose different capabilities. Record adapter features, limits and driver information before enabling advanced paths. [Vulkan](https://docs.vulkan.org/guide/latest/what_is_vulkan.html), [Direct3D 12](https://learn.microsoft.com/en-us/windows/win32/direct3d12/what-is-directx-12-) and [Metal](https://developer.apple.com/metal/) provide the platform details.

## Evaluation sequence

1. Render a representative scene into an offscreen target with the same camera, lighting and material inputs as OpenGL.
2. Compare image differences, frame time, upload stalls and peak GPU memory on multiple adapters.
3. Exercise resizing, device loss, shader validation, texture streaming and shutdown.
4. Integrate the editor viewport and player after the offscreen path passes. Keep backend selection and capability reporting explicit.

## Local probe

The standalone [GPU backend probe](../../tools/gpu-backend-probe/README.md) rendered Gana mesh data with color and depth through wgpu on Vulkan and Direct3D 12. Both passed pixel readback on an NVIDIA GeForce RTX 4070. The reported maximum 2D texture dimensions were 32768 for Vulkan and 16384 for Direct3D 12 on that adapter. These are adapter limits, and the device uses wgpu's requested default limits.

The probe uses Gana's camera and material frame with WGSL directional and environment lighting, sRGB base-color sampling and a directional shadow map. On Windows it renders the same mesh through the production OpenGL material program and compares complete 64 by 64 images. Daylight, sunset with a moved camera, shadow control and directional shadow each produced 0 of 4096 pixels above the channel error threshold of 3 on both Vulkan and DX12 on the RTX 4070. A CPU reference also checks two pixels per material image.

The shadow test exposed widespread self-shadowing on an angled receiver. The production OpenGL shader now adjusts each PCF comparison to the receiver plane at the sampled texel center. The corrected test changes 172 pixels relative to the unshadowed control, and rejects widespread shadowing.

Normal, packed metallic and roughness, emissive and occlusion maps now have individual and combined comparisons, including mirrored and collapsed UVs. All eleven images produced 0 of 4096 pixels above error 3 on both Vulkan and DX12 on the RTX 4070. The probe also checks that each map changes the control image. The normal map comparison accounts for the opposite framebuffer derivative orientation in WebGPU.

Point lights, spotlights, mixed lights, uniform fog, height fog and mixed lighting with fog have also been compared against production OpenGL. Out-of-radius points and spotlights facing away are checked against the unlit control. All 19 cases had 0 of 4096 pixels above error 3 on Vulkan and DX12 on the RTX 4070. Separate controls verify height falloff and the contribution of local lights through fog.

Glossy materials now sample a baked directional cloud field for procedural sky reflections. Roughness fades the cloud detail, and the specular environment term is independent of diffuse ambient intensity. Clear, cloudy, ambient-free and disabled reflection cases check the production OpenGL shader against Vulkan and DX12. The cloud test also checks that rough metal does not acquire glossy cloud detail.

All 23 comparisons passed on the RTX 4070 with zero pixels above channel error 3.
The native OpenGL draw and editor tone-map smoke tests passed as well.

The probe exercises magnified textures, one directional shadow map and the bounded uniform local-light path. It does not qualify clustered lights, mip selection, virtual texture streaming, presentation or editor integration. The probe's cold elapsed time includes initialization and readback. Performance and other adapters remain unqualified. Procedural sky reflections do not capture buildings or other scene geometry. Authored HDR environments and local reflection probes remain open.

The production renderer remains OpenGL. Its GL-specific shaders and resource management still need migration. The next comparisons should cover clustered lighting and measured GPU timings on representative scenes.

## Reflection lookup

The 256 by 128 linear RGBA8 lookup contains a directional sample of the procedural cloud field. It occupies 128 KiB per OpenGL material program and is sampled at level zero. Coverage and lighting are evaluated in the shader. The baked lookup avoids evaluating the full cloud noise field per glossy fragment. It approximates the sky at finite resolution and fades detail with roughness.

Regenerate from the repository root with `rustc -O tools/generate_reflection_clouds.rs -o <temporary-executable>`, then run the executable with `crates/gana_runtime/assets/reflection-clouds.rgba` as its argument. Review the generated file after changing the generator.
