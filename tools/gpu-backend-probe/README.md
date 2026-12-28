# GPU backend probe

This standalone Rust tool renders Gana mesh data with the runtime camera and material lighting inputs using wgpu. On Windows it also renders the same scene through Gana's production OpenGL material program. It compares full 64 by 64 images in daylight, sunset with a moved camera, and a directional shadow scene with and without shadows. It does not replace the editor or player renderer.

The probe checks metallic and roughness combinations, sRGB base color, normal, packed metallic and roughness, emissive and occlusion maps, depth, background, CPU references and a 512-pixel directional shadow map. It tests maps individually and together, including mirrored and collapsed UVs. It also compares point lights, spotlights, mixed lights and uniform and height fog, including lights outside their influence. Control images check that the effects change the expected output. It reports the number of pixels whose channel error exceeds 3 out of 255, the mean channel error and the maximum error. More than 1% differing pixels fails the comparison.

Metal reflection cases cover clear and cloudy procedural skies, roughness suppression, and reflection with diffuse ambient lighting disabled. The probe shares the production cloud lookup.

The repository Cargo configuration uses a small vendored registry. Run the probe from a directory outside the repository so Cargo can use crates.io and its local cache. From the repository root in PowerShell, run the following commands.

```powershell
$manifest = (Resolve-Path tools/gpu-backend-probe/Cargo.toml).Path
Push-Location $env:TEMP
try {
    cargo test --locked --manifest-path $manifest
    cargo run --locked --manifest-path $manifest -- vulkan
    cargo run --locked --manifest-path $manifest -- dx12
} finally {
    Pop-Location
}
```

The first build downloads the locked dependencies. Each backend is requested explicitly, and failure to create an adapter or render the expected pixels exits with a nonzero status. The OpenGL comparison runs on Windows. Other platforms retain the CPU reference checks. The elapsed time includes initialization and readback and is unsuitable for comparing rendering performance.
