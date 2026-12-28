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

No modern backend has been implemented or qualified by this evaluation note. The existing OpenGL renderer contains GL-specific shaders and resource management that still need migration.
