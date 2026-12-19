# Windows development

Gana builds with the stable Rust MSVC toolchain and the Visual Studio C++ build tools. Install the Windows SDK and the MSVC x64 compiler and linker with the C++ desktop development workload.

Open an x64 Native Tools Command Prompt for Visual Studio, then run these commands from the repository folder.

```bat
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p gana_editor
```

If Rust is installed in a custom directory, add its `bin` folder to the current terminal's PATH first. For example, a portable installation at `C:\workspace\tools\rust` can be used in PowerShell with

```powershell
$env:PATH = "C:\workspace\tools\rust\bin;$env:PATH"
```

The Visual Studio developer prompt supplies the linker and Windows SDK environment. The editor opens a native Windows window. A working OpenGL driver is required.

For a quick graphics initialization check, run

```bat
cargo run -p gana_editor -- --smoke-test
```

The window renders one frame, prints the OpenGL version and error code, then closes. Run without the flag to edit a scene.
