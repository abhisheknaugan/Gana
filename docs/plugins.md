# Native plugins

Gana exposes a versioned C ABI in `crates/gana_plugin_api/gana_plugin.h` and matching Rust types in `gana_plugin_api`.

Native plugins run inside the host process. Load libraries only from sources you trust. The host requires explicit loading and never discovers or runs plugins automatically.

Export `gana_plugin_entry` and return a descriptor with the ABI version, structure size, UTF-8 name and lifecycle callbacks. Initialization receives a host API pointer valid until shutdown. Register commands during initialization. Command data is borrowed for the duration of the call. Callbacks must run synchronously on the calling thread. Do not unwind across the ABI or retain borrowed data.

The host calls shutdown before unloading the library. A plugin must release its own allocations and stop any work before shutdown returns.

## Try the example on Windows

Build `cargo build -p gana_example_plugin`, then run `cargo run -p gana_plugins --example inspect_plugin -- target/debug/gana_example_plugin.dll`.

Inspection lists registered commands without invoking them. Add `--invoke 1` to call the example command. An optional UTF-8 payload follows the ID. Commands can only be registered during initialization.
