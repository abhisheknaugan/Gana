#![cfg_attr(not(windows), allow(dead_code))]
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(any(windows, test))]
mod adaptive_resolution;

#[cfg(windows)]
mod bloom;
#[cfg(any(windows, test))]
mod browser;
#[cfg(any(windows, test))]
mod catalog_scan;
#[cfg(any(windows, test))]
mod character_preview;
#[cfg(any(windows, test))]
mod dependency_job;
#[cfg(any(windows, test))]
mod details;
#[cfg(any(windows, test))]
mod dock;
#[cfg(any(windows, test))]
mod editor;
#[cfg(any(windows, test))]
mod editor_chrome;
#[cfg(any(windows, test))]
mod gizmo_paint;
#[cfg(windows)]
mod gl_api;
#[cfg(any(windows, test))]
mod gpu_timing;
#[cfg(any(windows, test))]
mod graph_editor;
#[cfg(any(windows, test))]
mod heightmap_import;
#[cfg(any(windows, test))]
mod hlod_bake_job;
#[cfg(any(windows, test))]
mod hlod_preview;
#[cfg(windows)]
mod instancing;
#[cfg(any(windows, test))]
mod light_selection;
#[cfg(any(windows, test))]
mod math;
#[cfg(windows)]
mod mesh_buffer;
#[cfg(windows)]
mod native;
#[cfg(windows)]
mod normal_preview;
#[cfg(any(windows, test))]
mod occlusion;
#[cfg(any(windows, test))]
mod paged_browser;
#[cfg(any(windows, test))]
mod particle_fields;
#[cfg(any(windows, test))]
mod particle_view;
#[cfg(any(windows, test))]
mod player_export;
#[cfg(any(windows, test))]
mod project_registry;
#[cfg(windows)]
mod reflection_preview;
#[cfg(windows)]
mod render;
#[cfg(any(windows, test))]
mod scene_outline;
#[cfg(any(windows, test))]
mod scene_reimport;
#[cfg(windows)]
mod shader_binary;
#[cfg(any(windows, test))]
mod shader_cache;
#[cfg(windows)]
mod shadows;
#[cfg(windows)]
mod sky;
#[cfg(any(windows, test))]
mod starter_scene;
#[cfg(any(windows, test))]
mod terrain_erosion_job;
#[cfg(any(windows, test))]
mod terrain_seam_preview;
#[cfg(any(windows, test))]
mod terrain_toolbar;
#[cfg(any(windows, test))]
mod terrain_viewport;
#[cfg(any(windows, test))]
mod texture_upload;
#[cfg(windows)]
mod tone_map_smoke;
#[cfg(windows)]
mod toolbar_icons;
#[cfg(any(windows, test))]
mod tooltip;
#[cfg(any(windows, test))]
mod ui_editor;
#[cfg(windows)]
mod ui_text;
#[cfg(any(windows, test))]
mod vegetation_fields;
#[cfg(any(windows, test))]
mod vegetation_paint;
#[cfg(any(windows, test))]
mod vegetation_preview;
#[cfg(any(windows, test))]
mod viewport_profile;
#[cfg(any(windows, test))]
mod viewport_stats;
#[cfg(any(windows, test))]
mod virtual_texture_job;
#[cfg(any(windows, test))]
mod virtual_texture_preview;
#[cfg(windows)]
mod virtual_texture_viewport;
#[cfg(any(windows, test))]
mod visibility;
#[cfg(windows)]
mod water_refraction;
#[cfg(windows)]
mod windows;
#[cfg(any(windows, test))]
mod world_preview;

fn main() {
    #[cfg(windows)]
    unsafe {
        // Use physical pixels so Windows does not bitmap-scale the editor.
        native::SetProcessDpiAwarenessContext(-4);
    }
    #[cfg(windows)]
    if std::env::args().skip(1).any(|arg| arg.starts_with("--")) {
        unsafe {
            native::AttachConsole(u32::MAX);
        }
    }
    if let Some(root) = std::env::var_os("GANA_CRASH_REPORT_DIR") {
        let backtrace = std::env::var_os("GANA_CRASH_BACKTRACE").is_some_and(|v| v == "1");
        if let Err(error) = gana_runtime::install_crash_report_hook(
            root.into(),
            env!("CARGO_PKG_VERSION").into(),
            backtrace,
        ) {
            eprintln!("Gana crash reporting: {error}");
        }
    }
    #[cfg(windows)]
    if let Err(error) = windows::run() {
        eprintln!("Gana editor: {error}");
        std::process::exit(1);
    }
    #[cfg(not(windows))]
    eprintln!("The native Gana editor viewport currently requires Windows.");
}
