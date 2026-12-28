# GPU backend probe

This standalone Rust tool renders Gana mesh data with the runtime camera and material lighting inputs using wgpu. On Windows it also renders the same scene through Gana's production OpenGL material program. It compares the full 64 by 64 image in daylight and sunset with a moved camera. It does not replace the editor or player renderer.

The probe checks two metallic and roughness combinations, depth occlusion, background and two CPU reference samples. It reports the number of pixels whose channel error exceeds 3 out of 255, the mean channel error and the maximum error. More than 1% differing pixels fails the comparison.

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
