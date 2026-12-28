# GPU backend probe

This standalone Rust tool renders Gana mesh data to an offscreen color and depth target using wgpu. It reads the pixels back and checks material colors and occlusion. It does not replace the editor or player renderer.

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

The first build downloads the locked dependencies. Each backend is requested explicitly, and failure to create an adapter or render the expected pixels exits with a nonzero status. The elapsed time includes initialization and readback and is unsuitable for comparing rendering performance.
