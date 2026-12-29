use crate::{
    dock::{self, Side},
    editor::{Command, Editor, Field, Mode, Palette, PaletteLayout, BOTTOM, TOP},
    instancing,
    math::V3,
    mesh_buffer,
    native::*,
    normal_preview, render, shadows, tooltip,
};
use gana_core::{scene_io, Scene};
use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr,
    time::{Instant, SystemTime},
};

use gana_win32::audio_output;
mod detached;
use gana_win32::mouse_look;

fn preview_audio(path: &std::path::Path) -> Result<audio_output::AudioPreview, String> {
    let source = gana_assets::open_audio_stream(path)?;
    let stream = gana_runtime::AudioStream::new(source, 4096, 4)?;
    audio_output::AudioPreview::play_stream(stream, Default::default())
}

const PANEL_SYNC: u32 = 0x8002;
const PANEL_CLOSE: u32 = 0x8003;
const PAINT: u32 = 0x000f;
const CLOSE: u32 = 0x0010;
const DESTROY: u32 = 0x0002;
const SIZE: u32 = 0x0005;
const ERASE: u32 = 0x0014;
const KEY: u32 = 0x0100;
const KEY_UP: u32 = 0x0101;
const CHAR: u32 = 0x0102;
const TIMER: u32 = 0x0113;
const DOWN: u32 = 0x0201;
const DOUBLE: u32 = 0x0203;
const UP: u32 = 0x0202;
const RIGHT_DOWN: u32 = 0x0204;
const RIGHT_UP: u32 = 0x0205;
const MOVE: u32 = 0x0200;
const MOUSE_LEAVE: u32 = 0x02a3;
const WHEEL: u32 = 0x020a;
const CAPTURE_CHANGED: u32 = 0x0215;
const KILL_FOCUS: u32 = 0x0008;
const RAW_INPUT: u32 = 0x00ff;

#[derive(Clone, Copy)]
struct WorkspaceDrag {
    offset: (i32, i32),
    original: Option<(i32, i32)>,
}

#[derive(Clone, Copy)]
struct ValueDrag {
    field: Field,
    start_x: i32,
    value: f32,
    moved: bool,
}

struct Window {
    main_hwnd: Handle,
    mouse_look: Option<mouse_look::MouseLook>,
    ui_capture: bool,
    pending_surrogate: Option<u16>,
    native_panel: Option<detached::Panel>,
    detached_smoke: bool,
    editor: Editor,
    dc: Handle,
    rc: Handle,
    font: u32,
    tick: Instant,
    hover: tooltip::Hover,
    dock_drag: Option<Side>,
    dock_resize: Option<(i32, Side)>,
    bottom_resize: Option<i32>,
    scene_resize: Option<i32>,
    outline_drag: Option<(crate::scene_outline::Member, i32, i32, bool)>,
    inspector_drag: Option<(dock::Dock, i32, i32, i32, i32)>,
    float_drag: Option<((i32, i32), i32, i32)>,
    workspace_drag: Option<WorkspaceDrag>,
    value_drag: Option<ValueDrag>,
    terrain_stroke: Option<(i32, i32, Instant, bool)>,
    smoke: bool,
    painted: bool,
    normal_smoke: bool,
    metallic_roughness_smoke: bool,
    lighting_smoke: bool,
    pbr_smoke: bool,
    environment_smoke: bool,
    point_smoke: bool,
    spot_smoke: bool,
    terrain_smoke: bool,
    play_smoke: bool,
    graph_smoke: bool,
    local_light_bench: bool,
    shadow_smoke: bool,
    cascade_smoke: bool,
    cascade_bench: bool,
    uniform_bench: bool,
    uniform_smoke: bool,
    shadow_buffer_smoke: bool,
    shadow_buffer_bench: bool,
    shadow_bench: bool,
    buffer_smoke: bool,
    buffer_bench: bool,
    instance_smoke: bool,
    instance_bench: bool,
    smoke_error: Option<String>,
    prefab_checked: Instant,
    prefab_files: HashMap<String, Option<(SystemTime, u64)>>,
}
thread_local! { static WINDOW:RefCell<Option<Window>>=const { RefCell::new(None) }; }
thread_local! { static CUSTOM_FRAME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
thread_local! { static LISTENER_MOTION: RefCell<gana_runtime::ListenerMotion> = RefCell::new(Default::default()); }
thread_local! { static SCENE_AUDIO: RefCell<Option<Result<audio_output::SceneOutput, String>>> = const { RefCell::new(None) }; }
thread_local! { static AUDIO_PREVIEW: RefCell<Option<audio_output::AudioPreview>> = const { RefCell::new(None) }; }

fn stop_scene_audio() {
    LISTENER_MOTION.with(|motion| motion.borrow_mut().reset());
    SCENE_AUDIO.with(|slot| {
        slot.borrow_mut().take();
    });
}

fn update_scene_audio(editor: &mut Editor, seconds: f32) {
    let audio_root = editor
        .audio_root()
        .unwrap_or(std::path::Path::new("."))
        .to_owned();
    let Some(play) = editor.play.as_mut() else {
        stop_scene_audio();
        return;
    };
    if play.scene().audio_emitters.is_empty() {
        stop_scene_audio();
        return;
    }
    let interactions = play.drain_audio_interactions();
    let (sy, cy) = editor.camera.yaw.sin_cos();
    let position = editor.camera.position.array();
    let velocity = LISTENER_MOTION.with(|motion| {
        let mut motion = motion.borrow_mut();
        if play.paused() {
            motion.reset();
            [0.; 3]
        } else {
            motion.sample(position, seconds)
        }
    });
    let listener = gana_runtime::Listener {
        position,
        velocity,
        right: [cy, 0., -sy],
    };
    SCENE_AUDIO.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = Some(audio_output::SceneOutput::start_with_root(
                play.scene(),
                &audio_root,
            ));
        }
        match slot.as_ref().unwrap() {
            Ok(output) => {
                let moving = play.scene().box_colliders.iter().any(|c| c.body.is_some());
                if let Err(error) = output.check().and_then(|()| {
                    output.update(
                        listener,
                        &interactions,
                        moving.then_some(play.scene()),
                        seconds,
                        play.paused(),
                    )
                }) {
                    editor.status = format!("Scene audio failed: {error}");
                }
            }
            Err(error) => editor.status = format!("Scene audio unavailable: {error}"),
        }
    });
}

fn dimensions(hwnd: Handle) -> (i32, i32) {
    let mut r = Rect::default();
    unsafe {
        GetClientRect(hwnd, &mut r);
    }
    (r.right - r.left, r.bottom - r.top)
}
fn invalidate(hwnd: Handle) {
    unsafe {
        InvalidateRect(hwnd, ptr::null(), 0);
    }
}
fn xy(lp: isize) -> (i32, i32) {
    ((lp as u16 as i16) as i32, ((lp >> 16) as u16 as i16) as i32)
}
fn key_down(k: i32) -> bool {
    unsafe { GetKeyState(k) < 0 }
}
fn alert(hwnd: Handle, message: &str) {
    unsafe {
        MessageBoxW(hwnd, wide(message).as_ptr(), wide("gana").as_ptr(), 0x10);
    }
}
fn choose_file(hwnd: Handle, save: bool, mesh: bool) -> Option<PathBuf> {
    let filter = if mesh {
        let patterns = gana_assets::registered_model_extensions()
            .unwrap_or_default()
            .iter()
            .map(|extension| format!("*.{extension}"))
            .collect::<Vec<_>>()
            .join(";");
        wide(&format!(
            "Supported models ({patterns})\0{patterns}\0All files (*.*)\0*.*\0"
        ))
    } else {
        wide("Gana scene (*.gana)\0*.gana\0All files (*.*)\0*.*\0")
    };
    let title = wide(if mesh {
        "Import static mesh"
    } else if save {
        "Save scene"
    } else {
        "Open scene"
    });
    choose_dialog(hwnd, save, filter, title, "gana")
}

fn character_events_dialog(
    hwnd: Handle,
    preview: &mut crate::character_preview::CharacterPreview,
    save: bool,
) {
    let Some(path) = choose_dialog(
        hwnd,
        save,
        wide("Gana animation events (*.gana-events)\0*.gana-events\0All files (*.*)\0*.*\0"),
        wide(if save {
            "Save animation events"
        } else {
            "Open animation events"
        }),
        "gana-events",
    ) else {
        return;
    };
    let result = (|| -> Result<(), String> {
        if save {
            scene_io::save_text(&path, &preview.event_document()?.encode()?)
        } else {
            let text = scene_io::read_scene_text(&path)?;
            preview.set_event_document(&gana_core::AnimationEventDocument::decode(&text)?)
        }
    })();
    match result {
        Ok(()) => {
            preview.set_file_notice(if save {
                "Events saved"
            } else {
                "Events loaded"
            });
            preview.view.status = if save {
                "Animation events saved"
            } else {
                "Animation events loaded"
            }
            .into();
        }
        Err(error) => {
            preview.view.status = error.clone();
            alert(hwnd, &error);
        }
    }
}

fn character_animation_import(
    hwnd: Handle,
    preview: &mut crate::character_preview::CharacterPreview,
) {
    let Some(path) = choose_dialog(
        hwnd,
        false,
        wide("Gana animation (*.gana-animation)\0*.gana-animation\0All files (*.*)\0*.*\0"),
        wide("Open skeletal animation"),
        "gana-animation",
    ) else {
        return;
    };
    let result = (|| -> Result<(), String> {
        let text = scene_io::read_scene_text(&path)?;
        preview.load_animation_document(&text)
    })();
    match result {
        Ok(()) => {
            preview.set_file_notice("Clip loaded");
            preview.view.status = "Skeletal animation added to preview".into();
        }
        Err(error) => {
            preview.view.status = error.clone();
            alert(hwnd, &error);
        }
    }
}

fn character_animation_retarget(
    hwnd: Handle,
    preview: &mut crate::character_preview::CharacterPreview,
    root_motion: bool,
    joint_map: Option<&gana_runtime::RetargetMap>,
) {
    let Some(path) = choose_dialog(
        hwnd,
        false,
        wide("glTF character (*.gltf;*.glb)\0*.gltf;*.glb\0All files (*.*)\0*.*\0"),
        wide("Retarget character animations by joint name"),
        "gltf",
    ) else {
        return;
    };
    let result = gana_assets::import_first_gltf_character(&path)
        .and_then(|source| preview.retarget_character(&source, root_motion, joint_map));
    match result {
        Ok((clips, joints)) => {
            preview.set_file_notice("Animations retargeted");
            preview.view.status =
                format!("Retargeted {clips} clips using {joints} matching joints");
        }
        Err(error) => {
            preview.view.status = error.clone();
            alert(hwnd, &error);
        }
    }
}

fn character_animation_retarget_map(
    hwnd: Handle,
    preview: &mut crate::character_preview::CharacterPreview,
) {
    let Some(path) = choose_dialog(
        hwnd,
        false,
        wide("Gana retarget map (*.gana-retarget)\0*.gana-retarget\0All files (*.*)\0*.*\0"),
        wide("Open joint name mapping"),
        "gana-retarget",
    ) else {
        return;
    };
    let result = (|| -> Result<gana_runtime::RetargetMap, String> {
        use std::io::Read;
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut text = String::new();
        file.take(gana_runtime::RetargetMap::MAX_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        gana_runtime::RetargetMap::decode(&text)
    })();
    match result {
        Ok(map) => character_animation_retarget(hwnd, preview, false, Some(&map)),
        Err(error) => {
            preview.view.status = error.clone();
            alert(hwnd, &error);
        }
    }
}

fn character_retarget_map_template(
    hwnd: Handle,
    preview: &mut crate::character_preview::CharacterPreview,
) {
    let Some(path) = choose_dialog(
        hwnd,
        true,
        wide("Gana retarget map (*.gana-retarget)\0*.gana-retarget\0All files (*.*)\0*.*\0"),
        wide("Save target joint mapping template"),
        "gana-retarget",
    ) else {
        return;
    };
    match preview
        .retarget_map_template()
        .and_then(|text| scene_io::save_text(&path, &text))
    {
        Ok(()) => {
            preview.set_file_notice("Map template saved");
            preview.view.status = "Edit the source column to match your source rig".into();
        }
        Err(error) => {
            preview.view.status = error.clone();
            alert(hwnd, &error);
        }
    }
}

fn character_take_dialog(
    hwnd: Handle,
    preview: &mut crate::character_preview::CharacterPreview,
    save: bool,
) {
    let Some(path) = choose_dialog(
        hwnd,
        save,
        wide("Gana character take (*.gana-take)\0*.gana-take\0All files (*.*)\0*.*\0"),
        wide(if save {
            "Save character take"
        } else {
            "Open character take"
        }),
        "gana-take",
    ) else {
        return;
    };
    let result = (|| -> Result<(), String> {
        if save {
            scene_io::save_text(&path, &preview.character_take_document()?)
        } else {
            let text = scene_io::read_scene_text(&path)?;
            preview.load_character_take_document(&text)
        }
    })();
    match result {
        Ok(()) => preview.set_file_notice(if save {
            "Morph clip saved"
        } else {
            "Morph clip loaded"
        }),
        Err(error) => {
            preview.view.status = error.clone();
            alert(hwnd, &error);
        }
    }
}

fn character_morph_dialog(
    hwnd: Handle,
    preview: &mut crate::character_preview::CharacterPreview,
    save: bool,
) {
    let Some(path) = choose_dialog(
        hwnd,
        save,
        wide("Gana morph animation (*.gana-morph)\0*.gana-morph\0All files (*.*)\0*.*\0"),
        wide(if save {
            "Save morph animation"
        } else {
            "Open morph animation"
        }),
        "gana-morph",
    ) else {
        return;
    };
    let result = (|| -> Result<(), String> {
        if save {
            scene_io::save_text(&path, &preview.morph_animation_document()?)
        } else {
            use std::io::Read;
            let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
            let mut text = String::new();
            file.read_to_string(&mut text).map_err(|e| e.to_string())?;
            preview.load_morph_animation_document(&text)
        }
    })();
    match result {
        Ok(()) => preview.set_file_notice(if save {
            "Morph clip saved"
        } else {
            "Morph clip loaded"
        }),
        Err(error) => {
            preview.view.status = error.clone();
            alert(hwnd, &error);
        }
    }
}

fn character_expression_dialog(
    hwnd: Handle,
    preview: &mut crate::character_preview::CharacterPreview,
    save: bool,
) {
    let Some(path) = choose_dialog(
        hwnd,
        save,
        wide("Gana facial expression (*.gana-face)\0*.gana-face\0All files (*.*)\0*.*\0"),
        wide(if save {
            "Save facial expression"
        } else {
            "Open facial expression"
        }),
        "gana-face",
    ) else {
        return;
    };
    let result = (|| -> Result<(), String> {
        if save {
            scene_io::save_text(&path, &preview.facial_expression().encode())
        } else {
            use std::io::Read;
            let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
            let mut text = String::new();
            file.take(gana_core::FacialExpression::MAX_BYTES as u64 + 1)
                .read_to_string(&mut text)
                .map_err(|e| e.to_string())?;
            preview.set_facial_expression(&gana_core::FacialExpression::decode(&text)?)
        }
    })();
    match result {
        Ok(()) => preview.set_file_notice(if save {
            "Expression saved"
        } else {
            "Expression loaded"
        }),
        Err(error) => {
            preview.view.status = error.clone();
            alert(hwnd, &error);
        }
    }
}

fn character_animation_export(
    hwnd: Handle,
    preview: &mut crate::character_preview::CharacterPreview,
) {
    let result = preview.animation_document();
    let text = match result {
        Ok(text) => text,
        Err(error) => {
            preview.view.status = error.clone();
            alert(hwnd, &error);
            return;
        }
    };
    let Some(path) = choose_dialog(
        hwnd,
        true,
        wide("Gana animation (*.gana-animation)\0*.gana-animation\0All files (*.*)\0*.*\0"),
        wide("Export skeletal animation"),
        "gana-animation",
    ) else {
        return;
    };
    match scene_io::save_text(&path, &text) {
        Ok(()) => {
            preview.set_file_notice("Clip exported");
            preview.view.status = "Skeletal animation exported".into();
        }
        Err(error) => {
            preview.view.status = error.clone();
            alert(hwnd, &error);
        }
    }
}

fn character_offsets_dialog(
    hwnd: Handle,
    preview: &mut crate::character_preview::CharacterPreview,
    save: bool,
) {
    let Some(path) = choose_dialog(
        hwnd,
        save,
        wide("Gana joint offsets (*.gana-offsets)\0*.gana-offsets\0All files (*.*)\0*.*\0"),
        wide(if save {
            "Save joint offsets"
        } else {
            "Open joint offsets"
        }),
        "gana-offsets",
    ) else {
        return;
    };
    let result = (|| -> Result<(), String> {
        if save {
            scene_io::save_text(&path, &preview.offset_document()?.encode()?)?;
        } else {
            use std::io::Read;
            let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
            let mut text = String::new();
            file.take(gana_core::JointRotationOffsets::MAX_BYTES as u64 + 1)
                .read_to_string(&mut text)
                .map_err(|e| e.to_string())?;
            preview.load_offsets(&gana_core::JointRotationOffsets::decode(&text)?)?;
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            preview.set_file_notice(if save { "Saved" } else { "Loaded" });
            preview.view.status = if save {
                "Joint offsets saved"
            } else {
                "Joint offsets loaded"
            }
            .into()
        }
        Err(error) => {
            preview.view.status = error.clone();
            alert(hwnd, &error);
        }
    }
}
fn localization_dialog(hwnd: Handle, editor: &mut Editor, save: bool) {
    let Some(path) = choose_dialog(
        hwnd,
        save,
        wide(
            "Gana localization (*.gana-localization)\0*.gana-localization\0All files (*.*)\0*.*\0",
        ),
        wide(if save {
            "Save localization catalog"
        } else {
            "Open localization catalog"
        }),
        "gana-localization",
    ) else {
        return;
    };
    let result = (|| -> Result<(), String> {
        if save {
            scene_io::save_text(&path, &editor.localization.encode()?)?;
        } else {
            use std::io::Read;
            let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
            let mut text = String::new();
            file.take(gana_core::scene_io::MAX_SCENE_LOCALIZATION_BYTES as u64 + 1)
                .read_to_string(&mut text)
                .map_err(|e| e.to_string())?;
            editor.localization = gana_runtime::LocalizationCatalog::decode(&text)?;
        }
        Ok(())
    })();
    editor.status = match result {
        Ok(()) if save => "Localization catalog saved".into(),
        Ok(()) => "Localization catalog loaded".into(),
        Err(error) => {
            alert(hwnd, &error);
            error
        }
    };
}

fn cinematic_timeline_dialog(hwnd: Handle, editor: &mut Editor, save: bool) {
    let encoded = if save {
        match editor
            .cinematic_timeline()
            .and_then(|timeline| timeline.encode())
        {
            Ok(text) => Some(text),
            Err(error) => {
                editor.status = error.clone();
                alert(hwnd, &error);
                return;
            }
        }
    } else {
        None
    };
    let Some(path) = choose_dialog(
        hwnd,
        save,
        wide("Gana cinematic (*.gana-cinematic)\0*.gana-cinematic\0All files (*.*)\0*.*\0"),
        wide(if save {
            "Save cinematic timeline"
        } else {
            "Load cinematic timeline"
        }),
        "gana-cinematic",
    ) else {
        return;
    };
    let result = if let Some(text) = encoded {
        std::fs::write(path, text)
            .map_err(|error| error.to_string())
            .map(|()| editor.status = "Cinematic timeline saved".into())
    } else {
        use std::io::Read;
        (|| -> Result<(), String> {
            let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
            let mut text = String::new();
            file.take(32 * 1024 * 1024 + 1)
                .read_to_string(&mut text)
                .map_err(|error| error.to_string())?;
            editor.load_cinematic_timeline(&text)
        })()
    };
    if let Err(error) = result {
        editor.status = "Cinematic timeline file operation failed".into();
        alert(hwnd, &error);
    }
}

fn camera_sequence_dialog(hwnd: Handle, editor: &mut Editor, save: bool) {
    if save && editor.camera_keys.is_empty() {
        editor.status = "Capture a camera key first".into();
        return;
    }
    let Some(path) = choose_dialog(
        hwnd,
        save,
        wide("Gana camera sequence (*.gana-camera)\0*.gana-camera\0All files (*.*)\0*.*\0"),
        wide(if save {
            "Save camera sequence"
        } else {
            "Load camera sequence"
        }),
        "gana-camera",
    ) else {
        return;
    };
    let result = if save {
        editor
            .encode_camera_sequence()
            .and_then(|text| std::fs::write(&path, text).map_err(|error| error.to_string()))
            .map(|()| editor.status = "Camera sequence saved".into())
    } else {
        use std::io::Read;
        (|| -> Result<(), String> {
            let file = std::fs::File::open(&path).map_err(|error| error.to_string())?;
            let mut text = String::new();
            file.take(16 * 1024 * 1024 + 1)
                .read_to_string(&mut text)
                .map_err(|error| error.to_string())?;
            editor.load_camera_sequence(&text)
        })()
    };
    if let Err(error) = result {
        editor.status = "Camera sequence file operation failed".into();
        alert(hwnd, &error);
    }
}

fn choose_prefab(hwnd: Handle, save: bool) -> Option<PathBuf> {
    choose_dialog(
        hwnd,
        save,
        wide("Gana prefab (*.gana-prefab)\0*.gana-prefab\0All files (*.*)\0*.*\0"),
        wide(if save { "Save prefab" } else { "Place prefab" }),
        "gana-prefab",
    )
}
fn heightmap_dialog(hwnd: Handle, save: bool) -> Option<PathBuf> {
    choose_dialog(
        hwnd,
        save,
        wide("Binary PGM heightmap (*.pgm)\0*.pgm\0All files (*.*)\0*.*\0"),
        wide(if save {
            "Export heightmap"
        } else {
            "Import heightmap"
        }),
        "pgm",
    )
}
fn import_layer_image(hwnd: Handle, e: &mut Editor) {
    let Some(path) = choose_dialog(
        hwnd,
        false,
        wide("PNG image (*.png)\0*.png\0All files (*.*)\0*.*\0"),
        wide("Import terrain layer image"),
        "png",
    ) else {
        return;
    };
    match gana_assets::import_terrain_texture(&path) {
        Ok(texture) => e.set_terrain_layer_texture(Some(texture)),
        Err(error) => {
            e.status = "Terrain image import failed".into();
            alert(hwnd, &error);
        }
    }
}
fn import_heightmap(hwnd: Handle, e: &mut Editor) {
    let Some(path) = choose_dialog(
        hwnd,
        false,
        wide("Heightmap (*.pgm;*.png;*.tif;*.tiff)\0*.pgm;*.png;*.tif;*.tiff\0All files (*.*)\0*.*\0"),
        wide("Import heightmap"),
        "pgm",
    ) else {
        return;
    };
    match crate::heightmap_import::Import::open(&path) {
        Ok(import) => {
            e.commit_edit();
            e.heightmap_import = Some(import);
        }
        Err(error) => {
            e.status = "Heightmap import failed".into();
            alert(hwnd, &error);
        }
    }
}

fn heightmap_modal_input(hwnd: Handle, e: &mut Editor, msg: u32, wp: usize, lp: isize) -> bool {
    use crate::heightmap_import::{Import, FIELD_STEP, FIELD_Y, IMPORT_Y};
    if e.heightmap_import.is_none() {
        return false;
    }
    if msg == CHAR {
        if let Some(ch) = char::from_u32(wp as u32) {
            e.edit_char(ch);
        }
    } else if msg == KEY {
        match wp {
            27 if e.edit.is_some() => e.edit = None,
            27 => {
                e.heightmap_import = None;
                unsafe {
                    KillTimer(hwnd, 19);
                }
            }
            13 => e.commit_edit(),
            9 if e
                .heightmap_import
                .as_ref()
                .is_some_and(|m| m.task.is_none()) =>
            {
                let next = match e.edit.as_ref().map(|v| v.field) {
                    Some(Field::HeightmapOption(i)) => (i + 1) % 4,
                    _ => 0,
                };
                e.commit_edit();
                e.begin_edit(Field::HeightmapOption(next));
            }
            _ => {}
        }
    } else if msg == DOWN || msg == DOUBLE {
        let (x, y) = xy(lp);
        let (w, h) = dimensions(hwnd);
        let r = Import::rect(w, h);
        let (x, y) = (x - r.x, y - r.y);
        e.commit_edit();
        if (0..r.width).contains(&x) && (0..r.height).contains(&y) {
            let index = (y - FIELD_Y).div_euclid(FIELD_STEP);
            if (0..4).contains(&index) && e.heightmap_import.as_ref().unwrap().task.is_none() {
                e.begin_edit(Field::HeightmapOption(index as usize));
            } else if (IMPORT_Y..IMPORT_Y + 32).contains(&y) {
                if x >= r.width - 110 {
                    e.heightmap_import = None;
                    unsafe {
                        KillTimer(hwnd, 19);
                    }
                } else if x >= 12 {
                    let import = e.heightmap_import.as_mut().unwrap();
                    if import.task.is_none() {
                        if let Err(error) = import.start(&e.scene) {
                            import.error = Some(error);
                        } else if unsafe { SetTimer(hwnd, 19, 100, 0) } == 0 {
                            import.task = None;
                            import.error = Some("Could not start import polling".into());
                        }
                    }
                }
            }
        }
    } else if !matches!(msg, UP | RIGHT_DOWN | RIGHT_UP | WHEEL | KEY_UP) {
        return false;
    }
    invalidate(hwnd);
    true
}

fn poll_heightmap_import(hwnd: Handle, e: &mut Editor) {
    let result = e
        .heightmap_import
        .as_ref()
        .and_then(|m| m.task.as_ref())
        .map(|rx| rx.try_recv());
    match result {
        Some(Err(std::sync::mpsc::TryRecvError::Empty)) => return,
        Some(Ok(Ok(prepared))) if e.scene == prepared.original => {
            e.checkpoint();
            e.scene = prepared.scene;
            e.selected = prepared
                .objects
                .first()
                .and_then(|id| e.scene.objects.iter().position(|o| o.id == *id));
            e.reveal_selection();
            e.status = format!("Imported {} terrain tiles", prepared.objects.len());
            e.heightmap_import = None;
        }
        other => {
            if let Some(import) = e.heightmap_import.as_mut() {
                import.task = None;
                import.error = Some(match other {
                    Some(Ok(Ok(_))) => "Scene changed during import. Try again.".into(),
                    Some(Ok(Err(error))) => error,
                    _ => "Heightmap worker stopped".into(),
                });
            }
        }
    }
    unsafe {
        KillTimer(hwnd, 19);
    }
    invalidate(hwnd);
}
fn export_heightmap(hwnd: Handle, e: &mut Editor) {
    let field = e
        .selected
        .and_then(|i| e.scene.objects.get(i))
        .and_then(|o| o.mesh)
        .and_then(|id| e.scene.terrain(id));
    let Some(field) = field else {
        e.status = "Select a terrain first".into();
        return;
    };
    let Some(path) = heightmap_dialog(hwnd, true) else {
        return;
    };
    match std::fs::write(path, field.encode_pgm()) {
        Ok(()) => e.status = "Heightmap exported".into(),
        Err(error) => {
            e.status = "Heightmap export failed".into();
            alert(hwnd, &error.to_string());
        }
    }
}
fn choose_dialog(
    hwnd: Handle,
    save: bool,
    filter: Vec<u16>,
    title: Vec<u16>,
    extension: &str,
) -> Option<PathBuf> {
    let ext = wide(extension);
    let mut buffer = vec![0u16; 32768];
    let mut data: OpenFileName = unsafe { std::mem::zeroed() };
    data.size = std::mem::size_of::<OpenFileName>() as u32;
    data.owner = hwnd;
    data.filter = filter.as_ptr();
    data.filter_index = 1;
    data.file = buffer.as_mut_ptr();
    data.max_file = buffer.len() as u32;
    data.title = title.as_ptr();
    data.default_ext = ext.as_ptr();
    data.flags = 0x00080000 | 0x800 | if save { 2 } else { 0x1000 };
    let ok = unsafe {
        if save {
            GetSaveFileNameW(&mut data)
        } else {
            GetOpenFileNameW(&mut data)
        }
    };
    if ok == 0 {
        return None;
    }
    let end = buffer.iter().position(|v| *v == 0).unwrap_or(buffer.len());
    Some(PathBuf::from(OsString::from_wide(&buffer[..end])))
}
fn save_prefab(hwnd: Handle, e: &mut Editor) {
    let Some(root) = e
        .selected
        .and_then(|i| e.scene.objects.get(i))
        .map(|o| o.id)
    else {
        e.status = "Select a hierarchy first".into();
        return;
    };
    let prefab = match gana_core::prefab::Prefab::from_scene(&e.scene, root) {
        Ok(prefab) => prefab,
        Err(error) => {
            e.status = "Prefab capture failed".into();
            alert(hwnd, &error);
            return;
        }
    };
    let Some(path) = choose_prefab(hwnd, true) else {
        return;
    };
    match prefab.save(&path) {
        Ok(()) => e.status = "Prefab saved".into(),
        Err(error) => {
            e.status = "Prefab save failed".into();
            alert(hwnd, &error);
        }
    }
}
fn place_prefab(hwnd: Handle, e: &mut Editor) {
    let Some(path) = choose_prefab(hwnd, false) else {
        return;
    };
    let path = match path.canonicalize() {
        Ok(path) => path,
        Err(error) => {
            e.status = "Prefab file unavailable".into();
            alert(hwnd, &error.to_string());
            return;
        }
    };
    let result = load_prefab(&path);
    match (result, path.to_str()) {
        (Ok(prefab), Some(path)) => e.place_prefab(&prefab, path.to_owned()),
        (Err(error), _) => {
            e.status = "Prefab open failed".into();
            alert(hwnd, &error);
        }
        (_, None) => e.status = "Prefab path must be valid Unicode".into(),
    }
}
fn load_prefab(path: &std::path::Path) -> Result<gana_core::prefab::Prefab, String> {
    gana_core::prefab::Prefab::decode(&scene_io::read_scene_text(path)?)
}
fn update_prefab(hwnd: Handle, e: &mut Editor, revert: bool, apply: bool) {
    let Some(link) = e.selected_prefab_link() else {
        e.status = "Select a linked prefab object first".into();
        return;
    };
    let path = std::path::Path::new(&link.path);
    let prefab = match load_prefab(path) {
        Ok(prefab) => prefab,
        Err(error) => {
            e.status = "Prefab open failed".into();
            alert(hwnd, &error);
            return;
        }
    };
    if !apply {
        e.sync_prefab(&prefab, link.root, revert);
        return;
    }
    let result = (|| -> Result<_, String> {
        let updated = prefab.apply_linked(&e.scene, link.root)?;
        let mut next = e.scene.clone();
        updated.sync_linked(&mut next, link.root, true)?;
        Ok((updated, next))
    })();
    let (updated, next) = match result {
        Ok(value) => value,
        Err(error) => {
            e.status = error.clone();
            alert(hwnd, &error);
            return;
        }
    };
    let confirmed = unsafe {
        MessageBoxW(hwnd, wide(&format!("Replace this prefab file with the selected instance's overrides?\n\n{}\n\nThis file change cannot be undone with scene undo.", link.path)).as_ptr(), wide("Apply prefab overrides").as_ptr(), 0x04 | 0x30) == 6
    };
    if !confirmed {
        return;
    }
    match updated.save(path) {
        Ok(()) => {
            e.checkpoint();
            e.scene = next;
            e.status = "Prefab overrides applied to file".into();
        }
        Err(error) => {
            e.status = "Prefab save failed".into();
            alert(hwnd, &error);
        }
    }
}
fn poll_prefabs(
    e: &mut Editor,
    files: &mut HashMap<String, Option<(SystemTime, u64)>>,
    checked: &mut Instant,
) {
    if !e.prefab_auto_sync
        || e.drag.is_some()
        || e.edit.is_some()
        || e.parenting.is_some()
        || e.distance_source.is_some()
        || checked.elapsed().as_secs() < 2
    {
        return;
    }
    *checked = Instant::now();
    let mut paths: HashMap<String, Vec<u64>> = HashMap::new();
    for link in &e.scene.prefab_links {
        paths.entry(link.path.clone()).or_default().push(link.root);
    }
    files.retain(|path, _| paths.contains_key(path));
    for (path, roots) in paths {
        let signature = std::fs::metadata(&path)
            .ok()
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        if files.get(&path) == Some(&signature) {
            continue;
        }
        files.insert(path.clone(), signature);
        if signature.is_none() {
            e.status = "Prefab file unavailable -- existing instances kept".into();
            continue;
        }
        let result = (|| -> Result<Scene, String> {
            let prefab = load_prefab(std::path::Path::new(&path))?;
            let mut next = e.scene.clone();
            for root in roots {
                prefab.sync_linked(&mut next, root, false)?;
            }
            Ok(next)
        })();
        match result {
            Ok(next) if next != e.scene => {
                e.checkpoint();
                e.scene = next;
                e.status = "Prefab changes synced -- local overrides kept".into();
            }
            Ok(_) => {}
            Err(error) => e.status = format!("Prefab sync skipped -- {error}"),
        }
    }
}

fn save(hwnd: Handle, e: &mut Editor, save_as: bool) -> bool {
    let path = if save_as || e.path.is_none() {
        choose_file(hwnd, true, false)
    } else {
        e.path.clone()
    };
    let Some(path) = path else { return false };
    let result = if path.is_dir() {
        let roots = e.virtual_texture_roots();
        let roots: Vec<_> = roots.iter().map(|p| p.as_path()).collect();
        gana_assets::update_bundle_with_virtual_textures(&path, &e.scene, &roots)
    } else {
        let roots = e.virtual_texture_roots();
        let roots: Vec<_> = roots.iter().map(|p| p.as_path()).collect();
        let destination = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(std::path::Path::new("."));
        gana_assets::copy_scene_audio_streams(&e.scene, &roots, destination)
            .and_then(|()| scene_io::save(&path, &e.scene))
    };
    match result {
        Ok(()) => {
            e.set_scene_path(Some(path));
            e.dirty = false;
            e.status = "Scene saved".into();
            true
        }
        Err(err) => {
            e.status = "Save failed".into();
            alert(hwnd, &err);
            false
        }
    }
}

fn scene_bundle_dialog(hwnd: Handle, e: &mut Editor, save: bool) {
    if save {
        let Some(path) = choose_dialog(
            hwnd,
            true,
            wide("Gana scene bundle (*.gana-bundle)\0*.gana-bundle\0\0"),
            wide("Save scene as a new bundle"),
            "gana-bundle",
        ) else {
            return;
        };
        let roots = e.virtual_texture_roots();
        let roots: Vec<_> = roots.iter().map(|p| p.as_path()).collect();
        match gana_assets::save_bundle_with_virtual_textures(&path, &e.scene, &roots) {
            Ok(()) => {
                e.set_scene_path(Some(path));
                e.dirty = false;
                e.status = "Scene bundle saved".into();
            }
            Err(error) => {
                e.status = error.clone();
                alert(hwnd, &error);
            }
        }
    } else {
        let Some(path) = choose_folder(hwnd, "Choose a Gana scene bundle folder") else {
            return;
        };
        match scene_io::load_bundle(&path) {
            Ok(scene) if can_discard(hwnd, e) => {
                e.replace_scene(scene, Some(path));
                e.status = "Scene bundle opened".into();
            }
            Ok(_) => {}
            Err(error) => {
                e.status = error.clone();
                alert(hwnd, &error);
            }
        }
    }
}
fn can_discard(hwnd: Handle, e: &mut Editor) -> bool {
    e.commit_edit();
    if !can_discard_hlod(hwnd, e) {
        return false;
    }
    if !e.dirty {
        return true;
    }
    let answer = unsafe {
        MessageBoxW(
            hwnd,
            wide("Save changes to this scene?").as_ptr(),
            wide("gana").as_ptr(),
            0x23,
        )
    };
    match answer {
        6 => save(hwnd, e, false),
        7 => true,
        _ => false,
    }
}

fn can_discard_hlod(hwnd: Handle, e: &mut Editor) -> bool {
    if !e.hlod_dirty {
        return true;
    }
    let answer = unsafe {
        MessageBoxW(
            hwnd,
            wide("Save changes to the HLOD document?").as_ptr(),
            wide("Gana").as_ptr(),
            0x23,
        )
    };
    match answer {
        6 => hlod_file(hwnd, e, true),
        7 => true,
        _ => false,
    }
}

fn hlod_file(hwnd: Handle, e: &mut Editor, save: bool) -> bool {
    if !save && !can_discard_hlod(hwnd, e) {
        return false;
    }
    let Some(path) = choose_dialog(
        hwnd,
        save,
        wide("Gana HLOD (*.gana-hlod)\0*.gana-hlod\0All files (*.*)\0*.*\0"),
        wide(if save {
            "Save HLOD document"
        } else {
            "Open HLOD document"
        }),
        "gana-hlod",
    ) else {
        return false;
    };
    let result = if save {
        gana_runtime::HlodTree::encode(&e.scene, &e.hlod_groups)
            .and_then(|text| scene_io::save_text(&path, &text))
    } else {
        (|| -> Result<(), String> {
            if std::fs::metadata(&path)
                .map_err(|err| err.to_string())?
                .len()
                > 2 * 1024 * 1024
            {
                return Err("HLOD document is too large".into());
            }
            let text = std::fs::read_to_string(&path).map_err(|err| err.to_string())?;
            e.hlod_groups = gana_runtime::HlodTree::decode(&e.scene, &text)?;
            e.hlod_preview = true;
            Ok(())
        })()
    };
    match result {
        Ok(()) => {
            e.hlod_dirty = false;
            e.status = if save {
                "HLOD document saved"
            } else {
                "HLOD document opened"
            }
            .into();
            true
        }
        Err(error) => {
            e.status = error.clone();
            alert(hwnd, &error);
            false
        }
    }
}
fn open(hwnd: Handle, e: &mut Editor) {
    let Some(path) = choose_file(hwnd, false, false) else {
        return;
    };
    let result = scene_io::load_scene(&path);
    match result {
        Ok(scene) if can_discard(hwnd, e) => {
            e.replace_scene(scene, Some(path));
            e.status = "Scene opened".into();
        }
        Ok(_) => {}
        Err(err) => {
            e.status = "Open failed".into();
            alert(hwnd, &err);
        }
    }
}
fn import_mesh(hwnd: Handle, e: &mut Editor) {
    let Some(path) = choose_file(hwnd, false, true) else {
        return;
    };
    import_mesh_at(hwnd, e, path);
}
fn import_model_sections(hwnd: Handle, e: &mut Editor) {
    let Some(path) = choose_file(hwnd, false, true) else {
        return;
    };
    let path = match path.canonicalize() {
        Ok(path) => path,
        Err(error) => {
            alert(hwnd, &error.to_string());
            return;
        }
    };
    let Some(source_path) = path.to_str().map(str::to_owned) else {
        alert(hwnd, "Source path must be valid Unicode.");
        return;
    };
    match gana_assets::import_model_sections_snapshot(&path) {
        Ok((sections, _)) => e.import_mesh_sections(sections, Some(source_path)),
        Err(error) => {
            e.status = "Section import failed".into();
            alert(hwnd, &error);
        }
    }
}
fn import_static_model(
    path: &std::path::Path,
) -> Result<(gana_core::MeshAsset, Option<String>), String> {
    if let Some(root) = std::env::var_os("LOCALAPPDATA") {
        let cache = PathBuf::from(root)
            .join("Gana")
            .join("cache")
            .join("imports");
        let result = gana_assets::import_model_cached(path, &cache);
        result.map(|result| {
            let detail = match result.state {
                gana_assets::CacheState::Hit => {
                    format!("cache hit - {} external files", result.dependencies.len())
                }
                gana_assets::CacheState::Built => {
                    format!("cache built - {} external files", result.dependencies.len())
                }
                gana_assets::CacheState::Bypassed(reason) => format!("cache bypassed: {reason}"),
            };
            (result.asset, Some(detail))
        })
    } else {
        gana_assets::import_model_snapshot(path).map(|(asset, _)| (asset, None))
    }
}
fn import_mesh_at(hwnd: Handle, e: &mut Editor, path: PathBuf) {
    let path = match path.canonicalize() {
        Ok(path) => path,
        Err(error) => {
            e.status = "Source file unavailable".into();
            alert(hwnd, &error.to_string());
            return;
        }
    };
    if let Some(source) = e
        .scene
        .asset_sources
        .iter()
        .find(|s| std::path::Path::new(&s.path).canonicalize().ok().as_ref() == Some(&path))
    {
        if source.section.is_some() {
            let mut parts: Vec<_> = e
                .scene
                .asset_sources
                .iter()
                .filter(|part| part.path == source.path)
                .filter_map(|part| Some((part.section?.index, e.scene.asset(part.mesh)?.clone())))
                .collect();
            parts.sort_by_key(|(index, _)| *index);
            e.import_mesh_sections(parts.into_iter().map(|(_, asset)| asset).collect(), None);
            return;
        }
        let mesh = source.mesh;
        e.place_asset(mesh);
        return;
    }
    let result = import_static_model(&path);
    match result {
        Ok((asset, detail)) => {
            let Some(path) = path.to_str() else {
                e.status = "Source path must be valid Unicode".into();
                return;
            };
            e.import_with_source(asset, Some(path.to_owned()));
            if e.status == "Static mesh imported" {
                if let Some(detail) = detail {
                    e.status = format!("Static mesh imported -- {detail}");
                }
            }
        }
        Err(error) => {
            e.status = "Mesh import failed".into();
            alert(hwnd, &error);
        }
    }
}
fn choose_folder(hwnd: Handle, prompt: &str) -> Option<PathBuf> {
    unsafe {
        let initialized = CoInitializeEx(ptr::null_mut(), 2) >= 0;
        let title = wide(prompt);
        let mut display = [0u16; 260];
        let mut info = BrowseInfo {
            owner: hwnd,
            root: ptr::null(),
            display_name: display.as_mut_ptr(),
            title: title.as_ptr(),
            flags: 0x01 | 0x10 | 0x40,
            callback: ptr::null(),
            param: 0,
            image: 0,
        };
        let id = SHBrowseForFolderW(&mut info);
        let mut buffer = vec![0u16; 32768];
        let result = if !id.is_null() {
            let ok = SHGetPathFromIDListEx(id, buffer.as_mut_ptr(), buffer.len() as u32, 0) != 0;
            CoTaskMemFree(id);
            if ok {
                let len = buffer.iter().position(|&v| v == 0).unwrap_or(buffer.len());
                Some(PathBuf::from(OsString::from_wide(&buffer[..len])))
            } else {
                None
            }
        } else {
            None
        };
        if initialized {
            CoUninitialize();
        }
        result
    }
}

fn choose_asset_folder(hwnd: Handle) -> Option<PathBuf> {
    choose_folder(hwnd, "Choose a folder containing project assets")
}

fn export_world_bundle(hwnd: Handle, e: &mut Editor) {
    let Some(parent) = choose_folder(
        hwnd,
        "Choose a parent folder for a new Gana World directory",
    ) else {
        return;
    };
    let root = parent.join("Gana World");
    let roots = e.virtual_texture_roots();
    let roots: Vec<_> = roots.iter().map(|path| path.as_path()).collect();
    e.status =
        match gana_assets::export_world_with_virtual_textures(&root, &e.scene, &roots, |staging| {
            gana_runtime::WorldBundle::export_new_with_asset_bundles(
                staging,
                &e.scene,
                e.world_cell_size,
            )
            .map(|_| ())
        }) {
            Ok(_) => format!("World exported to {}", root.display()),
            Err(error) => {
                alert(hwnd, &error);
                error
            }
        };
}
fn show_project_assets(e: &mut Editor) {
    if e.project_catalog.is_none() {
        e.status = "Open an asset folder first".into();
        return;
    }
    e.asset_view = false;
    e.project_view = false;
    e.browser.query.clear();
    e.browser.scroll = 0;
    e.dock.bottom_height = e.dock.bottom_height.max(204);
    e.status = "Project assets shown".into();
}
fn scan_project_assets(e: &mut Editor, root: &std::path::Path) {
    match crate::catalog_scan::CatalogScanJob::start(root) {
        Ok(job) => {
            e.catalog_scan = Some(job);
            e.status = "Scanning project assets".into();
        }
        Err(error) => e.status = format!("Asset scan failed - {error}"),
    }
}

fn poll_project_scan(hwnd: Option<Handle>, e: &mut Editor) -> bool {
    let Some(job) = e.catalog_scan.as_ref() else {
        return false;
    };
    match job.poll() {
        Some(Ok((content, catalog))) => {
            e.catalog_scan = None;
            let switching = e
                .project_catalog
                .as_ref()
                .is_some_and(|old| old.root != catalog.root);
            if switching && (e.project_registry.dirty() || e.project_registry.indexing()) {
                let allowed = hwnd.is_some_and(|hwnd| can_discard_project_registry(hwnd, e));
                if !allowed {
                    e.status = "Asset folder switch cancelled".into();
                    return false;
                }
            }
            let count = catalog.assets.len();
            if e.project_catalog
                .as_ref()
                .is_none_or(|old| old.root != catalog.root)
            {
                e.project_registry = Default::default();
            }
            e.project_catalog = Some(catalog);
            e.content_catalog = Some(content);
            e.paged_catalog = None;
            if let Some(hwnd) = hwnd {
                unsafe {
                    KillTimer(hwnd, 16);
                }
            }
            e.browser.invalidate_catalog_search();
            e.content_focus = None;
            // Scanning updates the catalog. Opening Content remains an explicit action.
            e.status = format!("Project assets -- {count} models");
        }
        Some(Err(error)) => {
            e.catalog_scan = None;
            e.status = format!("Asset scan failed - {error}");
        }
        None => {
            e.status = format!("Scanning project assets - {} entries", job.entries());
            return true;
        }
    }
    false
}

fn schedule_project_scan(hwnd: Handle, e: &mut Editor) {
    if e.catalog_scan.is_some() && unsafe { SetTimer(hwnd, 15, 100, 0) } == 0 {
        e.catalog_scan = None;
        e.status = "Could not start asset scan polling".into();
    }
}

fn save_project_registry(hwnd: Handle, e: &mut Editor, save_as: bool) -> bool {
    if e.project_catalog.is_none() {
        e.status = "Open an asset folder first".into();
        return false;
    }
    let existing = if save_as {
        None
    } else {
        e.project_registry.file().map(PathBuf::from)
    };
    let path =
        existing.or_else(|| {
            choose_dialog(
        hwnd, true,
        wide("Gana asset registry (*.gana-registry)\0*.gana-registry\0All files (*.*)\0*.*\0"),
        wide("Save project asset registry"), "gana-registry",
    )
        });
    let Some(path) = path else {
        return false;
    };
    match e.project_registry.save(&path) {
        Ok(()) => {
            e.status = "Project asset registry saved".into();
            true
        }
        Err(error) => {
            e.status = "Registry save failed".into();
            alert(hwnd, &error);
            false
        }
    }
}

fn can_discard_project_registry(hwnd: Handle, e: &mut Editor) -> bool {
    if e.project_registry.indexing() {
        let answer = unsafe {
            MessageBoxW(
                hwnd,
                wide("Cancel project indexing? Unpublished results will be discarded.").as_ptr(),
                wide("Gana").as_ptr(),
                0x24,
            )
        };
        if answer != 6 {
            return false;
        }
        e.project_registry.cancel_index();
        unsafe {
            KillTimer(hwnd, 8);
        }
    }
    if !e.project_registry.dirty() {
        return true;
    }
    let answer = unsafe {
        MessageBoxW(
            hwnd,
            wide("Save changes to the project asset registry?").as_ptr(),
            wide("Gana").as_ptr(),
            0x23,
        )
    };
    match answer {
        6 => save_project_registry(hwnd, e, false),
        7 => true,
        _ => false,
    }
}

fn start_project_index(hwnd: Handle, e: &mut Editor) {
    if let Some(paged) = &e.paged_catalog {
        let (index, count) = paged.index_source();
        match e
            .project_registry
            .start_paged_index(index, &paged.root, count)
        {
            Ok(()) => {
                e.status = "Indexing disk-backed catalog in background".into();
                unsafe {
                    SetTimer(hwnd, 8, 100, 0);
                }
            }
            Err(error) => e.status = error,
        }
        return;
    }
    let Some(catalog) = e.project_catalog.as_ref() else {
        e.status = "Open an asset folder first".into();
        return;
    };
    match e.project_registry.start_index(catalog) {
        Ok(()) => {
            e.status = "Indexing project models in background".into();
            unsafe {
                SetTimer(hwnd, 8, 100, 0);
            }
        }
        Err(error) => e.status = error,
    }
}

fn start_project_watch(hwnd: Handle, e: &mut Editor) {
    let Some(root) = e.project_catalog.as_ref().map(|c| c.root.clone()) else {
        e.status = "Open an asset folder first".into();
        return;
    };
    match e.project_registry.start_watch(&root) {
        Ok(()) => {
            e.status = "Starting indexed asset watch".into();
            unsafe {
                SetTimer(hwnd, 9, 500, 0);
            }
        }
        Err(error) => e.status = error,
    }
}

fn poll_project_watch(hwnd: Handle, e: &mut Editor) {
    use crate::project_registry::WatchUpdate;
    match e.project_registry.poll_watch() {
        WatchUpdate::Unchanged => {}
        WatchUpdate::Ready => e.status = "Indexed asset watch is ready".into(),
        WatchUpdate::Changed(count) => {
            e.status = format!("{count} indexed files changed - review project asset changes");
        }
        WatchUpdate::Failed(error) => {
            unsafe {
                KillTimer(hwnd, 9);
            }
            e.status = error;
            return;
        }
        WatchUpdate::Stopped => {
            unsafe {
                KillTimer(hwnd, 9);
            }
            return;
        }
    }
    start_automatic_scene_reimport(hwnd, e);
}

fn start_automatic_scene_reimport(hwnd: Handle, e: &mut Editor) {
    if prepare_automatic_scene_reimport(e) {
        unsafe {
            SetTimer(hwnd, 10, 100, 0);
        }
    }
}

fn prepare_automatic_scene_reimport(e: &mut Editor) -> bool {
    if !e.automatic_scene_reimport
        || !e.project_registry.has_pending_changes()
        || e.scene_reimport.is_some()
        || e.play.is_some()
    {
        return false;
    }
    let Some(root) = e.project_catalog.as_ref().map(|c| c.root.clone()) else {
        return false;
    };
    let paths = match e.project_registry.pending_affected_paths() {
        Ok(paths) => paths,
        Err(error) => {
            e.project_registry.clear_pending_changes();
            e.status = error;
            return false;
        }
    };
    if paths.is_empty() {
        e.project_registry.clear_pending_changes();
        return false;
    }
    let sources = crate::scene_reimport::plan(&root, &paths, &e.scene);
    e.project_registry.clear_pending_changes();
    let sources = match sources {
        Ok(sources) if sources.is_empty() => return false,
        Ok(sources) => sources,
        Err(error) => {
            e.status = error;
            return false;
        }
    };
    match crate::scene_reimport::ReimportJob::start(&root, sources) {
        Ok(job) => {
            e.scene_reimport = Some(job);
            e.scene_reimport_automatic = true;
            e.status = "Automatically reimporting changed scene sources".into();
            true
        }
        Err(error) => {
            e.status = error;
            false
        }
    }
}

fn affected_scene_sources(e: &Editor) -> Result<(PathBuf, Vec<gana_core::AssetSource>), String> {
    let root = e
        .project_catalog
        .as_ref()
        .ok_or("Open an asset folder first")?
        .root
        .clone();
    let paths = e.project_registry.affected_paths()?;
    let sources = crate::scene_reimport::plan(&root, &paths, &e.scene)?;
    Ok((root, sources))
}

fn reimport_affected_sources(hwnd: Handle, e: &mut Editor, review: bool) {
    if e.scene_reimport.is_some() {
        e.status = "Scene reimport is already running".into();
        return;
    }
    let (root, sources) = match affected_scene_sources(e) {
        Ok(plan) => plan,
        Err(error) => {
            e.status = error;
            return;
        }
    };
    if sources.is_empty() {
        e.status = "No changed indexed sources match this scene".into();
        return;
    }
    if review {
        let paths = sources
            .iter()
            .map(|s| s.path.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        unsafe {
            MessageBoxW(
                hwnd,
                wide(&paths).as_ptr(),
                wide("Affected scene sources").as_ptr(),
                0x40,
            );
        }
        return;
    }
    if e.play.is_some() {
        e.status = "Stop play mode before reimporting".into();
        return;
    }
    let answer = unsafe {
        MessageBoxW(hwnd,
        wide(&format!("Reimport {} affected scene sources in batches? Applied batches can be undone. Existing LOD chains may need rebuilding.", sources.len())).as_ptr(),
        wide("Reimport scene sources").as_ptr(), 0x24)
    };
    if answer != 6 {
        return;
    }
    match crate::scene_reimport::ReimportJob::start(&root, sources) {
        Ok(job) => {
            e.scene_reimport = Some(job);
            e.scene_reimport_automatic = false;
            e.status = "Reimporting affected sources in background".into();
            unsafe {
                SetTimer(hwnd, 10, 100, 0);
            }
        }
        Err(error) => e.status = error,
    }
}

fn poll_scene_reimport(hwnd: Handle, e: &mut Editor) {
    let Some(job) = e.scene_reimport.as_mut() else {
        unsafe {
            KillTimer(hwnd, 10);
        }
        return;
    };
    if e.play.is_some() {
        return;
    }
    let result = match job.poll() {
        Ok(None) => {
            if let Some((completed, total)) = job.take_progress() {
                e.status = format!("Reimporting affected sources - {completed}/{total}");
            }
            return;
        }
        Ok(Some(batch)) => batch,
        Err(error) => {
            e.scene_reimport = None;
            e.scene_reimport_automatic = false;
            unsafe {
                KillTimer(hwnd, 10);
            }
            e.status = error;
            return;
        }
    };
    let (mut next, mut summary) =
        crate::scene_reimport::apply(&e.scene, &e.hlod_groups, result.results);
    crate::scene_reimport::apply_sections(&mut next, &e.hlod_groups, result.sections, &mut summary);
    let refreshed_sources = std::mem::take(&mut summary.refreshed_sources);
    if summary.applied > 0 {
        e.checkpoint();
        e.scene = next;
        if !summary.stale_hlod.is_empty() {
            e.hlod_preview = false;
            e.hlod_dirty = true;
        }
    }
    let job = e.scene_reimport.as_mut().unwrap();
    job.record(summary);
    if !result.last {
        e.status = "Applied a scene reimport batch - continuing".into();
        schedule_reimport_registry_refresh(hwnd, e, refreshed_sources);
        return;
    }
    let summary = job.take_summary();
    let automatic = e.scene_reimport_automatic;
    e.scene_reimport_automatic = false;
    e.scene_reimport = None;
    unsafe {
        KillTimer(hwnd, 10);
    }
    e.status = format!(
        "Reimported {} sources - {} unchanged, {} skipped, {} LOD chains removed{}",
        summary.applied,
        summary.unchanged,
        summary.skipped.len(),
        summary.lods_removed,
        if !summary.stale_hlod.is_empty() {
            " - rebuild affected HLOD proxies"
        } else {
            ""
        }
    );
    if !automatic && !summary.skipped.is_empty() {
        let details = summary
            .skipped
            .iter()
            .take(10)
            .map(|s| s.chars().take(240).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        alert(hwnd, &format!("{}\n\n{details}", e.status));
    }
    if automatic && !summary.skipped.is_empty() {
        e.status.push_str(&format!(
            " - {}",
            summary.skipped[0].chars().take(160).collect::<String>()
        ));
    }
    if !automatic && !summary.stale_hlod.is_empty() && summary.stale_hlod.len() <= 64 {
        let answer = unsafe {
            MessageBoxW(
                            hwnd,
                            wide(&format!(
                                "Rebuild {} affected HLOD proxies now? This replaces them with full-detail bakes and supports undo.",
                                summary.stale_hlod.len()
                            )).as_ptr(),
                            wide("Rebuild affected HLOD proxies").as_ptr(),
                            0x24,
                        )
        };
        if answer == 6 {
            e.bake_affected_hlod(&summary.stale_hlod);
            schedule_hlod_bake(hwnd, e);
        }
    }
    schedule_reimport_registry_refresh(hwnd, e, refreshed_sources);
}

fn schedule_reimport_registry_refresh(
    hwnd: Handle,
    e: &mut Editor,
    sources: std::collections::BTreeMap<String, crate::project_registry::RefreshExpectation>,
) {
    if let Some(root) = e
        .project_catalog
        .as_ref()
        .map(|catalog| catalog.root.clone())
    {
        match e.project_registry.start_reimport_refresh(&root, sources) {
            Ok(true) => {
                if unsafe { SetTimer(hwnd, 8, 100, 0) } == 0 {
                    e.project_registry.cancel_index();
                    e.status.push_str(" - could not schedule registry refresh");
                }
            }
            Ok(false) => {}
            Err(error) => e
                .status
                .push_str(&format!(" - registry refresh deferred: {error}")),
        }
    }
}

fn schedule_hlod_bake(hwnd: Handle, e: &mut Editor) {
    if e.hlod_bake_job.is_some() && unsafe { SetTimer(hwnd, 11, 100, 0) } == 0 {
        e.cancel_hlod_bake();
        e.status = "Could not start HLOD bake polling".into();
    }
}

fn poll_project_index(hwnd: Handle, e: &mut Editor) {
    use crate::project_registry::IndexUpdate;
    match e.project_registry.poll_index() {
        Some(IndexUpdate::Unchanged) => {}
        Some(IndexUpdate::Running { completed, total }) => {
            e.status = format!("Indexing project models - {completed}/{total}");
        }
        Some(IndexUpdate::Finished {
            indexed,
            failed,
            unavailable,
            errors,
        }) => {
            if !e.project_registry.indexing() {
                unsafe {
                    KillTimer(hwnd, 8);
                }
            }
            e.status = format!(
                "Indexed {indexed} models - {failed} failed, {unavailable} unavailable files"
            );
            if !errors.is_empty() {
                alert(hwnd, &format!("{}\n\n{}", e.status, errors.join("\n")));
            }
        }
        Some(IndexUpdate::Failed(error)) => {
            if !e.project_registry.indexing() {
                unsafe {
                    KillTimer(hwnd, 8);
                }
            }
            e.status = error;
        }
        None => unsafe {
            KillTimer(hwnd, 8);
        },
    }
}

fn load_project_registry(hwnd: Handle, e: &mut Editor) {
    if e.project_catalog.is_none() {
        e.status = "Open an asset folder first".into();
        return;
    }
    let Some(path) = choose_dialog(
        hwnd,
        false,
        wide("Gana asset registry (*.gana-registry)\0*.gana-registry\0All files (*.*)\0*.*\0"),
        wide("Load project asset registry"),
        "gana-registry",
    ) else {
        return;
    };
    if !can_discard_project_registry(hwnd, e) {
        return;
    }
    match e.project_registry.load(&path) {
        Ok(()) => e.status = "Project asset registry loaded".into(),
        Err(error) => {
            e.status = "Registry load failed".into();
            alert(hwnd, &error);
        }
    }
}

fn index_project_model(hwnd: Handle, e: &mut Editor) {
    let Some(root) = e.project_catalog.as_ref().map(|c| c.root.clone()) else {
        e.status = "Open an asset folder first".into();
        return;
    };
    match e.project_registry.start_focused_index(&root) {
        Ok(()) => {
            e.status = "Indexing focused model in background".into();
            unsafe {
                SetTimer(hwnd, 8, 100, 0);
            }
        }
        Err(error) => {
            e.status = "Model indexing failed".into();
            alert(hwnd, &error);
        }
    }
}

fn inspect_project_impact(hwnd: Handle, e: &mut Editor) {
    match e.project_registry.report() {
        Ok(report) => unsafe {
            MessageBoxW(
                hwnd,
                wide(&report).as_ptr(),
                wide("Project dependency impact").as_ptr(),
                0x40,
            );
            e.status = "Project dependency impact shown".into();
        },
        Err(error) => e.status = error,
    }
}

fn save_dependency_index(hwnd: Handle, e: &mut Editor) {
    if e.dependency_job.is_some() {
        e.status = "A dependency snapshot operation is already running".into();
        return;
    }
    let registry = match e.project_registry.dependency_snapshot() {
        Ok(registry) => registry,
        Err(error) => {
            e.status = error;
            return;
        }
    };
    let Some(path) = choose_dialog(
        hwnd, true,
        wide("Gana dependency snapshot (*.gana-dependencies)\0*.gana-dependencies\0All files (*.*)\0*.*\0"),
        wide("Export dependency snapshot"), "gana-dependencies",
    ) else { return; };
    start_dependency_job(hwnd, e, || {
        crate::dependency_job::DependencyJob::export(registry, path)
    });
}

fn inspect_disk_dependency_impact(hwnd: Handle, e: &mut Editor) {
    if e.dependency_job.is_some() {
        e.status = "A dependency snapshot operation is already running".into();
        return;
    }
    let source = if let Some(index) = e.content_focus {
        e.content_catalog
            .as_ref()
            .and_then(|c| c.assets.get(index))
            .map(|a| a.relative_path.to_string_lossy().replace('\\', "/"))
    } else if e.details.project_mode {
        e.project_registry.focused().map(str::to_owned)
    } else {
        None
    };
    let Some(source) = source else {
        e.status = "Select a project model or content source first".into();
        return;
    };
    let Some(path) = choose_dialog(
        hwnd, false,
        wide("Gana dependency snapshot (*.gana-dependencies)\0*.gana-dependencies\0All files (*.*)\0*.*\0"),
        wide("Open dependency snapshot"), "gana-dependencies",
    ) else { return; };
    start_dependency_job(hwnd, e, || {
        crate::dependency_job::DependencyJob::inspect(path, source)
    });
}

fn start_dependency_job(
    hwnd: Handle,
    e: &mut Editor,
    start: impl FnOnce() -> Result<crate::dependency_job::DependencyJob, String>,
) {
    if unsafe { SetTimer(hwnd, 17, 100, 0) } == 0 {
        e.status = "Could not start dependency operation polling".into();
        return;
    }
    match start() {
        Ok(job) => {
            e.dependency_job = Some(job);
            e.status = "Processing dependency snapshot in background".into();
        }
        Err(error) => {
            unsafe {
                KillTimer(hwnd, 17);
            }
            e.status = error;
        }
    }
}

fn poll_dependency_job(hwnd: Handle, e: &mut Editor) -> bool {
    use crate::dependency_job::Outcome;
    let Some(result) = e.dependency_job.as_ref().and_then(|job| job.poll()) else {
        return false;
    };
    e.dependency_job = None;
    unsafe {
        KillTimer(hwnd, 17);
    }
    match result {
        Ok(Outcome::Exported(path)) => {
            e.status = format!("Dependency snapshot exported to {}", path.display())
        }
        Ok(Outcome::Impact(report)) => {
            unsafe {
                MessageBoxW(
                    hwnd,
                    wide(&report).as_ptr(),
                    wide("Dependency snapshot impact").as_ptr(),
                    0x40,
                );
            }
            e.status = "Dependency snapshot impact shown".into();
        }
        Err(error) => {
            e.status = "Dependency snapshot operation failed".into();
            alert(hwnd, &error);
        }
    }
    true
}

fn build_virtual_texture(hwnd: Handle, e: &mut Editor, usage: gana_core::TextureUsage) {
    if e.virtual_texture_job.is_some() {
        e.status = "A virtual texture build is already running".into();
        return;
    }
    let selected = e.content_focus.and_then(|index| {
        let catalog = e.content_catalog.as_ref()?;
        let asset = catalog.assets.get(index)?;
        crate::virtual_texture_job::selected_png(&catalog.root, &asset.relative_path)
    });
    let Some(input) = selected.or_else(|| {
        choose_dialog(
            hwnd,
            false,
            wide("PNG image (*.png)\0*.png\0All files (*.*)\0*.*\0"),
            wide("Choose source PNG"),
            "png",
        )
    }) else {
        return;
    };
    let Some(output) = choose_dialog(
        hwnd,
        true,
        wide("New output folder name (*.*)\0*.*\0"),
        wide("Name new virtual texture folder"),
        "",
    ) else {
        return;
    };
    if unsafe { SetTimer(hwnd, 18, 100, 0) } == 0 {
        e.status = "Could not start virtual texture build polling".into();
        return;
    }
    match crate::virtual_texture_job::VirtualTextureJob::start(input, output, usage) {
        Ok(job) => {
            e.virtual_texture_job = Some(job);
            e.status = "Building virtual texture in background".into();
        }
        Err(error) => {
            unsafe {
                KillTimer(hwnd, 18);
            }
            e.status = error.clone();
            alert(hwnd, &error);
        }
    }
}

fn assign_virtual_texture(
    hwnd: Handle,
    e: &mut Editor,
    mesh: u64,
    slot: u32,
    channel: gana_core::MaterialTextureChannel,
) {
    let roots = e.virtual_texture_roots();
    if roots.is_empty() {
        e.status =
            "Open a project folder or scene bundle before assigning a virtual texture".into();
        return;
    }
    let Some(path) = choose_dialog(
        hwnd,
        false,
        wide("Virtual texture manifest (*.gvt)\0*.gvt\0"),
        wide("Select virtual texture manifest"),
        "gvt",
    ) else {
        return;
    };
    let result = (|| {
        let manifest = roots
            .iter()
            .find_map(|root| {
                crate::virtual_texture_job::project_manifest(root, &path, channel).ok()
            })
            .ok_or("Select a compatible virtual texture inside the bundle or project folder")?;
        let selected = path.canonicalize().map_err(|error| error.to_string())?;
        let resolved = roots
            .iter()
            .find_map(|root| root.join(&manifest).canonicalize().ok());
        if resolved.as_ref() != Some(&selected) {
            return Err("A different virtual texture already uses this relative path".into());
        }
        e.assign_virtual_texture(gana_core::VirtualTextureBinding {
            mesh,
            material: slot,
            channel,
            manifest,
        })
    })();
    if let Err(error) = result {
        e.status = error.clone();
        alert(hwnd, &error);
    }
}

fn poll_virtual_texture_job(hwnd: Handle, e: &mut Editor) -> bool {
    let Some(result) = e.virtual_texture_job.as_ref().and_then(|job| job.poll()) else {
        return false;
    };
    e.virtual_texture_job = None;
    unsafe {
        KillTimer(hwnd, 18);
    }
    match result {
        Ok(path) => e.status = format!("Virtual texture built: {}", path.display()),
        Err(error) => {
            e.status = "Virtual texture build failed".into();
            alert(hwnd, &error);
        }
    }
    true
}

fn inspect_file_impact(hwnd: Handle, e: &mut Editor) {
    let Some(root) = e.project_catalog.as_ref().map(|c| c.root.clone()) else {
        e.status = "Open an asset folder first".into();
        return;
    };
    let Some(file) = choose_dialog(
        hwnd,
        false,
        wide("All files (*.*)\0*.*\0"),
        wide("Choose an indexed project file"),
        "",
    ) else {
        return;
    };
    let result = crate::project_registry::ProjectRegistry::project_path(&root, &file)
        .and_then(|path| e.project_registry.report_path(&path));
    match result {
        Ok(report) => unsafe {
            MessageBoxW(
                hwnd,
                wide(&report).as_ptr(),
                wide("File dependency impact").as_ptr(),
                0x40,
            );
            e.status = "File dependency impact shown".into();
        },
        Err(error) => {
            e.status = "File impact unavailable".into();
            alert(hwnd, &error);
        }
    }
}
fn refresh_source(hwnd: Handle, e: &mut Editor, relink: bool) {
    let Some(source) = e.selected_source() else {
        e.status = "Select an object with a source first".into();
        return;
    };
    let path = if relink {
        let Some(path) = choose_file(hwnd, false, true) else {
            return;
        };
        let Some(path) = path.to_str() else {
            e.status = "Source path must be valid Unicode".into();
            return;
        };
        path.to_owned()
    } else {
        source.path.clone()
    };
    let path_ref = std::path::Path::new(&path);
    if source.section.is_some() {
        match gana_assets::import_model_sections_snapshot(path_ref) {
            Ok((sections, _)) => e.reimport_mesh_sections(source.id, sections, path),
            Err(error) => {
                e.status = "Section reimport failed".into();
                alert(hwnd, &error);
            }
        }
        return;
    }
    let result = import_static_model(path_ref).map(|(asset, _)| asset);
    match result {
        Ok(asset) => e.reimport_asset(source.id, asset, path),
        Err(error) => {
            e.status = "Source reimport failed".into();
            alert(
                hwnd,
                &format!("{error}\nUse Relink source if the file has moved."),
            );
        }
    }
}
fn inspect_dependencies(hwnd: Handle, e: &mut Editor) {
    let Some(source) = e.selected_source() else {
        e.status = "Select an object with a source first".into();
        return;
    };
    match gana_assets::inspect_model_dependencies(std::path::Path::new(&source.path)) {
        Ok(dependencies) => {
            let mut message = format!("{}\n\n{} external files", source.path, dependencies.len());
            for dependency in dependencies.iter().take(50) {
                let uri: String = dependency.uri.chars().take(180).collect();
                match &dependency.fingerprint {
                    Ok(hash) => message.push_str(&format!("\n{uri} -- {hash}")),
                    Err(error) => message.push_str(&format!("\n{uri} -- unavailable: {error}")),
                }
            }
            if dependencies.len() > 50 {
                message.push_str("\nAdditional files omitted from this view.");
            }
            match gana_assets::inspect_model_compatibility(std::path::Path::new(&source.path)) {
                Ok(notices) if !notices.is_empty() => {
                    message.push_str("\n\nStatic import compatibility");
                    for notice in notices.iter().take(50) {
                        message.push_str(&format!("\n{} - {}", notice.location, notice.message));
                    }
                    if notices.len() > 50 {
                        message.push_str("\nAdditional notices omitted from this view.");
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    message.push_str(&format!("\n\nCompatibility inspection failed - {error}"))
                }
            }
            unsafe {
                MessageBoxW(
                    hwnd,
                    wide(&message).as_ptr(),
                    wide("Source dependencies").as_ptr(),
                    0x40,
                );
            }
            e.status = format!("Inspected {} external files", dependencies.len());
        }
        Err(error) => {
            e.status = "Dependency inspection failed".into();
            alert(hwnd, &error);
        }
    }
}
fn new_scene(hwnd: Handle, e: &mut Editor) {
    if can_discard(hwnd, e) {
        let mut scene = Scene::default();
        scene.lighting.environment = e.settings.new_scene_environment.lighting();
        e.replace_scene(scene, None);
        e.status = "New scene".into();
    }
}

fn settings_paths() -> (PathBuf, PathBuf) {
    let project = PathBuf::from(".gana").join("project-settings");
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".gana"));
    (project, local.join("Gana").join("editor-preferences"))
}

fn chrome_click(hwnd: Handle, e: &mut Editor, x: i32, y: i32, w: i32, h: i32) -> bool {
    use crate::editor_chrome::{self as chrome, SettingsPage};
    if e.color_picker.is_some() {
        let (left, top, width, height) = chrome::picker_rect(w, h);
        let (dx, dy) = (x - left, y - top);
        if ((14..=270).contains(&dx) || (282..=306).contains(&dx)) && (38..=218).contains(&dy) {
            picker_update(e, x, y, w, h);
        } else if (270..=298).contains(&dy) && (254..=width).contains(&dx) {
            let rgb = chrome::hsv_to_rgb(e.color_picker.take().unwrap());
            e.set_material_color(rgb);
        } else if !(0..width).contains(&dx)
            || !(0..height).contains(&dy)
            || ((270..=298).contains(&dy) && (164..246).contains(&dx))
        {
            e.color_picker = None;
        }
        invalidate(hwnd);
        return true;
    }
    if e.settings.page != SettingsPage::Closed {
        let (left, top, width, height) = chrome::settings_rect(w, h);
        let inside = (left..left + width).contains(&x) && (top..top + height).contains(&y);
        if !inside || ((top..top + 38).contains(&y) && x >= left + width - 40) {
            e.settings.page = SettingsPage::Closed;
        } else if (top + 82..top + 122).contains(&y) {
            let forward = if (left + 132..left + 180).contains(&x) {
                Some(true)
            } else if (left + 12..left + 42).contains(&x) {
                Some(false)
            } else {
                None
            };
            if let Some(forward) = forward {
                let (project, preferences) = settings_paths();
                let saved = match e.settings.page {
                    SettingsPage::Project => {
                        e.settings.new_scene_environment =
                            e.settings.new_scene_environment.next(forward);
                        e.settings.save_project(&project)
                    }
                    SettingsPage::Editor => {
                        e.settings.change_speed(forward);
                        e.settings.save_preferences(&preferences)
                    }
                    SettingsPage::Closed => unreachable!(),
                };
                if let Err(error) = saved {
                    e.status = format!("Could not save settings: {error}");
                }
            }
        }
        invalidate(hwnd);
        return true;
    }
    if y < chrome::TITLE_HEIGHT && x >= w - 3 * chrome::BUTTON_WIDTH {
        let command = if x >= w - chrome::BUTTON_WIDTH {
            0
        } else if x >= w - 2 * chrome::BUTTON_WIDTH {
            if e.window_maximized {
                0xf120
            } else {
                0xf030
            }
        } else {
            0xf020
        };
        unsafe {
            if command == 0 {
                PostMessageW(hwnd, CLOSE, 0, 0);
            } else {
                PostMessageW(hwnd, 0x0112, command, 0);
            }
        }
        return true;
    }
    if let Some(menu) = chrome::menu_at(x, y) {
        e.palette = None;
        e.open_menu = if e.open_menu == Some(menu) {
            None
        } else {
            Some(menu)
        };
        e.menu_selected = None;
        invalidate(hwnd);
        return true;
    }
    if let Some(menu) = e.open_menu.take() {
        if let Some(action) = chrome::item_at(menu, x, y, w) {
            chrome_action(hwnd, e, action);
        }
        e.menu_selected = None;
        invalidate(hwnd);
        return true;
    }
    false
}

fn chrome_action(hwnd: Handle, e: &mut Editor, action: crate::editor_chrome::Action) {
    use crate::editor_chrome::{Action, SettingsPage};
    match action {
        Action::Command(command) => execute(hwnd, e, command),
        Action::Commands => e.palette = Some(Palette::default()),
        Action::DockInspectorBottom => e.dock.dock_bottom(),
        Action::ToggleBrowser => {
            if e.dock.inspector_bottom {
                e.dock.dock_inspector(Side::Right);
            }
            e.dock.bottom_height = if e.dock.bottom_height > 0 { 0 } else { 180 };
        }
        Action::Workspace(workspace) => open_workspace(e, workspace, 0),
        Action::WorkspaceSection(workspace, section) => open_workspace(e, workspace, section),
        Action::ProjectSettings => e.settings.page = SettingsPage::Project,
        Action::EditorPreferences => e.settings.page = SettingsPage::Editor,
    }
}

fn open_workspace(e: &mut Editor, workspace: crate::editor_chrome::Workspace, section: usize) {
    use crate::editor_chrome::Workspace;
    e.commit_edit();
    if e.workspace == Workspace::Terrain && workspace != Workspace::Terrain {
        e.terrain_brush = None;
        e.vegetation_paint = None;
        e.terrain_paint = None;
        e.terrain_hover = None;
    }
    if e.workspace == Workspace::Scripting && workspace != Workspace::Scripting {
        e.graph.active = false;
        e.graph.pending = None;
        e.graph.end_drag();
    }
    if workspace == Workspace::Scene {
        if let Some(dock) = e.workspace_dock.take() {
            e.dock = dock;
        }
    } else if e.workspace_dock.is_none() {
        e.workspace_dock = Some(e.dock);
        e.dock.inspector_visible = false;
    }
    e.workspace = workspace;
    e.workspace_section = section;
    e.material_view = false;
    e.lighting_view = false;
    e.environment_view = false;
    e.post_view = false;
    e.audio_view = false;
    e.water_view = false;
    e.particle_page = None;
    match workspace {
        Workspace::Scene => {}
        Workspace::Terrain => {
            let selected_is_terrain = e
                .selected
                .and_then(|i| e.scene.objects.get(i))
                .and_then(|o| o.mesh)
                .is_some_and(|id| e.scene.terrain(id).is_some());
            if !selected_is_terrain {
                let mut terrains = e.scene.objects.iter().enumerate().filter_map(|(i, o)| {
                    o.mesh
                        .filter(|&id| e.scene.terrain(id).is_some())
                        .map(|_| i)
                });
                if let Some(index) = terrains.next().filter(|_| terrains.next().is_none()) {
                    e.selected = Some(index);
                    e.details.asset_mode = false;
                    e.details.project_mode = false;
                    e.details.scroll = 0;
                    e.details.query.clear();
                    let dock = e.dock;
                    e.reveal_selection();
                    e.dock = dock;
                }
            }
        }
        Workspace::Scripting => {
            e.graph.active = true;
            e.ui.active = false;
        }
        Workspace::Materials => e.material_view = true,
        Workspace::Audio => e.show_audio_inspector(),
        Workspace::Lighting => match section {
            1 => e.show_environment(),
            2 if !e.scene.point_lights.is_empty() => e.show_point_lights(),
            3 if !e.scene.spot_lights.is_empty() => e.show_spot_lights(),
            _ => e.show_lighting(),
        },
        Workspace::Effects => match section {
            1 => e.show_particle_inspector(),
            2 => e.show_water_inspector(),
            _ => e.show_post_processing(),
        },
    }
}

fn workspace_click(hwnd: Handle, e: &mut Editor, x: i32, y: i32, w: i32, h: i32) -> bool {
    use crate::editor_chrome::{self as chrome, Workspace};
    if e.play.is_some() {
        return false;
    }
    let geometry = e.dock.geometry_in(w, h);
    if let Some(action) = chrome::header_at(
        x,
        y,
        geometry.viewport_x,
        geometry.viewport_width,
        e.workspace,
    ) {
        match action {
            chrome::HeaderAction::Scene => open_workspace(e, Workspace::Scene, 0),
            chrome::HeaderAction::Grid => execute(hwnd, e, Command::ToggleGrid),
            chrome::HeaderAction::Focus => execute(hwnd, e, Command::Focus),
        }
        invalidate(hwnd);
        return true;
    }
    if e.workspace == Workspace::Scene {
        if e.graph.active || e.ui.active || geometry.viewport_width < 180 {
            return false;
        }
        let (_, axes) =
            chrome::orientation_axes(e.camera, geometry.viewport_x, geometry.viewport_width);
        if let Some((axis, _)) = axes
            .iter()
            .enumerate()
            .map(|(i, p)| (i, (p[0] - x as f32).hypot(p[1] - y as f32)))
            .filter(|(_, distance)| *distance <= 8.)
            .min_by(|a, b| a.1.total_cmp(&b.1))
        {
            chrome::align_camera(&mut e.camera, axis);
            invalidate(hwnd);
            return true;
        }
        return false;
    }
    if e.workspace == Workspace::Scripting {
        let browser = chrome::script_browser(geometry.viewport_x, geometry.viewport_width, h);
        if !browser.contains(x, y) {
            return false;
        }
        let local_y = y - browser.y;
        if (30..62).contains(&local_y) {
            let category = ((x - browser.x) / 55).clamp(0, 3) as usize;
            e.workspace_section = category;
        } else if local_y >= 76 {
            let index = ((local_y - 76) / 28) as usize;
            if let Some((_, command)) = chrome::SCRIPT_NODES[e.workspace_section].get(index) {
                graph_command(hwnd, e, *command);
            }
        }
        invalidate(hwnd);
        return true;
    }
    let panel = chrome::positioned_panel(e, geometry.viewport_x, geometry.viewport_width, h);
    let base =
        chrome::workspace_panel(e.workspace, geometry.viewport_x, geometry.viewport_width, h);
    if let Some(section) = chrome::section_at(e.workspace, x, y - (panel.y - base.y), panel.x) {
        open_workspace(e, e.workspace, section);
        invalidate(hwnd);
        return true;
    }
    if !panel.contains(x, y) {
        return false;
    }
    if y < panel.y + 34 && x >= panel.x + panel.width - 28 {
        open_workspace(e, Workspace::Scene, 0);
        invalidate(hwnd);
        return true;
    }
    if e.workspace == Workspace::Terrain {
        if chrome::workspace_empty(e).is_none() {
            let items = crate::terrain_toolbar::layout(
                panel.x,
                panel.width,
                e.terrain_brush.is_some(),
                e.terrain_paint.is_some(),
            );
            let local_y = y - panel.y - 44 + TOP + 64;
            if let Some(item) = crate::terrain_toolbar::hit(&items, x, local_y) {
                execute(hwnd, e, item.command);
            }
        }
        invalidate(hwnd);
        return true;
    }
    if chrome::workspace_empty(e).is_some() {
        if (panel.y + 42..panel.y + 76).contains(&y) {
            if e.workspace == Workspace::Lighting && e.workspace_section == 2 {
                execute(hwnd, e, Command::AddPointLight);
            } else if e.workspace == Workspace::Lighting && e.workspace_section == 3 {
                execute(hwnd, e, Command::AddSpotLight);
            }
        }
        invalidate(hwnd);
        return true;
    }
    if e.workspace == Workspace::Materials {
        e.commit_edit();
        let local_y = y - panel.y;
        if (40..72).contains(&local_y) {
            if let Some(object) = e.selected.and_then(|i| e.scene.objects.get(i)) {
                let color = e.object_material(object).base_color;
                e.color_picker = Some(chrome::rgb_to_hsv([color[0], color[1], color[2]]));
            }
        } else if x >= panel.x + panel.width - 132 {
            for (field, top, _) in chrome::MATERIAL_FIELDS {
                if (top..top + 26).contains(&local_y) {
                    e.begin_edit(Field::Material(field));
                }
            }
        }
        if local_y < 38 && x >= panel.x + panel.width - 108 {
            e.reset_material();
        }
        invalidate(hwnd);
        return true;
    }
    if y < panel.y + 38 {
        if x >= panel.x + panel.width - 108 {
            match e.workspace {
                Workspace::Materials => e.reset_material(),
                Workspace::Lighting if e.workspace_section == 1 => {
                    e.set_environment(Default::default())
                }
                Workspace::Lighting if e.workspace_section == 0 => e.reset_lighting(),
                Workspace::Effects if e.workspace_section == 0 => {
                    e.set_post_processing(Default::default())
                }
                _ => {}
            }
        }
        invalidate(hwnd);
        return true;
    }
    if e.workspace == Workspace::Lighting
        && e.workspace_section == 2
        && e.scene.point_lights.is_empty()
    {
        if y < panel.y + 80 {
            execute(hwnd, e, Command::AddPointLight);
        }
    } else if e.workspace == Workspace::Lighting
        && e.workspace_section == 3
        && e.scene.spot_lights.is_empty()
    {
        if y < panel.y + 80 {
            execute(hwnd, e, Command::AddSpotLight);
        }
    } else {
        let saved = e.dock;
        e.dock = dock::Dock {
            bottom_height: 0,
            inspector_bottom: false,
            scene_height: 210,
            side: Side::Right,
            visible: true,
            width: panel.width,
            scene_visible: false,
            inspector_visible: true,
            inspector_side: None,
            floating: None,
            detached: false,
            native_bounds: None,
        };
        let local_x = x - panel.x;
        let virtual_y = y - (panel.y - (TOP + 2));
        click(hwnd, e, 1000 - panel.width + local_x, virtual_y, 1000, h);
        e.dock = saved;
        let closed = match e.workspace {
            Workspace::Materials => !e.material_view,
            Workspace::Audio => !e.audio_view,
            Workspace::Lighting => !e.lighting_view,
            Workspace::Effects => !e.post_view && e.particle_page.is_none() && !e.water_view,
            Workspace::Scene | Workspace::Scripting | Workspace::Terrain => false,
        };
        if closed {
            open_workspace(e, Workspace::Scene, 0);
        }
    }
    invalidate(hwnd);
    true
}

fn picker_update(e: &mut Editor, x: i32, y: i32, w: i32, h: i32) {
    let (left, top, _, _) = crate::editor_chrome::picker_rect(w, h);
    if let Some(hsv) = e.color_picker.as_mut() {
        let (dx, dy) = (x - left, y - top);
        if (14..=270).contains(&dx) {
            hsv[1] = ((dx - 14) as f32 / 256.).clamp(0., 1.);
            hsv[2] = (1. - (dy - 38) as f32 / 180.).clamp(0., 1.);
        } else if (282..=306).contains(&dx) {
            hsv[0] = ((dy - 38) as f32 / 180.).clamp(0., 0.99999);
        }
    }
}
fn title(hwnd: Handle, e: &Editor) {
    if e.player_mode {
        unsafe {
            SetWindowTextW(
                hwnd,
                wide("Gana Player | Click to look | Esc to release or exit").as_ptr(),
            );
        }
        return;
    }
    let name = e
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled".into());
    unsafe {
        SetWindowTextW(
            hwnd,
            wide(&format!(
                "gana -- {name}{}",
                if e.dirty { " *" } else { "" }
            ))
            .as_ptr(),
        );
    }
}
fn export_world_index(hwnd: Handle, e: &mut Editor) {
    let Some(path) = choose_dialog(
        hwnd,
        true,
        wide("Gana world index (*.gana-index)\0*.gana-index\0All files (*.*)\0*.*\0"),
        wide("Export world index"),
        "gana-index",
    ) else {
        return;
    };
    let result = e.refresh_world_index().and_then(|index| {
        scene_io::save_with(&path, |file| {
            use std::io::{BufWriter, Write};
            let mut writer = BufWriter::new(file);
            index.write_to(&mut writer)?;
            writer.flush()
        })
    });
    e.status = match result {
        Ok(()) => "World index exported".into(),
        Err(error) => error,
    };
}

fn graph_file(hwnd: Handle, e: &mut Editor, save: bool) {
    if !save && e.graph.dirty {
        let answer = unsafe {
            MessageBoxW(
                hwnd,
                wide("Discard unsaved graph changes?").as_ptr(),
                wide("gana").as_ptr(),
                0x24,
            )
        };
        if answer != 6 {
            return;
        }
    }
    let Some(path) = choose_dialog(
        hwnd,
        save,
        wide("Gana graph (*.gana-graph)\0*.gana-graph\0All files (*.*)\0*.*\0"),
        wide(if save { "Save graph" } else { "Open graph" }),
        "gana-graph",
    ) else {
        return;
    };
    let result = if save {
        e.graph
            .encode()
            .and_then(|text| scene_io::save_text(&path, &text))
    } else {
        (|| {
            if std::fs::metadata(&path)
                .map_err(|err| err.to_string())?
                .len()
                > 65536
            {
                return Err("Graph file is too large".into());
            }
            let text = std::fs::read_to_string(&path).map_err(|err| err.to_string())?;
            e.graph = crate::graph_editor::GraphEditor::decode(&text)?;
            Ok(())
        })()
    };
    match result {
        Ok(()) => {
            e.graph.dirty = false;
            e.graph.active = true;
            e.status = if save { "Graph saved" } else { "Graph opened" }.into();
        }
        Err(error) => {
            e.status = error.clone();
            alert(hwnd, &error);
        }
    }
}

fn ui_document_command(hwnd: Handle, e: &mut Editor, command: Command) {
    use gana_runtime::{UiContent, UiDocument};
    if matches!(
        command,
        Command::UiNew
            | Command::UiOpen
            | Command::UiEditScene
            | Command::UiPanel
            | Command::UiLabel
            | Command::UiButton
            | Command::UiImage
            | Command::UiWidthFill
            | Command::UiHeightFill
            | Command::UiNext
            | Command::UiParent
            | Command::UiDelete
            | Command::UiLayout
            | Command::UiVisible
            | Command::UiEnabled
    ) {
        e.ui.active = true;
        e.graph.active = false;
    }
    let result = (|| -> Result<String, String> {
        match command {
            Command::UiNew | Command::UiOpen | Command::UiEditScene => {
                let default = crate::ui_editor::UiEditor::default();
                if e.ui.document != default.document
                    && e.ui.document.encode().ok() != e.scene.visual_ui
                    && unsafe {
                        MessageBoxW(
                            hwnd,
                            wide("Replace the current UI document?").as_ptr(),
                            wide("gana").as_ptr(),
                            0x24,
                        )
                    } != 6
                {
                    return Ok("UI document unchanged".into());
                }
                if command == Command::UiNew {
                    e.ui = default;
                    e.ui.active = true;
                } else if command == Command::UiEditScene {
                    e.edit_scene_ui()?;
                } else {
                    let Some(path) = choose_dialog(
                        hwnd,
                        false,
                        wide("Gana UI (*.gana-ui)\0*.gana-ui\0All files (*.*)\0*.*\0"),
                        wide("Open UI document"),
                        "gana-ui",
                    ) else {
                        return Ok("Open cancelled".into());
                    };
                    if std::fs::metadata(&path)
                        .map_err(|err| err.to_string())?
                        .len()
                        > gana_core::scene_io::MAX_VISUAL_UI_BYTES as u64
                    {
                        return Err("UI document is too large".into());
                    }
                    let text = std::fs::read_to_string(path).map_err(|err| err.to_string())?;
                    let document = UiDocument::decode(&text)?;
                    e.ui = crate::ui_editor::UiEditor::from_document(document)?;
                }
                Ok("UI document loaded".into())
            }
            Command::UiSave => {
                let Some(path) = choose_dialog(
                    hwnd,
                    true,
                    wide("Gana UI (*.gana-ui)\0*.gana-ui\0All files (*.*)\0*.*\0"),
                    wide("Save UI document"),
                    "gana-ui",
                ) else {
                    return Ok("Save cancelled".into());
                };
                scene_io::save_text(&path, &e.ui.document.encode()?)?;
                Ok("UI document saved".into())
            }
            Command::UiBind => {
                e.bind_ui()?;
                Ok("UI document bound to scene".into())
            }
            Command::UiUnbind => {
                e.unbind_ui();
                Ok("Scene UI removed".into())
            }
            Command::UiPanel | Command::UiLabel | Command::UiButton => {
                let content = match command {
                    Command::UiPanel => UiContent::Panel,
                    Command::UiLabel => UiContent::Label("Label".into()),
                    _ => UiContent::Button("Button".into()),
                };
                let id = e.ui.add(content)?;
                Ok(format!("Selected UI node {id}"))
            }
            Command::UiImage => {
                let texture = e
                    .selected
                    .and_then(|i| e.scene.objects.get(i))
                    .and_then(|o| o.mesh)
                    .and_then(|id| e.scene.assets.iter().find(|a| a.id == id))
                    .and_then(|a| a.mesh.textures().first())
                    .ok_or("Select a scene object with a texture first")?;
                let id = e.ui.add(UiContent::Image(texture.content_id()))?;
                Ok(format!("Selected UI image {id}"))
            }
            Command::UiWidthFill | Command::UiHeightFill => {
                e.ui.fill(usize::from(command == Command::UiHeightFill))?;
                Ok("UI size updated".into())
            }
            Command::UiNext => {
                e.ui.next();
                Ok(format!("Selected UI node {}", e.ui.selected))
            }
            Command::UiParent => {
                e.ui.parent();
                Ok(format!("Selected UI node {}", e.ui.selected))
            }
            Command::UiDelete => {
                e.ui.delete()?;
                Ok("UI node deleted".into())
            }
            Command::UiLayout => {
                e.ui.cycle_layout()?;
                Ok("UI layout updated".into())
            }
            Command::UiVisible | Command::UiEnabled => {
                e.ui.toggle(command == Command::UiEnabled)?;
                Ok("UI node updated".into())
            }
            _ => Err("Unknown UI command".into()),
        }
    })();
    e.status = result.unwrap_or_else(|error| error);
}

fn graph_command(hwnd: Handle, e: &mut Editor, command: Command) {
    use gana_runtime::{GraphEvent, NodeKind};
    e.graph.active = true;
    e.ui.active = false;
    let ui_button = if matches!(command, Command::GraphAddUiClick | Command::GraphRunUiClick) {
        match e.ui.selected_node() {
            Some(node) if matches!(node.content, gana_runtime::UiContent::Button(_)) => {
                Some(node.id)
            }
            _ => {
                e.status = "Select a UI button first".into();
                return;
            }
        }
    } else {
        None
    };
    let ui_node = if command == Command::GraphAddUiVisible {
        let Some(node) = e.ui.selected_node() else {
            e.status = "Select a UI node first".into();
            return;
        };
        Some(node.id)
    } else {
        None
    };
    if command == Command::GraphRunCinematicMarker {
        let id = e
            .cinematic_marker_index
            .and_then(|i| e.cinematic_markers.get(i))
            .map_or(0, |marker| gana_runtime::cinematic_marker_id(&marker.name));
        e.status = match e.graph.run_preview(GraphEvent::CinematicMarker(id)) {
            Ok(signals) => format!("Cinematic marker preview signals: {signals:?}"),
            Err(error) => error,
        };
        return;
    }
    if command == Command::GraphRunUiClick {
        e.status = match e.graph.run_preview(GraphEvent::UiClick(ui_button.unwrap())) {
            Ok(signals) => format!("UI click preview signals: {signals:?}"),
            Err(error) => error,
        };
        return;
    }
    if command == Command::GraphAddNamedCinematicMarker
        && e.cinematic_marker_index
            .and_then(|i| e.cinematic_markers.get(i))
            .is_none()
    {
        e.status = "Select a cinematic marker first".into();
        return;
    }
    if command == Command::GraphAddLocale {
        let valid = gana_runtime::locale_id(&e.localization_locale)
            .and_then(|id| e.localization.locale_for_id(id).map(|_| id));
        if let Err(error) = valid {
            e.status = error;
            return;
        }
    }
    let kind = match command {
        Command::GraphAddUiClick => Some(NodeKind::UiClick(ui_button.unwrap())),
        Command::GraphAddUiVisible => Some(NodeKind::SetUiVisible(ui_node.unwrap())),
        Command::GraphAddLocale => Some(NodeKind::SetLocale(
            gana_runtime::locale_id(&e.localization_locale).unwrap(),
        )),
        Command::GraphAddSceneCinematic => Some(NodeKind::PlaySceneCinematic),
        Command::GraphAddCinematicMarker => Some(NodeKind::CinematicMarker),
        Command::GraphAddNamedCinematicMarker => Some(NodeKind::NamedCinematicMarker(
            gana_runtime::cinematic_marker_id(
                &e.cinematic_markers[e.cinematic_marker_index.unwrap()].name,
            ),
        )),
        Command::GraphAddStart => Some(NodeKind::Start),
        Command::GraphAddTick => Some(NodeKind::Tick),
        Command::GraphAddInteract => Some(NodeKind::Interact),
        Command::GraphAddObjectInteract => Some(NodeKind::InteractObject(
            e.selected
                .and_then(|i| e.scene.objects.get(i))
                .map_or(1, |o| o.id),
        )),
        Command::GraphAddTickCount => Some(NodeKind::TickCount),
        Command::GraphAddEveryTicks => Some(NodeKind::EveryTicks(60)),
        Command::GraphAddAfterTicks => Some(NodeKind::AfterTicks(60)),
        Command::GraphAddNumber => Some(NodeKind::Number(1.)),
        Command::GraphAddBool => Some(NodeKind::Bool(true)),
        Command::GraphAddGet => Some(NodeKind::GetNumber(0)),
        Command::GraphAddSet => Some(NodeKind::SetNumber(0)),
        Command::GraphAddAdd => Some(NodeKind::Add),
        Command::GraphAddSubtract => Some(NodeKind::Subtract),
        Command::GraphAddMultiply => Some(NodeKind::Multiply),
        Command::GraphAddDivide => Some(NodeKind::Divide),
        Command::GraphAddNot => Some(NodeKind::Not),
        Command::GraphAddAnd => Some(NodeKind::And),
        Command::GraphAddOr => Some(NodeKind::Or),
        Command::GraphAddGreater => Some(NodeKind::Greater),
        Command::GraphAddBranch => Some(NodeKind::Branch),
        Command::GraphAddEmit => Some(NodeKind::Emit(1)),
        Command::GraphAddVisible => Some(NodeKind::SetVisible(
            e.selected
                .and_then(|i| e.scene.objects.get(i))
                .map_or(1, |o| o.id),
        )),
        Command::GraphAddSunIntensity => Some(NodeKind::SetSunIntensity),
        _ => None,
    };
    if let Some(kind) = kind {
        e.status = match e.graph.add(kind) {
            Ok(_) => "Node added".into(),
            Err(error) => error,
        };
        return;
    }
    e.status = match command {
        Command::GraphValidate => match e.graph.graph.compile() {
            Ok(_) => "Graph is valid".into(),
            Err(error) => error,
        },
        Command::GraphStart | Command::GraphTick => {
            let event = if command == Command::GraphStart {
                GraphEvent::Start
            } else {
                GraphEvent::Tick
            };
            match e.graph.run_preview(event) {
                Ok(signals) => format!("{} nodes ran, signals: {signals:?}", e.graph.trace.len()),
                Err(error) => error,
            }
        }
        Command::GraphReset => {
            e.graph.reset_preview();
            "Graph preview reset".into()
        }
        Command::GraphSetValue => match e.graph.begin_value_edit() {
            Ok(()) => format!(
                "Value: {} (type to replace, Enter to apply)",
                e.graph.value_edit.as_ref().map_or("", |v| v.text.as_str())
            ),
            Err(error) => error,
        },
        Command::GraphUndo => if e.graph.undo() {
            "Graph edit undone"
        } else {
            "No graph edits to undo"
        }
        .into(),
        Command::GraphRedo => if e.graph.redo() {
            "Graph edit redone"
        } else {
            "No graph edits to redo"
        }
        .into(),
        Command::GraphDisconnect => if e.graph.disconnect_selected() {
            "Node disconnected"
        } else {
            "No connected node selected"
        }
        .into(),
        Command::GraphDelete => {
            e.graph.delete_selected();
            "Selected node deleted".into()
        }
        Command::GraphBind => match e.bind_graph() {
            Ok(()) => "Graph bound to scene".into(),
            Err(error) => error,
        },
        Command::GraphEditScene
            if e.graph.dirty
                && unsafe {
                    MessageBoxW(
                        hwnd,
                        wide("Discard unsaved graph changes?").as_ptr(),
                        wide("gana").as_ptr(),
                        0x24,
                    ) != 6
                } =>
        {
            "Graph unchanged".into()
        }
        Command::GraphEditScene => match e.edit_scene_graph() {
            Ok(()) => "Scene graph opened".into(),
            Err(error) => error,
        },
        Command::GraphUnbind => {
            e.unbind_graph();
            "Scene graph removed".into()
        }
        Command::GraphIncrease | Command::GraphDecrease => {
            e.graph
                .adjust_selected(if command == Command::GraphIncrease {
                    1
                } else {
                    -1
                });
            "Graph value adjusted".into()
        }
        _ => "Graph editor".into(),
    };
}

/// GPU timestamps complete asynchronously, so request frames while a timing
/// consumer is enabled, including when the pointer and camera are stationary.
fn sync_viewport_timing_timer(hwnd: Handle, e: &mut Editor) {
    unsafe {
        if !e.player_mode && (e.adaptive_resolution || e.viewport_diagnostics) {
            let interval = if e.adaptive_resolution { 16 } else { 100 };
            if SetTimer(hwnd, 13, interval, 0) == 0 {
                e.adaptive_resolution = false;
                e.viewport_diagnostics = false;
                e.status = "Could not start viewport timing updates".into();
                KillTimer(hwnd, 13);
            }
        } else {
            KillTimer(hwnd, 13);
        }
    }
}

fn execute(hwnd: Handle, e: &mut Editor, command: Command) {
    if !matches!(
        command,
        Command::SculptRaise
            | Command::SculptLower
            | Command::SculptSmooth
            | Command::SculptFlatten
            | Command::PaintTerrain
            | Command::PaintBase
            | Command::PaintGrass
            | Command::PaintSoil
            | Command::PaintRock
            | Command::ImportLayerImage
            | Command::ClearLayerImage
            | Command::FewerTiles
            | Command::MoreTiles
            | Command::BrushLarger
            | Command::BrushSmaller
    ) {
        e.terrain_brush = None;
        e.vegetation_paint = None;
        e.terrain_paint = None;
        e.terrain_hover = None;
    }
    match command {
        Command::ToggleGrid => {
            e.grid_visible = !e.grid_visible;
            e.status = if e.grid_visible {
                "Viewport grid on"
            } else {
                "Viewport grid off"
            }
            .into();
        }
        Command::UiPreview => {
            e.ui.active = !e.ui.active;
            if e.ui.active {
                e.graph.active = false;
            }
            e.status = if e.ui.active {
                "UI preview on"
            } else {
                "UI preview off"
            }
            .into();
        }
        Command::PreviewUiLocalization => {
            e.status = match e.preview_ui_localization() {
                Ok(missing) => format!("UI locale preview | {missing} missing keys"),
                Err(error) => error,
            };
        }
        Command::ClearUiLocalizationPreview => {
            e.ui.clear_localization_preview();
            e.status = "UI localization preview cleared".into();
        }
        Command::EditLocalizationLocale => e.begin_edit(Field::Localization(0)),
        Command::EditLocalizationKey => e.begin_edit(Field::Localization(1)),
        Command::EditLocalizationText => e.begin_edit(Field::Localization(2)),
        Command::EditLocalizationFallback => e.begin_edit(Field::Localization(3)),
        Command::CycleLocalizationForm
        | Command::CycleLocalizationRule
        | Command::SetLocalizationEntry
        | Command::LoadLocalizationEntry
        | Command::RemoveLocalizationEntry => {
            e.status = e
                .localization_command(command)
                .unwrap_or_else(|error| error);
        }
        Command::UiLocalizationKey => e.begin_edit(Field::UiLocalizationKey),
        Command::ClearUiLocalizationKey => {
            e.status = match e.ui.set_localization_key(None) {
                Ok(()) => "UI translation key cleared".into(),
                Err(error) => error,
            };
        }
        Command::BindLocalization => {
            e.status = match e.bind_localization() {
                Ok(()) => "Localization catalog bound".into(),
                Err(error) => error,
            };
        }
        Command::EditSceneLocalization => {
            e.status = match e.edit_scene_localization() {
                Ok(()) => "Scene localization loaded".into(),
                Err(error) => error,
            };
        }
        Command::RemoveSceneLocalization => {
            e.remove_scene_localization();
            e.status = "Scene localization removed".into();
        }
        Command::OpenLocalization | Command::SaveLocalization => {
            localization_dialog(hwnd, e, command == Command::SaveLocalization)
        }
        Command::UiImageId => e.begin_edit(Field::UiImageId),
        Command::UiWidthFraction => e.begin_edit(Field::UiValue(12)),
        Command::UiHeightFraction => e.begin_edit(Field::UiValue(13)),
        Command::UiAnchorX => e.begin_edit(Field::UiValue(10)),
        Command::UiAnchorY => e.begin_edit(Field::UiValue(11)),
        Command::UiNew
        | Command::UiOpen
        | Command::UiSave
        | Command::UiBind
        | Command::UiEditScene
        | Command::UiUnbind
        | Command::UiPanel
        | Command::UiLabel
        | Command::UiButton
        | Command::UiImage
        | Command::UiWidthFill
        | Command::UiHeightFill
        | Command::UiNext
        | Command::UiParent
        | Command::UiDelete
        | Command::UiLayout
        | Command::UiVisible
        | Command::UiEnabled => ui_document_command(hwnd, e, command),
        Command::UiText => e.begin_edit(Field::UiText),
        Command::UiWidth => e.begin_edit(Field::UiValue(0)),
        Command::UiHeight => e.begin_edit(Field::UiValue(1)),
        Command::UiX => e.begin_edit(Field::UiValue(2)),
        Command::UiY => e.begin_edit(Field::UiValue(3)),
        Command::UiPadding => e.begin_edit(Field::UiValue(4)),
        Command::UiGap => e.begin_edit(Field::UiValue(5)),
        Command::UiRed => e.begin_edit(Field::UiValue(6)),
        Command::UiGreen => e.begin_edit(Field::UiValue(7)),
        Command::UiBlue => e.begin_edit(Field::UiValue(8)),
        Command::UiAlpha => e.begin_edit(Field::UiValue(9)),
        Command::BuildTerrainNavigation => e.build_terrain_navigation(),
        Command::ClearNavigationPreview => e.clear_navigation_preview(),
        Command::SaveNavigationPreview | Command::LoadNavigationPreview => {
            let save = command == Command::SaveNavigationPreview;
            if save
                && e.navigation_preview.as_ref().is_none_or(|preview| {
                    !e.scene.objects.iter().any(|object| {
                        object.id == preview.object && object.mesh == Some(preview.mesh)
                    })
                })
            {
                e.status = "Build a current navigation preview first".into();
            } else if let Some(path) = choose_dialog(
                hwnd,
                save,
                wide("Gana navigation (*.gana-nav)\0*.gana-nav\0All files (*.*)\0*.*\0"),
                wide(if save {
                    "Save terrain navigation"
                } else {
                    "Load terrain navigation"
                }),
                "gana-nav",
            ) {
                let result = if save {
                    e.navigation_preview
                        .as_ref()
                        .unwrap()
                        .navigation
                        .save(&path)
                } else {
                    gana_runtime::NavMesh::load(&path).and_then(|nav| e.attach_navigation(nav))
                };
                match result {
                    Ok(()) => {
                        e.status = if save {
                            "Navigation saved"
                        } else {
                            "Navigation preview loaded"
                        }
                        .into()
                    }
                    Err(error) => {
                        e.status = error.clone();
                        alert(hwnd, &error);
                    }
                }
            }
        }
        Command::CharacterPreview => {
            if e.play.is_some() || e.world_preview.is_some() || e.character_preview.is_some() {
                e.status = "Stop the current session first".into();
            } else if let Some(path) = choose_file(hwnd, false, true) {
                let result = gana_assets::import_first_gltf_character(&path).and_then(|source| {
                    crate::character_preview::CharacterPreview::new(source, e.camera)
                });
                match result {
                    Ok(preview) => {
                        e.commit_edit();
                        e.finish_gizmo(true);
                        e.camera = preview.view.camera;
                        e.character_preview = Some(Box::new(preview));
                    }
                    Err(error) => {
                        e.status = error.clone();
                        alert(hwnd, &error);
                    }
                }
            }
        }
        Command::WorldPreview => {
            if e.play.is_some() || e.world_preview.is_some() {
                e.status = "Stop the current session first".into();
            } else if let Some(root) = choose_folder(hwnd, "Choose a Gana World bundle folder") {
                let result = gana_runtime::WorldBundle::open(root)
                    .and_then(|bundle| crate::world_preview::WorldPreview::new(bundle, e.camera));
                match result {
                    Ok(preview) => {
                        e.commit_edit();
                        e.finish_gizmo(true);
                        e.world_preview = Some(Box::new(preview));
                        unsafe {
                            SetTimer(hwnd, 4, 100, 0);
                        }
                    }
                    Err(error) => {
                        alert(hwnd, &error);
                        e.status = error;
                    }
                }
            }
        }
        Command::WorldExportIndex => export_world_index(hwnd, e),
        Command::WorldExportBundle => export_world_bundle(hwnd, e),
        Command::WorldLargerCells => e.resize_world_cells(true),
        Command::WorldSmallerCells => e.resize_world_cells(false),
        Command::GraphEditor => {
            if e.workspace == crate::editor_chrome::Workspace::Scripting {
                open_workspace(e, crate::editor_chrome::Workspace::Scene, 0);
                return;
            }
            if !e.graph.active {
                open_workspace(e, crate::editor_chrome::Workspace::Scripting, 0);
                e.graph.pending = None;
                return;
            }
            e.graph.active = !e.graph.active;
            if e.graph.active {
                e.ui.active = false;
            }
            e.graph.pending = None;
            e.graph.end_drag();
            e.status = if e.graph.active {
                "Graph editor"
            } else {
                "Viewport"
            }
            .into();
        }
        Command::GraphOpen => graph_file(hwnd, e, false),
        Command::GraphSave => graph_file(hwnd, e, true),
        Command::HlodCreate => e.create_hlod(),
        Command::HlodBake => e.bake_hlod(false),
        Command::HlodBakeSimplified => e.bake_hlod(true),
        Command::HlodBakeAll => {
            let answer = unsafe {
                MessageBoxW(
                    hwnd,
                    wide("Replace every HLOD proxy with a new bake of its source objects? This can take time and supports undo.").as_ptr(),
                    wide("Bake all HLOD proxies").as_ptr(),
                    0x24,
                )
            };
            if answer == 6 {
                e.bake_all_hlod();
                schedule_hlod_bake(hwnd, e);
            }
        }
        Command::HlodCancelBake => {
            e.cancel_hlod_bake();
            unsafe {
                KillTimer(hwnd, 11);
            }
        }
        Command::HlodOpen => {
            hlod_file(hwnd, e, false);
        }
        Command::HlodSave => {
            hlod_file(hwnd, e, true);
        }
        Command::HlodToggle => {
            e.hlod_preview = !e.hlod_preview && !e.hlod_groups.is_empty();
            e.status = if e.hlod_preview {
                "HLOD preview on"
            } else {
                "HLOD preview off"
            }
            .into();
        }
        Command::HlodRemove => e.edit_hlod(None),
        Command::HlodFarther => e.edit_hlod(Some(1.5)),
        Command::HlodNearer => e.edit_hlod(Some(1. / 1.5)),
        Command::HlodRefresh => e.refresh_hlod(),
        Command::HlodValidate => match gana_runtime::HlodTree::new(&e.scene, &e.hlod_groups) {
            Ok(_) => e.status = "HLOD document is valid".into(),
            Err(error) => {
                e.status = error.clone();
                alert(hwnd, &error);
            }
        },
        Command::GraphValidate
        | Command::GraphStart
        | Command::GraphTick
        | Command::GraphAddStart
        | Command::GraphAddTick
        | Command::GraphAddInteract
        | Command::GraphAddObjectInteract
        | Command::GraphAddUiClick
        | Command::GraphAddUiVisible
        | Command::GraphAddLocale
        | Command::GraphAddSceneCinematic
        | Command::GraphAddCinematicMarker
        | Command::GraphAddNamedCinematicMarker
        | Command::GraphRunCinematicMarker
        | Command::GraphRunUiClick
        | Command::GraphAddTickCount
        | Command::GraphAddEveryTicks
        | Command::GraphAddAfterTicks
        | Command::GraphAddNumber
        | Command::GraphAddBool
        | Command::GraphAddGet
        | Command::GraphAddSet
        | Command::GraphAddAdd
        | Command::GraphAddSubtract
        | Command::GraphAddMultiply
        | Command::GraphAddDivide
        | Command::GraphAddNot
        | Command::GraphAddAnd
        | Command::GraphAddOr
        | Command::GraphAddGreater
        | Command::GraphAddBranch
        | Command::GraphAddVisible
        | Command::GraphAddSunIntensity
        | Command::GraphAddEmit
        | Command::GraphBind
        | Command::GraphEditScene
        | Command::GraphUnbind
        | Command::GraphReset
        | Command::GraphUndo
        | Command::GraphRedo
        | Command::GraphDisconnect
        | Command::GraphSetValue
        | Command::GraphDelete
        | Command::GraphIncrease
        | Command::GraphDecrease => graph_command(hwnd, e, command),
        Command::BindSceneCinematic => {
            if let Err(error) = e.bind_scene_cinematic() {
                e.status = error;
            }
        }
        Command::EditSceneCinematic => {
            if let Err(error) = e.edit_scene_cinematic() {
                e.status = error;
            }
        }
        Command::RemoveSceneCinematic => e.remove_scene_cinematic(),
        Command::PlaySceneCinematic => {
            stop_scene_audio();
            e.start_scene_cinematic_play();
            if e.play.is_some() {
                unsafe {
                    SetTimer(hwnd, 3, 16, 0);
                }
            }
        }
        Command::PlayCinematicTimeline => {
            stop_scene_audio();
            e.start_cinematic_play();
            if e.play.is_some() {
                unsafe {
                    SetTimer(hwnd, 3, 16, 0);
                }
            }
        }
        Command::StopCinematicCamera => e.stop_cinematic_camera(),
        Command::PlayScene => {
            stop_scene_audio();
            e.start_play();
            if e.play.is_some() {
                unsafe {
                    SetTimer(hwnd, 3, 16, 0);
                }
            }
        }
        Command::PreviewAudio => {
            let path = choose_dialog(
                hwnd,
                false,
                wide("Audio (*.wav;*.ogg;*.oga)\0*.wav;*.ogg;*.oga\0All files (*.*)\0*.*\0"),
                wide("Preview audio"),
                "wav",
            );
            if let Some(path) = path {
                let result = preview_audio(&path);
                match result {
                    Ok(preview) => {
                        // The command dispatcher owns the editor. The window stores the output worker.
                        AUDIO_PREVIEW.with(|slot| *slot.borrow_mut() = Some(preview));
                        unsafe {
                            SetTimer(hwnd, 7, 100, 0);
                        }
                        e.status = format!("Playing {}", path.display());
                    }
                    Err(error) => {
                        e.status = error.clone();
                        alert(hwnd, &error);
                    }
                }
            }
        }
        Command::AttachAudio => {
            if e.selected.is_none() {
                e.status = "Select an object first".into();
            } else if let Some(path) = choose_dialog(
                hwnd,
                false,
                wide("Audio (*.wav;*.ogg;*.oga)\0*.wav;*.ogg;*.oga\0All files (*.*)\0*.*\0"),
                wide("Attach audio"),
                "wav",
            ) {
                if let Err(error) = e.attach_audio_file(&path) {
                    e.status = error.clone();
                    alert(hwnd, &error);
                }
            }
        }
        Command::ShowAudioInspector => open_workspace(e, crate::editor_chrome::Workspace::Audio, 0),
        Command::NextEmbeddedAudio => e.next_embedded_audio(),
        Command::BakeTopDecal => e.bake_top_decal(),
        Command::BakeViewDecal => e.bake_view_decal(),
        Command::EditViewDecalSize(axis) => e.begin_edit(Field::ViewDecalSize(axis)),
        Command::ResetViewDecalSize => e.reset_view_decal_size(),
        Command::UseDecalTexture => e.use_decal_texture(),
        Command::ClearDecalTexture => e.clear_decal_texture(),
        Command::ImportDecalTexture => {
            if let Some(path) = choose_dialog(
                hwnd,
                false,
                wide("PNG image (*.png)\0*.png\0All files (*.*)\0*.*\0"),
                wide("Import decal texture"),
                "png",
            ) {
                match gana_assets::import_png_texture(&path) {
                    Ok(texture) => e.set_decal_texture(texture),
                    Err(error) => {
                        e.status = "Decal image import failed".into();
                        alert(hwnd, &error);
                    }
                }
            }
        }
        Command::ToggleDecalProjector => e.toggle_decal_projector(),
        Command::FreezeDecalProjector => e.freeze_decal_projector(),
        Command::ReleaseDecalProjector => e.release_decal_projector(),
        Command::NudgeDecalProjector(axis, positive) => e.nudge_decal_projector(axis, positive),
        Command::RotateDecalProjector(axis, positive) => e.rotate_decal_projector(axis, positive),
        Command::BakeFrozenDecal => e.bake_frozen_decal(),
        Command::SelectObjectParent => e.select_object_parent(),
        Command::EditDecalTint(channel) => e.begin_edit(Field::DecalTint(channel)),
        Command::ResetDecalTint => e.reset_decal_tint(),
        Command::EditDecalSurface(channel) => e.begin_edit(Field::DecalSurface(channel)),
        Command::ResetDecalSurface => e.reset_decal_surface(),
        Command::ShowParticleInspector => {
            open_workspace(e, crate::editor_chrome::Workspace::Effects, 1)
        }
        Command::ToggleParticleEmitter => e.toggle_particle_emitter(),
        Command::ToggleParticleSprite => e.toggle_particle_sprite(),
        Command::ClearParticleSprite => e.clear_particle_sprite_texture(),
        Command::ImportParticleSprite => {
            if e.selected_particle_index().is_none() {
                e.status = "Select an object with particles first".into();
            } else if let Some(path) = choose_dialog(
                hwnd,
                false,
                wide("PNG image (*.png)\0*.png\0All files (*.*)\0*.*\0"),
                wide("Import particle sprite"),
                "png",
            ) {
                match gana_assets::import_png_texture(&path) {
                    Ok(texture) => e.set_particle_sprite_texture(texture),
                    Err(error) => {
                        e.status = "Particle sprite import failed".into();
                        alert(hwnd, &error);
                    }
                }
            }
        }
        Command::ToggleParticleAutostart => e.toggle_particle_autostart(),
        Command::ToggleParticlePreview => e.toggle_particle_preview(),
        Command::RestartParticlePreview => e.restart_particle_preview(),
        Command::BurstParticlePreview => e.burst_particle_preview(),
        Command::PauseParticlePreview => e.toggle_particle_preview_pause(),
        Command::StepParticlePreview => e.step_particle_preview(),
        Command::EditParticle(channel) => e.begin_edit(Field::Particle(channel)),
        Command::PreviewSelectedAudio => {
            let Some((clip, emitter)) = e.selected_audio_clip() else {
                e.status = "Select an object with audio first".into();
                return;
            };
            let settings = gana_runtime::VoiceSettings {
                gain: emitter.gain,
                pitch: emitter.pitch,
                ..Default::default()
            };
            let preview = if let Some(reference) = clip.stream_reference() {
                let root = e.audio_root().unwrap_or(std::path::Path::new("."));
                gana_assets::open_scene_audio_stream(reference, &[root])
                    .and_then(|source| gana_runtime::AudioStream::new(source, 4096, 4))
                    .and_then(|stream| audio_output::AudioPreview::play_stream(stream, settings))
            } else {
                audio_output::AudioPreview::play_with_settings(clip.clone(), settings)
            };
            match preview {
                Ok(preview) => {
                    AUDIO_PREVIEW.with(|slot| *slot.borrow_mut() = Some(preview));
                    unsafe {
                        SetTimer(hwnd, 7, 100, 0);
                    }
                    e.status = "Playing selected audio preview".into();
                }
                Err(error) => e.status = format!("Audio preview failed: {error}"),
            }
        }
        Command::ToggleAudioTrigger => e.edit_audio(0),
        Command::ToggleAudioLoop => e.edit_audio(1),
        Command::ToggleAudioSpatial => e.edit_audio(2),
        Command::EditAudioGain => e.begin_edit(Field::Audio(0)),
        Command::EditAudioPitch => e.begin_edit(Field::Audio(1)),
        Command::EditAudioMinDistance => e.begin_edit(Field::Audio(2)),
        Command::EditAudioMaxDistance => e.begin_edit(Field::Audio(3)),
        Command::CycleAudioBus => e.cycle_audio_bus(),
        Command::RemoveAudio => e.edit_audio(3),
        Command::ToggleAudioZone => e.edit_audio_zone(None),
        Command::ExpandAudioZone => e.edit_audio_zone(Some(1.5)),
        Command::ContractAudioZone => e.edit_audio_zone(Some(1. / 1.5)),
        Command::EditAudioZone(channel) => e.begin_edit(Field::AudioZone(channel)),
        Command::StopAudioPreview => {
            AUDIO_PREVIEW.with(|slot| {
                slot.borrow_mut().take();
            });
            unsafe {
                KillTimer(hwnd, 7);
            }
            e.status = "Audio preview stopped".into();
        }
        Command::TogglePlayerCrosshair => e.toggle_player_hud(false),
        Command::ToggleInteractionPrompt => e.toggle_player_hud(true),
        Command::SetPlayerStart => e.set_player_start(false),
        Command::ClearPlayerStart => e.set_player_start(true),
        Command::EditCinematicDuration => e.begin_edit(Field::CinematicDuration),
        Command::PreviewCinematicTime => e.begin_edit(Field::CinematicPreviewTime),
        Command::SelectCinematicMarker => e.begin_edit(Field::CinematicMarkerSelection),
        Command::RemoveSelectedCinematicMarker => e.remove_selected_cinematic_marker(),
        Command::EditSelectedCinematicMarkerName => {
            e.begin_edit(Field::SelectedCinematicMarkerName)
        }
        Command::EditSelectedCinematicMarkerTime => {
            e.begin_edit(Field::SelectedCinematicMarkerTime)
        }
        Command::AddCinematicMarker => e.add_cinematic_marker(),
        Command::RemoveCinematicMarker => e.remove_cinematic_marker(),
        Command::EditCinematicMarkerName => e.begin_edit(Field::CinematicMarkerName),
        Command::EditCinematicMarkerTime => e.begin_edit(Field::CinematicMarkerTime),
        Command::SaveCinematicTimeline => cinematic_timeline_dialog(hwnd, e, true),
        Command::LoadCinematicTimeline => cinematic_timeline_dialog(hwnd, e, false),
        Command::ToggleCameraSequencePlayback => e.toggle_camera_playback(),
        Command::RemoveSelectedCameraKey => e.remove_selected_camera_key(),
        Command::EditCameraSequence(channel) => e.begin_edit(Field::CameraSequence(channel)),
        Command::SaveCameraSequence => camera_sequence_dialog(hwnd, e, true),
        Command::LoadCameraSequence => camera_sequence_dialog(hwnd, e, false),
        Command::CaptureCameraKey => e.capture_camera_key(),
        Command::PreviewCameraSequence => e.preview_camera_sequence(),
        Command::CycleCameraInterpolation => e.cycle_camera_interpolation(),
        Command::ClearCameraSequence => e.clear_camera_sequence(),
        Command::SetSceneCamera => e.set_scene_camera(false),
        Command::ClearSceneCamera => e.set_scene_camera(true),
        Command::ViewSceneCamera => e.view_scene_camera(),
        Command::EditSceneCamera(channel) => e.begin_edit(Field::SceneCamera(channel)),
        Command::ExportPlayer => {
            if let Some(parent) = choose_folder(hwnd, "Choose a parent folder for the game") {
                let result = std::env::current_exe()
                    .map_err(|e| e.to_string())
                    .and_then(|exe| {
                        let player = crate::player_export::player_executable(&exe)?;
                        let roots = e.virtual_texture_roots();
                        let roots: Vec<_> = roots.iter().map(|root| root.as_path()).collect();
                        if e.scene.virtual_texture_bindings.is_empty()
                            && !e
                                .scene
                                .audio_clips
                                .iter()
                                .any(|c| c.clip.stream_reference().is_some())
                        {
                            crate::player_export::export(&parent, &player, &e.scene, &e.hlod_groups)
                        } else {
                            crate::player_export::export_with_resources(
                                &parent,
                                &player,
                                &e.scene,
                                &e.hlod_groups,
                                None,
                                &roots,
                            )
                        }
                    });
                match result {
                    Ok(path) => e.status = format!("Game exported to {}", path.display()),
                    Err(error) => {
                        e.status = error.clone();
                        alert(hwnd, &error);
                    }
                }
            }
        }
        Command::PausePlay => e.toggle_play_pause(),
        Command::StopPlay => {
            stop_scene_audio();
            e.stop_play();
            unsafe {
                KillTimer(hwnd, 3);
            }
        }
        Command::StepPlay => e.step_play(),
        Command::ToggleMeshRayCollider => e.toggle_mesh_ray_collider(),
        Command::AddBoxCollider => e.edit_box_collider(0),
        Command::AddDistanceLimit => e.begin_distance_limit(),
        Command::ToggleColliderTrigger => e.edit_box_collider(1),
        Command::RemoveBoxCollider => e.edit_box_collider(2),
        Command::GrowBoxCollider => e.edit_box_collider(3),
        Command::ShrinkBoxCollider => e.edit_box_collider(4),
        Command::ToggleDynamicBox => e.edit_box_body(0),
        Command::IncreaseBoxMass => e.edit_box_body(1),
        Command::DecreaseBoxMass => e.edit_box_body(2),
        Command::ToggleBoxBounce => e.edit_box_body(3),
        Command::ToggleBoxBuoyancy => e.edit_box_body(4),
        Command::IncreaseWaterDensity => e.edit_box_body(5),
        Command::DecreaseWaterDensity => e.edit_box_body(6),
        Command::ToggleWaterDrag => e.edit_box_body(7),
        Command::TogglePhysicsDebug => e.toggle_physics_debug(),
        Command::ToggleBloom => e.toggle_bloom(),
        Command::ToggleViewportDiagnostics => {
            e.toggle_viewport_diagnostics();
            sync_viewport_timing_timer(hwnd, e);
        }
        Command::ToggleAdaptiveResolution => {
            e.toggle_adaptive_resolution();
            sync_viewport_timing_timer(hwnd, e);
        }
        Command::CycleAdaptiveTarget => e.cycle_adaptive_target(),
        Command::ToggleContactShading => e.toggle_contact_shading(),
        Command::New => new_scene(hwnd, e),
        Command::Open => open(hwnd, e),
        Command::Save => {
            save(hwnd, e, false);
        }
        Command::SaveAs => {
            save(hwnd, e, true);
        }
        Command::OpenBundle => scene_bundle_dialog(hwnd, e, false),
        Command::SaveBundleAs => scene_bundle_dialog(hwnd, e, true),
        Command::AddCube => e.add_cube(),
        Command::AddTerrain => e.add_terrain(),
        Command::AddWater => e.add_water(),
        Command::GentleWaterWaves => e.edit_water_waves(0),
        Command::RoughWaterWaves => e.edit_water_waves(1),
        Command::FlatWaterWaves => e.edit_water_waves(2),
        Command::IncreaseWaterWaveHeight => e.edit_water_waves(3),
        Command::DecreaseWaterWaveHeight => e.edit_water_waves(4),
        Command::IncreaseWaterWaveSpeed => e.edit_water_waves(5),
        Command::DecreaseWaterWaveSpeed => e.edit_water_waves(6),
        Command::ScaleWaterWavelength(positive) => e.transform_water_waves(false, positive),
        Command::RotateWaterWaves(positive) => e.transform_water_waves(true, positive),
        Command::NextWaterWave => e.next_water_wave(),
        Command::AddWaterWave => e.change_water_wave_count(true),
        Command::RemoveWaterWave => e.change_water_wave_count(false),
        Command::EditWaterWave(channel) => e.begin_edit(Field::WaterWave(channel)),
        Command::ShowWaterInspector => {
            open_workspace(e, crate::editor_chrome::Workspace::Effects, 2)
        }
        Command::PauseWaterPreview => {
            e.toggle_water_preview_pause();
            unsafe {
                if e.water_preview.as_ref().is_some_and(|p| !p.paused) {
                    SetTimer(hwnd, 12, 33, 0);
                } else {
                    KillTimer(hwnd, 12);
                }
            }
        }
        Command::StepWaterPreview => e.step_water_preview(),
        Command::ToggleWaterWaves => {
            e.toggle_water_preview();
            if e.water_preview.is_some() {
                unsafe {
                    SetTimer(hwnd, 12, 33, 0);
                }
            } else {
                unsafe {
                    KillTimer(hwnd, 12);
                }
            }
        }
        Command::ImportHeightmap => import_heightmap(hwnd, e),
        Command::ExportHeightmap => export_heightmap(hwnd, e),
        Command::SculptRaise
        | Command::SculptLower
        | Command::SculptSmooth
        | Command::SculptFlatten
        | Command::PaintTerrain => {
            if e.workspace != crate::editor_chrome::Workspace::Terrain {
                open_workspace(e, crate::editor_chrome::Workspace::Terrain, 0);
            }
            match command {
                Command::SculptRaise => e.start_terrain_sculpt(gana_core::BrushMode::Raise),
                Command::SculptLower => e.start_terrain_sculpt(gana_core::BrushMode::Lower),
                Command::SculptSmooth => e.start_terrain_sculpt(gana_core::BrushMode::Smooth),
                Command::SculptFlatten => e.start_terrain_sculpt(gana_core::BrushMode::Flatten),
                _ => e.start_terrain_paint(1),
            }
        }
        Command::PaintBase => e.start_terrain_paint(0),
        Command::PaintGrass => e.start_terrain_paint(1),
        Command::PaintSoil => e.start_terrain_paint(2),
        Command::PaintRock => e.start_terrain_paint(3),
        Command::PaintVegetation | Command::EraseVegetation => {
            crate::vegetation_paint::start(e, matches!(command, Command::PaintVegetation));
        }
        Command::ResetVegetationDensity => crate::vegetation_paint::clear(e),
        Command::ImportLayerImage => import_layer_image(hwnd, e),
        Command::ClearLayerImage => e.set_terrain_layer_texture(None),
        Command::FewerTiles => e.adjust_terrain_tiles(false),
        Command::MoreTiles => e.adjust_terrain_tiles(true),
        Command::DropToTerrain => e.drop_to_terrain(),
        Command::ScatterOnTerrain => e.scatter_on_terrain(),
        Command::ScatterMore => e.adjust_scatter(true, true),
        Command::ScatterLess => e.adjust_scatter(true, false),
        Command::ScatterWider => e.adjust_scatter(false, true),
        Command::ScatterNarrower => e.adjust_scatter(false, false),
        Command::ScatterSteeper => e.adjust_scatter_rule(true, true),
        Command::ScatterFlatter => e.adjust_scatter_rule(true, false),
        Command::ScatterMoreSpacing => e.adjust_scatter_rule(false, true),
        Command::ScatterLessSpacing => e.adjust_scatter_rule(false, false),
        Command::ScatterVariationUp => e.adjust_scatter_variation(true),
        Command::ScatterVariationDown => e.adjust_scatter_variation(false),
        Command::ScatterNextSeed => {
            e.scatter_seed = e.scatter_seed.wrapping_add(1);
            e.status = format!("Scatter seed: {}", e.scatter_seed);
        }
        Command::GenerateTerrainHills => e.generate_terrain_hills(),
        Command::ErodeTerrain => e.erode_terrain(),
        Command::ErodeConnectedTerrain => {
            e.start_connected_erosion();
            if e.terrain_erosion_job.is_some() && unsafe { SetTimer(hwnd, 20, 100, 0) } == 0 {
                e.cancel_connected_erosion();
                e.status = "Could not start terrain erosion polling".into();
            }
        }
        Command::CancelTerrainErosion => {
            e.cancel_connected_erosion();
            unsafe {
                KillTimer(hwnd, 20);
            }
        }
        Command::NextTerrainSeed => {
            e.terrain_seed = e.terrain_seed.wrapping_add(1);
            e.status = format!("Terrain noise seed: {}", e.terrain_seed);
        }
        Command::TerrainAmplitudeUp => e.adjust_terrain_noise(true, true),
        Command::TerrainAmplitudeDown => e.adjust_terrain_noise(true, false),
        Command::TerrainWavelengthUp => e.adjust_terrain_noise(false, true),
        Command::TerrainWavelengthDown => e.adjust_terrain_noise(false, false),
        Command::DrawTerrainPath => e.start_terrain_path(),
        Command::FinishTerrainPath => e.finish_terrain_path(),
        Command::CancelTerrainPath => e.cancel_terrain_path(),
        Command::RemovePathPoint => {
            if let Some(path) = &mut e.terrain_path {
                path.points.pop();
                e.status = format!("Path: {} points", path.points.len());
            }
        }
        Command::WiderTerrainPath => e.adjust_path_width(true),
        Command::NarrowerTerrainPath => e.adjust_path_width(false),
        Command::SculptExit => {
            e.terrain_brush = None;
            e.vegetation_paint = None;
            e.terrain_paint = None;
            e.terrain_hover = None;
            e.status = "Terrain sculpt ended".into();
        }
        Command::BrushLarger => e.adjust_terrain_brush(1.5),
        Command::BrushSmaller => e.adjust_terrain_brush(1. / 1.5),
        Command::Duplicate => e.duplicate(),
        Command::Delete => e.delete(),
        Command::Undo if e.ui.active => {
            e.status = if e.ui.undo() {
                "UI edit undone"
            } else {
                "No UI edits to undo"
            }
            .into();
        }
        Command::Redo if e.ui.active => {
            e.status = if e.ui.redo() {
                "UI edit redone"
            } else {
                "No UI edits to redo"
            }
            .into();
        }
        Command::Undo => e.undo(),
        Command::Redo => e.redo(),
        Command::Focus => e.focus(),
        Command::Move => e.mode = Mode::Move,
        Command::Rotate => e.mode = Mode::Rotate,
        Command::Scale => e.mode = Mode::Scale,
        Command::ToggleSnap => e.toggle_snap(),
        Command::SetParent => e.begin_parent(),
        Command::NewSceneFolder => e.new_scene_folder(false),
        Command::MoveToNewSceneFolder => e.new_scene_folder(true),
        Command::MoveToSceneFolder => e.begin_folder_move(),
        Command::RemoveFromSceneFolder => e.remove_from_folder(),
        Command::RenameSceneFolder => e.edit_selected_folder(false),
        Command::DeleteSceneFolder => e.edit_selected_folder(true),
        Command::ClearParent => e.apply_parent(None),
        Command::SetParentLocal => e.begin_parent_local(),
        Command::ClearParentLocal => e.clear_parent_local(),
        Command::ImportMesh => import_mesh(hwnd, e),
        Command::ImportModelSections => import_model_sections(hwnd, e),
        Command::BuildVirtualTexture(usage) => build_virtual_texture(hwnd, e, usage),
        Command::GenerateLod => e.generate_lod(),
        Command::IncreaseLodDistance => e.edit_lod_chain(Some(1.5)),
        Command::DecreaseLodDistance => e.edit_lod_chain(Some(1. / 1.5)),
        Command::RemoveLodChain => e.edit_lod_chain(None),
        Command::ReimportSource => refresh_source(hwnd, e, false),
        Command::RelinkSource => refresh_source(hwnd, e, true),
        Command::InspectDependencies => inspect_dependencies(hwnd, e),
        Command::SavePrefab => save_prefab(hwnd, e),
        Command::PlacePrefab => place_prefab(hwnd, e),
        Command::SyncPrefab => update_prefab(hwnd, e, false, false),
        Command::RevertPrefab => update_prefab(hwnd, e, true, false),
        Command::ApplyPrefab => update_prefab(hwnd, e, false, true),
        Command::TogglePrefabAutoSync => {
            e.prefab_auto_sync = !e.prefab_auto_sync;
            e.status = if e.prefab_auto_sync {
                "Prefab auto sync on"
            } else {
                "Prefab auto sync off"
            }
            .into();
        }
        Command::OpenAssetFolder => {
            if let Some(root) = choose_asset_folder(hwnd) {
                scan_project_assets(e, &root);
                schedule_project_scan(hwnd, e);
            }
        }
        Command::OpenPagedCatalog => {
            let Some(index) = choose_dialog(
                hwnd,
                false,
                wide("Gana catalog (*.gana-catalog)\0*.gana-catalog\0All files (*.*)\0*.*\0"),
                wide("Open disk-backed asset catalog"),
                "gana-catalog",
            ) else {
                return;
            };
            let Some(root) = choose_asset_folder(hwnd) else {
                return;
            };
            let paged = match crate::paged_browser::PagedBrowser::open(&index, &root) {
                Ok(paged) => paged,
                Err(error) => {
                    e.status = error.clone();
                    alert(hwnd, &error);
                    return;
                }
            };
            let switching = e
                .project_catalog
                .as_ref()
                .is_none_or(|c| c.root != paged.root);
            if switching && !can_discard_project_registry(hwnd, e) {
                return;
            }
            if switching {
                e.project_registry = Default::default();
            }
            e.catalog_scan = None;
            unsafe {
                KillTimer(hwnd, 15);
            }
            e.project_catalog = Some(gana_assets::ProjectCatalog {
                root: paged.root.clone(),
                assets: Vec::new(),
            });
            e.content_catalog = Some(gana_assets::ContentCatalog {
                root: paged.root.clone(),
                assets: Vec::new(),
            });
            e.paged_catalog = Some(paged);
            e.content_focus = None;
            e.browser.invalidate_catalog_search();
            e.status = "Disk-backed asset catalog opened".into();
        }
        Command::ShowProjectAssets => show_project_assets(e),
        Command::RefreshProjectAssets => {
            if e.paged_catalog.is_some() {
                e.status = "Rebuild the disk catalog and reopen it to refresh".into();
                return;
            }
            if let Some(root) = e.project_catalog.as_ref().map(|c| c.root.clone()) {
                scan_project_assets(e, &root);
                schedule_project_scan(hwnd, e);
            } else {
                e.status = "Open an asset folder first".into();
            }
        }
        Command::IndexProjectModel => index_project_model(hwnd, e),
        Command::InspectProjectImpact => inspect_project_impact(hwnd, e),
        Command::InspectDependencyImpact => inspect_file_impact(hwnd, e),
        Command::SaveDependencyIndex => save_dependency_index(hwnd, e),
        Command::InspectDiskDependencyImpact => inspect_disk_dependency_impact(hwnd, e),
        Command::SaveProjectRegistry => {
            save_project_registry(hwnd, e, false);
        }
        Command::SaveProjectRegistryAs => {
            save_project_registry(hwnd, e, true);
        }
        Command::LoadProjectRegistry => load_project_registry(hwnd, e),
        Command::IndexAllProjectModels => start_project_index(hwnd, e),
        Command::CancelProjectIndex => {
            if e.project_registry.cancel_index() {
                unsafe {
                    KillTimer(hwnd, 8);
                }
                e.status = "Project indexing cancelled; staged changes discarded".into();
            } else {
                e.status = "No project indexing is running".into();
            }
        }
        Command::StartProjectWatch => start_project_watch(hwnd, e),
        Command::StopProjectWatch => {
            e.project_registry.stop_watch();
            e.project_registry.clear_pending_changes();
            unsafe {
                KillTimer(hwnd, 9);
            }
            e.status = "Project asset watch stopped".into();
        }
        Command::ReviewProjectChanges => match e.project_registry.change_report() {
            Ok(report) => {
                unsafe {
                    MessageBoxW(
                        hwnd,
                        wide(&report).as_ptr(),
                        wide("Project asset changes").as_ptr(),
                        0x40,
                    );
                }
                e.status = "Project asset changes reviewed".into();
            }
            Err(error) => e.status = error,
        },
        Command::DismissProjectChanges => {
            e.project_registry.dismiss_changes();
            e.status = "Project asset change notices dismissed".into();
        }
        Command::ReviewAffectedSceneSources => reimport_affected_sources(hwnd, e, true),
        Command::ReimportAffectedSceneSources => reimport_affected_sources(hwnd, e, false),
        Command::ToggleAutomaticSceneReimport => {
            e.automatic_scene_reimport = !e.automatic_scene_reimport;
            e.project_registry.clear_pending_changes();
            if !e.automatic_scene_reimport && e.scene_reimport_automatic {
                e.scene_reimport = None;
                e.scene_reimport_automatic = false;
                unsafe {
                    KillTimer(hwnd, 10);
                }
            }
            e.status = if e.automatic_scene_reimport {
                "Automatic scene reimport enabled while indexed asset watch runs"
            } else {
                "Automatic scene reimport disabled; applied batches retained"
            }
            .into();
        }
        Command::CancelSceneReimport => {
            if e.scene_reimport.take().is_some() {
                e.scene_reimport_automatic = false;
                unsafe {
                    KillTimer(hwnd, 10);
                }
                e.status = "Scene reimport cancelled; applied batches retained".into();
            } else {
                e.status = "No scene reimport is running".into();
            }
        }
        Command::SceneLighting => open_workspace(e, crate::editor_chrome::Workspace::Lighting, 0),
        Command::EnvironmentLighting => {
            open_workspace(e, crate::editor_chrome::Workspace::Lighting, 1)
        }
        Command::PostProcessing => open_workspace(e, crate::editor_chrome::Workspace::Effects, 0),
        Command::AddPointLight => {
            let count = e.scene.point_lights.len();
            e.add_point_light();
            if e.scene.point_lights.len() > count {
                open_workspace(e, crate::editor_chrome::Workspace::Scene, 0);
                e.select_outline_light(crate::scene_outline::Item::Point(count));
            }
        }
        Command::EditPointLights => open_workspace(e, crate::editor_chrome::Workspace::Lighting, 2),
        Command::NextPointLight => e.next_point_light(),
        Command::DeletePointLight => e.delete_point_light(),
        Command::AddSpotLight => {
            let count = e.scene.spot_lights.len();
            e.add_spot_light();
            if e.scene.spot_lights.len() > count {
                open_workspace(e, crate::editor_chrome::Workspace::Scene, 0);
                e.select_outline_light(crate::scene_outline::Item::Spot(count));
            }
        }
        Command::EditSpotLights => open_workspace(e, crate::editor_chrome::Workspace::Lighting, 3),
        Command::NextSpotLight => e.next_spot_light(),
        Command::DeleteSpotLight => e.delete_spot_light(),
        Command::AimSpotLight => e.aim_spot_at_selection(),
        Command::DockLeft => {
            e.dock.join_inspector();
            e.dock.move_to(Side::Left);
            e.status = "Panels docked left".into();
        }
        Command::DockRight => {
            e.dock.join_inspector();
            e.dock.move_to(Side::Right);
            e.status = "Panels docked right".into();
        }
        Command::TogglePanels => {
            e.dock.toggle();
            e.status = if e.dock.visible {
                "Panels shown"
            } else {
                "Panels hidden"
            }
            .into();
        }
        Command::ToggleScenePanel => {
            e.dock.toggle_scene();
            e.status = if e.dock.scene_visible {
                "Scene panel shown"
            } else {
                "Scene panel hidden"
            }
            .into();
        }
        Command::ToggleInspectorPanel => {
            e.dock.toggle_inspector();
            e.status = if e.dock.inspector_visible {
                "Inspector shown"
            } else {
                "Inspector hidden"
            }
            .into();
        }
        Command::DockInspectorLeft => {
            e.dock.dock_inspector(Side::Left);
            e.status = "Inspector docked left".into();
        }
        Command::DockInspectorRight => {
            e.dock.dock_inspector(Side::Right);
            e.status = "Inspector docked right".into();
        }
        Command::JoinInspector => {
            e.dock.join_inspector();
            e.status = "Inspector joined to scene".into();
        }
        Command::FloatInspector => {
            e.dock.float_inspector();
            e.status = "Inspector floating".into();
        }
        Command::DetachInspector => {
            e.dock.detach_inspector();
            e.status = "Inspector detached".into();
        }
        Command::ResetLayout => {
            e.dock = dock::Dock::standard();
            e.status = "Panel layout reset".into();
        }
    }
}
fn details_click(hwnd: Handle, e: &mut Editor, hit: crate::details::Hit) {
    use crate::details::{Action, Hit, Row};
    e.commit_edit();
    match hit {
        Hit::Search => e.begin_edit(Field::DetailsSearch),
        Hit::Row(Row::Section(section, ..)) => e.details.toggle(section),
        Hit::Row(Row::Property(_, _, field)) => e.begin_edit(field),
        Hit::Row(Row::Action(_, action)) => match action {
            Action::InspectDiskImpact => execute(hwnd, e, Command::InspectDiskDependencyImpact),
            Action::ImportModel => {
                let path = e.project_catalog.as_ref().and_then(|catalog| {
                    let asset = catalog.assets.iter().find(|a| {
                        Some(
                            a.relative_path
                                .to_string_lossy()
                                .replace('\\', "/")
                                .as_str(),
                        ) == e.project_registry.focused()
                    })?;
                    let path = catalog.source_path(asset).canonicalize().ok()?;
                    path.starts_with(&catalog.root).then_some(path)
                });
                if let Some(path) = path {
                    import_mesh_at(hwnd, e, path);
                    e.asset_view = false;
                    e.project_view = false;
                } else {
                    e.status = "Project model is unavailable".into();
                }
            }
            Action::AttachAudio => execute(hwnd, e, Command::AttachAudio),
            Action::BuildContentVirtualTexture(usage) => {
                execute(hwnd, e, Command::BuildVirtualTexture(usage))
            }
            Action::InspectMeshMaterials(mesh) => {
                e.content_focus = None;
                e.asset_view = false;
                e.project_view = false;
                e.details.asset_mode = true;
                e.details.project_mode = false;
                e.details.asset = Some(mesh);
                e.details.material_slot = None;
                e.details.query.clear();
                e.details.scroll = 0;
            }
            Action::InspectMaterialSlot(mesh, slot) => {
                e.details.material_slot = Some((mesh, slot));
                e.details.query.clear();
                e.details.scroll = 0;
            }
            Action::CloseMaterialSlot => {
                e.details.material_slot = None;
                e.details.scroll = 0;
            }
            Action::AssignVirtualTexture(mesh, slot, channel) => {
                assign_virtual_texture(hwnd, e, mesh, slot, channel)
            }
            Action::RemoveVirtualTexture(mesh, slot, channel) => {
                e.remove_virtual_texture(mesh, slot, channel)
            }
            Action::PreviewContentAudio | Action::AttachContentAudio | Action::UseContentDecal => {
                let path = e.content_focus.and_then(|i| {
                    let catalog = e.content_catalog.as_ref()?;
                    let path = catalog
                        .root
                        .join(&catalog.assets.get(i)?.relative_path)
                        .canonicalize()
                        .ok()?;
                    path.starts_with(&catalog.root).then_some(path)
                });
                let result = if let Some(path) = path {
                    match action {
                        Action::PreviewContentAudio => preview_audio(&path).map(|preview| {
                            AUDIO_PREVIEW.with(|slot| *slot.borrow_mut() = Some(preview));
                            unsafe {
                                SetTimer(hwnd, 7, 100, 0);
                            }
                            e.status = format!("Playing {}", path.display());
                        }),
                        Action::AttachContentAudio => e.attach_audio_file(&path),
                        Action::UseContentDecal => gana_assets::import_texture(&path)
                            .map(|texture| e.set_decal_texture(texture)),
                        _ => unreachable!(),
                    }
                } else {
                    Err("Content source is unavailable".into())
                };
                if let Err(error) = result {
                    e.status = error.clone();
                    alert(hwnd, &error);
                }
            }
            Action::AudioLoop => e.edit_audio(1),
            Action::AudioSpatial => e.edit_audio(2),
            Action::ChooseColor => {
                if let Some(o) = e.selected.and_then(|i| e.scene.objects.get(i)) {
                    let c = e.object_material(o).base_color;
                    e.color_picker = Some(crate::editor_chrome::rgb_to_hsv([c[0], c[1], c[2]]));
                }
            }
            Action::Particles => {
                let was_missing = e.selected_particle_index().is_none();
                e.toggle_particle_emitter();
                if was_missing && e.selected_particle_index().is_some() {
                    e.details.toggle(crate::details::Section::Particles);
                }
            }
            Action::OpenParticles => e.show_particle_inspector(),
            Action::PlaceAsset => {
                if let Some(id) = e.details.asset {
                    e.place_asset(id);
                }
            }
            Action::AddBox => e.edit_box_collider(0),
            Action::AddDistanceLimit => e.begin_distance_limit(),
            Action::AddVegetationSpecies => crate::vegetation_fields::add_species(e),
            Action::RemoveVegetationSpecies(id) => crate::vegetation_fields::remove_species(e, id),
            Action::ClearVegetation => crate::vegetation_fields::clear(e),
            Action::PaintVegetation(fill) => crate::vegetation_paint::start(e, fill),
            Action::ResetVegetationDensity => crate::vegetation_paint::clear(e),
            Action::RemoveDistanceLimit(index) => e.remove_distance_limit(index),
            Action::RemoveBox => e.edit_box_collider(2),
            Action::ResetCollisionFilter => crate::details::reset_collision_filter(e),
            Action::Trigger => e.edit_box_collider(1),
            Action::Dynamic => e.edit_box_body(0),
            Action::MeshRay => e.toggle_mesh_ray_collider(),
            Action::Buoyancy => e.edit_box_body(4),
            Action::OpenMaterial => {
                open_workspace(e, crate::editor_chrome::Workspace::Materials, 0)
            }
            Action::OpenTerrain => open_workspace(e, crate::editor_chrome::Workspace::Terrain, 0),
            Action::OpenLighting => open_workspace(e, crate::editor_chrome::Workspace::Lighting, 0),
            Action::OpenEnvironment => {
                open_workspace(e, crate::editor_chrome::Workspace::Lighting, 1)
            }
            Action::AddPointLight => execute(hwnd, e, Command::AddPointLight),
            Action::AddSpotLight => execute(hwnd, e, Command::AddSpotLight),
            Action::AddReflectionProbe => e.add_reflection_probe(),
            Action::RemoveReflectionProbe => e.remove_reflection_probe(),
            Action::DeleteSceneLight => match e.outline_selected {
                Some(crate::scene_outline::Item::Point(i)) => {
                    e.point_light_index = Some(i);
                    e.delete_point_light();
                }
                Some(crate::scene_outline::Item::Spot(i)) => {
                    e.spot_light_index = Some(i);
                    e.delete_spot_light();
                }
                _ => {}
            },
            Action::OpenAudio => open_workspace(e, crate::editor_chrome::Workspace::Audio, 0),
            Action::AudioZone => e.edit_audio_zone(None),
        },
        Hit::Row(Row::Info(_) | Row::ReadOnly(..)) => {}
    }
}

fn browser_click(hwnd: Handle, e: &mut Editor, x: i32, y: i32, w: i32, h: i32) -> bool {
    use crate::browser::{self, Item, Layout};
    let Some(layout) = Layout::new(w, h, e.dock) else {
        return false;
    };
    if !(layout.top..h - BOTTOM).contains(&y) || x >= layout.width {
        return false;
    }
    if layout.search_rect().contains(x, y) {
        e.begin_edit(Field::BrowserSearch);
        if e.paged_catalog.is_some() {
            unsafe {
                SetTimer(hwnd, 16, 150, 0);
            }
        }
    } else if layout.import_rect().contains(x, y) {
        e.commit_edit();
        execute(hwnd, e, Command::ImportMesh);
    } else if let Some(index) = layout.hit(x, y) {
        let mut item = browser::page(e, e.browser.scroll * layout.columns + index, 1)
            .0
            .first()
            .map(|i| i.0);
        e.commit_edit();
        if let Some(Item::Paged(index)) = item {
            if let Some(paged) = e.paged_catalog.take() {
                let selection = paged.select(e, index);
                e.paged_catalog = Some(paged);
                match selection {
                    Ok(selected) => item = Some(selected),
                    Err(error) => {
                        e.status = error;
                        return true;
                    }
                }
            }
        } else if let Some(paged) = &e.paged_catalog {
            paged.selected.set(None);
        }
        match item {
            Some(Item::Media(i)) => {
                open_workspace(e, crate::editor_chrome::Workspace::Scene, 0);
                e.asset_view = false;
                e.project_view = false;
                e.details.asset_mode = false;
                e.details.project_mode = false;
                e.content_focus = Some(i);
                e.details.query.clear();
                e.details.scroll = 0;
                e.dock.visible = true;
                e.dock.inspector_visible = true;
                e.status = "Content asset selected".into();
            }
            Some(Item::Mesh(id)) => {
                e.content_focus = None;
                open_workspace(e, crate::editor_chrome::Workspace::Scene, 0);
                e.asset_view = false;
                e.project_view = false;
                e.details.asset_mode = true;
                e.details.project_mode = false;
                e.details.asset = Some(id);
                e.details.material_slot = None;
                e.details.query.clear();
                e.details.scroll = 0;
                e.dock.visible = true;
                e.dock.inspector_visible = true;
                e.status = "Mesh asset selected".into();
            }
            Some(Item::Project(i)) => {
                e.content_focus = None;
                let result = e
                    .project_catalog
                    .as_ref()
                    .ok_or_else(|| "Project catalog unavailable".to_string())
                    .and_then(|catalog| e.project_registry.focus(catalog, i));
                match result {
                    Ok(()) => {
                        open_workspace(e, crate::editor_chrome::Workspace::Scene, 0);
                        e.asset_view = false;
                        e.project_view = false;
                        e.details.project_mode = true;
                        e.details.asset_mode = false;
                        e.details.query.clear();
                        e.details.scroll = 0;
                        e.dock.visible = true;
                        e.dock.inspector_visible = true;
                        e.status = "Project model selected".into();
                    }
                    Err(error) => e.status = error,
                }
            }
            Some(Item::Paged(_)) | None => {}
        }
    }
    invalidate(hwnd);
    true
}

fn outline_at(
    e: &Editor,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> Option<(crate::scene_outline::Item, usize, bool)> {
    if !e.dock.scene_visible || e.asset_view {
        return None;
    }
    let geometry = e.dock.geometry_in(w, h);
    let left = geometry.panel_x?;
    let top = 88 + crate::editor::PANEL_SHIFT;
    if !(left..left + geometry.panel_width).contains(&x)
        || !(top..top + e.dock.scene_rows(geometry, h) as i32 * 24).contains(&y)
    {
        return None;
    }
    crate::scene_outline::rows(&e.scene, &e.outline_collapsed)
        .get(e.list_scroll + ((y - top) / 24) as usize)
        .copied()
}

fn click(hwnd: Handle, e: &mut Editor, x: i32, y: i32, w: i32, h: i32) {
    let geometry = e.dock.geometry_in(w, h);
    let vw = geometry.panel_x.or(geometry.inspector_x).unwrap_or(w);
    let vh = e.dock.viewport_height(h);
    if let Some(palette) = &e.palette {
        let mut layout = PaletteLayout::new(geometry.viewport_width as f32);
        layout.x += geometry.viewport_x as f32;
        let command = layout.hit(x as f32, y as f32).and_then(|row| {
            palette
                .matches()
                .get(PaletteLayout::page(palette.selected) + row)
                .copied()
        });
        e.palette = None;
        if let Some(command) = command {
            execute(hwnd, e, command);
        }
        return;
    }
    if e.distance_source.is_some() {
        let top = 88 + crate::editor::PANEL_SHIFT;
        let rows = e.dock.scene_rows(geometry, h);
        if e.dock.scene_visible
            && geometry
                .panel_x
                .is_some_and(|left| (left..left + geometry.panel_width).contains(&x))
            && (top..top + rows as i32 * 24).contains(&y)
        {
            let row = e.list_scroll + ((y - top) / 24) as usize;
            if let Some((crate::scene_outline::Item::Object(index), _, _)) =
                crate::scene_outline::rows(&e.scene, &e.outline_collapsed)
                    .get(row)
                    .copied()
            {
                e.finish_distance_limit(e.scene.objects[index].id);
            }
        }
        return;
    }
    if let Some(hit) = crate::details::hit(e, geometry, h, x, y) {
        details_click(hwnd, e, hit);
        return;
    }
    let split = geometry.floating.is_some()
        || geometry
            .inspector_x
            .is_some_and(|ix| Some(ix) != geometry.panel_x);
    let on_inspector = geometry.floating.is_some_and(|r| r.contains(x, y))
        || (geometry.floating.is_none()
            && split
            && y >= TOP
            && y < h - BOTTOM - e.dock.bottom_pixels(h)
            && geometry
                .inspector_x
                .is_some_and(|ix| (ix..ix + geometry.panel_width).contains(&x)));
    let (x, mut y) = if on_inspector {
        (
            vw + x - geometry.inspector_x.unwrap(),
            y - geometry.inspector_offset,
        )
    } else {
        (x, y)
    };
    if y >= TOP
        && ((geometry.floating.is_none() && on_inspector)
            || (!on_inspector
                && geometry
                    .panel_x
                    .is_some_and(|left| (left..left + geometry.panel_width).contains(&x))))
    {
        y -= crate::editor::PANEL_SHIFT;
    }
    if e.parenting.is_some() {
        if e.dock.scene_visible && geometry.panel_x.is_some() && x >= vw && (88..256).contains(&y) {
            let row = e.list_scroll + ((y - 88) / 24) as usize;
            if let Some((crate::scene_outline::Item::Object(index), _, _)) =
                crate::scene_outline::rows(&e.scene, &e.outline_collapsed)
                    .get(row)
                    .copied()
            {
                e.apply_parent(Some(e.scene.objects[index].id));
            }
        }
        return;
    }
    e.commit_edit();
    if y < TOP {
        if let Some(index) = tooltip::hit(x, y) {
            if index == tooltip::CONTENT_TOOL {
                chrome_action(hwnd, e, crate::editor_chrome::Action::ToggleBrowser);
            } else if let Some(command) = tooltip::TOOLS[index].command {
                execute(hwnd, e, command);
            } else {
                e.palette = Some(Palette::default());
            }
        }
    } else if y >= h - BOTTOM {
    } else if on_inspector
        || (geometry.panel_x.is_some() && x >= vw && x < vw + geometry.panel_width)
    {
        let y = if e.dock.inspector_visible && !e.dock.scene_visible && !on_inspector {
            y - geometry.inspector_offset
        } else {
            y
        };
        if geometry.inspector_x.is_some()
            && (!split || on_inspector)
            && !crate::details::active(e)
            && (266..300).contains(&y)
            && x - vw >= geometry.panel_width - 20
        {
            e.dock.toggle_inspector();
            return;
        }
        if e.dock.scene_visible && (56..86).contains(&y) {
            if !e.asset_view
                && (geometry.panel_width - 32..geometry.panel_width - 4).contains(&(x - vw))
            {
                e.new_scene_folder(false);
                return;
            }
            if (0..=72).contains(&(x - vw)) {
                e.asset_view = false;
                e.project_view = false;
            }
            return;
        }
        let py = y as f32;
        let scene_rows = e.dock.scene_rows(geometry, h);
        if e.dock.scene_visible && (88. ..88. + scene_rows as f32 * 24.).contains(&py) {
            if e.asset_view && y < 112 {
                e.begin_edit(Field::AssetSearch);
                return;
            }
            let row = e.list_scroll + ((y - 88) / 24) as usize;
            if e.asset_view && e.project_view {
                let index = e
                    .asset_indices()
                    .nth(e.asset_scroll + ((y - 112) / 24) as usize);
                if let (Some(index), Some(catalog)) = (index, e.project_catalog.as_ref()) {
                    if let Err(error) = e.project_registry.focus(catalog, index) {
                        e.status = error;
                        return;
                    }
                }
                if index.is_some() {
                    e.details.scroll = 0;
                    e.details.query.clear();
                    e.dock.inspector_visible = true;
                    e.dock.visible = true;
                    e.status = "Project model selected".into();
                }
            } else if e.asset_view {
                let index = e
                    .asset_indices()
                    .nth(e.asset_scroll + ((y - 112) / 24) as usize);
                if let Some(id) = index.and_then(|i| e.scene.assets.get(i)).map(|a| a.id) {
                    e.details.asset = Some(id);
                    e.details.material_slot = None;
                    e.details.scroll = 0;
                    e.details.query.clear();
                    e.dock.inspector_visible = true;
                    e.dock.visible = true;
                    e.status = "Mesh asset selected".into();
                }
            } else if let Some((item, depth, expandable)) =
                crate::scene_outline::rows(&e.scene, &e.outline_collapsed)
                    .get(row)
                    .copied()
            {
                use crate::scene_outline::Item;
                if let (Some(_), Item::Folder(id)) = (e.folder_move, item) {
                    e.finish_folder_move(id);
                    return;
                }
                if e.folder_move.is_some() {
                    e.status = "Click a scene folder or press Escape to cancel".into();
                    return;
                }
                if expandable
                    && (12 + depth.min(6) as i32 * 12..26 + depth.min(6) as i32 * 12)
                        .contains(&(x - vw))
                {
                    if !e.outline_collapsed.remove(&item) {
                        e.outline_collapsed.insert(item);
                    }
                    return;
                }
                if matches!(item, Item::Point(_) | Item::Spot(_)) {
                    open_workspace(e, crate::editor_chrome::Workspace::Scene, 0);
                    e.select_outline_light(item);
                    e.status = "Light selected".into();
                    return;
                }
                let Item::Object(index) = item else {
                    open_workspace(e, crate::editor_chrome::Workspace::Scene, 0);
                    e.selected = None;
                    e.outline_selected = Some(item);
                    e.content_focus = None;
                    e.details.asset_mode = false;
                    e.details.project_mode = false;
                    e.details.query.clear();
                    e.details.scroll = 0;
                    e.lighting_view = false;
                    e.material_view = false;
                    e.audio_view = false;
                    e.water_view = false;
                    e.particle_page = None;
                    e.dock.visible = true;
                    e.dock.inspector_visible = true;
                    return;
                };
                if e.workspace != crate::editor_chrome::Workspace::Scene {
                    open_workspace(e, crate::editor_chrome::Workspace::Scene, 0);
                }
                e.selected = Some(index);
                e.reveal_selection();
                e.details.scroll = 0;
                e.lighting_view = false;
                e.material_view = false;
                e.audio_view = false;
                e.water_view = false;
                e.particle_page = None;
                e.terrain_brush = None;
                e.vegetation_paint = None;
                e.terrain_paint = None;
                e.terrain_hover = None;
                e.status = "Object selected".into();
            }
        } else if geometry.inspector_x.is_some() && (!split || on_inspector) && y >= 266 {
            if (266..300).contains(&y) {
                if e.water_view {
                    if (0..=239).contains(&(x - vw)) {
                        e.water_view = false;
                    }
                } else if e.particle_page.is_some() {
                    if (0..=239).contains(&(x - vw)) {
                        e.particle_page = None;
                    }
                } else if e.audio_view {
                    if (0..=239).contains(&(x - vw)) {
                        e.audio_view = false;
                        e.water_view = false;
                    }
                } else if e.lighting_view {
                    match x - vw {
                        0..=185 => e.lighting_view = false,
                        190..=239 if e.post_view => e.set_post_processing(Default::default()),
                        190..=239 if e.environment_view => e.set_environment(Default::default()),
                        190..=239
                            if e.point_light_index.is_some() || e.spot_light_index.is_some() =>
                        {
                            e.show_lighting()
                        }
                        190..=239 => e.reset_lighting(),
                        _ => {}
                    }
                } else if e.material_view {
                    match x - vw {
                        0..=112 => e.material_view = false,
                        190..=239 => e.reset_material(),
                        _ => {}
                    }
                } else {
                    // Object properties stay in the inspector. Other tools have workspace tabs.
                }
            } else if e.water_view {
                let local = x - vw;
                if (12..geometry.panel_width - 12).contains(&local) {
                    let half = (geometry.panel_width - 28) as f32 / 2.;
                    let third = (geometry.panel_width - 32) as f32 / 3.;
                    match y {
                        310..=335 => e.change_water_wave_count((local as f32 - 12.) < half + 4.),
                        344..=369 => e.next_water_wave(),
                        378..=403 => {
                            let preset = ((local as f32 - 12.) / (third + 4.)) as u8;
                            if preset < 3 {
                                e.edit_water_waves(preset);
                            }
                        }
                        412..=437 => {
                            let button = ((local as f32 - 12.) / (third + 4.)) as u8;
                            match button {
                                0 => execute(hwnd, e, Command::ToggleWaterWaves),
                                1 => execute(hwnd, e, Command::PauseWaterPreview),
                                2 => execute(hwnd, e, Command::StepWaterPreview),
                                _ => {}
                            }
                        }
                        450..=619 if local >= 136 && (y - 450) % 34 < 26 => {
                            let channel = ((y - 450) / 34) as usize;
                            if channel < 5 {
                                e.begin_edit(Field::WaterWave(channel));
                            }
                        }
                        _ => {}
                    }
                }
            } else if let Some(page) = e.particle_page {
                let local = x - vw;
                if (12..geometry.panel_width - 12).contains(&local) {
                    if (310..336).contains(&y) {
                        let width = (geometry.panel_width - 32) as f32 / 3.;
                        let tab = ((local as f32 - 12.) / (width + 4.)) as usize;
                        if tab < 3 {
                            e.particle_page = Some(tab);
                        }
                    } else if (344..370).contains(&y) {
                        e.toggle_particle_emitter();
                    } else if (378..404).contains(&y) {
                        let width = (geometry.panel_width - 32) as f32 / 3.;
                        match ((local as f32 - 12.) / (width + 4.)) as usize {
                            0 => e.toggle_particle_autostart(),
                            1 => e.toggle_particle_preview_pause(),
                            2 => e.step_particle_preview(),
                            _ => {}
                        }
                    } else if (412..438).contains(&y) && e.selected_particle_index().is_some() {
                        let width = (geometry.panel_width - 32) as f32 / 3.;
                        let button = ((local as f32 - 12.) / (width + 4.)) as usize;
                        match button {
                            0 => e.toggle_particle_preview(),
                            1 => e.restart_particle_preview(),
                            2 => e.burst_particle_preview(),
                            _ => {}
                        }
                    } else if page == 0
                        && (674..700).contains(&y)
                        && local >= 136
                        && e.selected_particle_index().is_some()
                    {
                        e.begin_edit(Field::Particle(26));
                    } else if page == 1
                        && (674..700).contains(&y)
                        && local >= 136
                        && e.selected_particle_index().is_some()
                    {
                        e.begin_edit(Field::Particle(25));
                    } else if page == 2
                        && (680..706).contains(&y)
                        && e.selected_particle_index().is_some()
                    {
                        let width = (geometry.panel_width - 32) as f32 / 3.;
                        match ((local as f32 - 12.) / (width + 4.)) as usize {
                            0 => e.toggle_particle_sprite(),
                            1 => execute(hwnd, e, Command::ImportParticleSprite),
                            2 => e.clear_particle_sprite_texture(),
                            _ => {}
                        }
                    } else if local >= 136 && e.selected_particle_index().is_some() {
                        let (start, count) = match page {
                            0 => (0, 9),
                            1 => (9, 8),
                            _ => (17, 8),
                        };
                        if (450..450 + count * 28).contains(&y) && (y - 450) % 28 < 26 {
                            e.begin_edit(Field::Particle((start + (y - 450) / 28) as usize));
                        }
                    }
                }
            } else if e.audio_view {
                if x >= vw + 12 {
                    match y {
                        310..=335 => execute(hwnd, e, Command::AttachAudio),
                        344..=369 => {
                            if e.selected_audio_index().is_some() {
                                e.edit_audio(0);
                            } else {
                                e.next_embedded_audio();
                            }
                        }
                        378..=403 => e.edit_audio(1),
                        412..=437 => e.edit_audio(2),
                        446..=471 => e.cycle_audio_bus(),
                        632..=657 => e.edit_audio(3),
                        666..=691 => execute(hwnd, e, Command::PreviewSelectedAudio),
                        700..=725 => execute(hwnd, e, Command::StopAudioPreview),
                        734..=759 => execute(hwnd, e, Command::NextEmbeddedAudio),
                        _ => {}
                    }
                    for channel in 0..4 {
                        let top = 488 + channel as i32 * 34;
                        if (top..top + 26).contains(&y) && x >= vw + 136 {
                            e.begin_edit(Field::Audio(channel));
                        }
                    }
                }
            } else if e.lighting_view {
                if e.post_view {
                    if (326..352).contains(&y) && x >= vw + 136 {
                        e.toggle_bloom();
                    }
                    for channel in 0..2 {
                        let top = 360 + channel as i32 * 34;
                        if (top..top + 26).contains(&y) && x >= vw + 136 {
                            e.begin_edit(Field::PostProcessing(channel));
                        }
                    }
                    if (476..502).contains(&y) {
                        let mode = match x - vw {
                            12..=83 => Some(gana_core::Antialiasing::Off),
                            90..=161 => Some(gana_core::Antialiasing::FxaaLow),
                            168..=239 => Some(gana_core::Antialiasing::FxaaHigh),
                            _ => None,
                        };
                        if let Some(mode) = mode {
                            e.set_antialiasing(mode);
                        }
                    }
                    if (516..542).contains(&y) && x >= vw + 136 {
                        e.begin_edit(Field::PostProcessing(2));
                    }
                    if (572..598).contains(&y) {
                        let quality = match x - vw {
                            12..=83 => Some(gana_core::RenderQuality::Performance),
                            90..=161 => Some(gana_core::RenderQuality::Balanced),
                            168..=239 => Some(gana_core::RenderQuality::Quality),
                            _ => None,
                        };
                        if let Some(quality) = quality {
                            e.set_render_quality(quality);
                        }
                    }
                    if (610..636).contains(&y) && x >= vw + 136 {
                        e.toggle_contact_shading();
                    }
                    for index in 0..2 {
                        let top = 644 + index as i32 * 34;
                        if (top..top + 26).contains(&y) && x >= vw + 136 {
                            e.begin_edit(Field::Contact(index));
                        }
                    }
                    if (719..741).contains(&y) && x >= vw + 12 {
                        e.show_lighting();
                    }
                    return;
                }
                if e.environment_view {
                    if e.weather_view {
                        for channel in 0..9 {
                            let top = 326 + channel as i32 * 34;
                            if (top..top + 26).contains(&y) && x >= vw + 136 {
                                e.begin_edit(Field::Weather(channel));
                            }
                        }
                        if (630..688).contains(&y) && x >= vw + 12 && x < vw + 234 {
                            let action = (((y - 630) / 28).min(1) * 3 + ((x - vw - 12) / 74).min(2))
                                as usize;
                            if action == 5 {
                                e.show_environment();
                            } else {
                                e.weather_action(action);
                            }
                        }
                        return;
                    }
                    if (682..716).contains(&y) {
                        e.show_weather();
                        return;
                    }
                    if e.fog_view {
                        for channel in 0..6 {
                            let top = 326 + channel as i32 * 34;
                            if (top..top + 26).contains(&y) && x >= vw + 136 {
                                e.begin_edit(Field::Fog(channel));
                            }
                        }
                        if (536..566).contains(&y) {
                            e.show_environment();
                        }
                        return;
                    }
                    if (616..650).contains(&y) {
                        e.show_fog();
                        return;
                    }
                    if (652..678).contains(&y) && x >= vw + 136 {
                        e.begin_edit(Field::Environment(7));
                        return;
                    }
                    for channel in 0..7 {
                        let top = 326 + channel as i32 * 34;
                        if (top..top + 26).contains(&y) && x >= vw + 136 {
                            e.begin_edit(Field::Environment(channel));
                        }
                    }
                    if (584..610).contains(&y) {
                        let preset = match x - vw {
                            12..=83 => Some(gana_core::EnvironmentLighting::default()),
                            90..=161 => Some(gana_core::EnvironmentLighting::sunset()),
                            168..=239 => Some(gana_core::EnvironmentLighting::night()),
                            _ => None,
                        };
                        if let Some(preset) = preset {
                            e.environment_preset(preset);
                        }
                    }
                    if (550..576).contains(&y) && x >= vw + 136 {
                        e.toggle_environment_background();
                    }
                    if (618..644).contains(&y) && x >= vw + 12 {
                        e.show_lighting();
                    }
                    return;
                }
                if (681..707).contains(&y) && x >= vw + 136 {
                    e.show_environment();
                }
                if e.spot_light_index
                    .is_some_and(|i| i < e.scene.spot_lights.len())
                {
                    let channels = if e.spot_cone_page { 8..13 } else { 0..8 };
                    for (row, channel) in channels.enumerate() {
                        let top = 326 + row as i32 * 34;
                        if (top..top + 26).contains(&y) && x >= vw + 136 {
                            e.begin_edit(Field::SpotLight(channel));
                        }
                    }
                    if e.spot_cone_page && (510..536).contains(&y) && x >= vw + 12 {
                        e.aim_spot_at_selection();
                    }
                    if (590..607).contains(&y) && x >= vw + 12 {
                        e.spot_cone_page = !e.spot_cone_page;
                        e.edit = None;
                    }
                    if (609..635).contains(&y) {
                        match x - vw {
                            12..=83 => e.next_spot_light(),
                            90..=161 => execute(hwnd, e, Command::AddSpotLight),
                            168..=239 => e.delete_spot_light(),
                            _ => {}
                        }
                    }
                    return;
                }
                if let Some(i) = e
                    .point_light_index
                    .filter(|&i| i < e.scene.point_lights.len())
                {
                    for channel in 0..8 {
                        let top = 326 + channel as i32 * 34;
                        if (top..top + 26).contains(&y) && x >= vw + 136 {
                            e.begin_edit(Field::PointLight(channel));
                        }
                    }
                    if (609..635).contains(&y) {
                        match x - vw {
                            12..=83 => e.next_point_light(),
                            90..=161 => execute(hwnd, e, Command::AddPointLight),
                            168..=239 => e.delete_point_light(),
                            _ => {}
                        }
                    }
                    let _ = i;
                    return;
                }
                if (647..673).contains(&y) && x >= vw + 136 {
                    if e.scene.spot_lights.is_empty() {
                        e.add_spot_light();
                    } else {
                        e.show_spot_lights();
                    }
                }
                if (611..637).contains(&y) && x >= vw + 136 {
                    if e.scene.point_lights.is_empty() {
                        e.add_point_light();
                    } else {
                        e.show_point_lights();
                    }
                }
                if (506..532).contains(&y) && (vw + 12..=vw + 248).contains(&x) {
                    e.toggle_shadows();
                }
                if (543..569).contains(&y) {
                    let left = x - vw - 136;
                    if (0..110).contains(&left) && left % 37 < 36 {
                        let quality = [
                            gana_core::ShadowQuality::Low,
                            gana_core::ShadowQuality::Medium,
                            gana_core::ShadowQuality::High,
                        ][(left / 37) as usize];
                        e.set_shadow_quality(quality);
                    }
                }
                if (577..603).contains(&y) && x >= vw + 136 {
                    e.begin_edit(Field::Lighting(5));
                }
                for channel in 0..5 {
                    let top = 326 + channel as i32 * 34;
                    if (top..top + 26).contains(&y) && x >= vw + 136 {
                        e.begin_edit(Field::Lighting(channel));
                    }
                }
            } else if e.material_view {
                if (644..670).contains(&y) && x >= vw + 12 {
                    if let Some(object) = e.selected.and_then(|i| e.scene.objects.get(i)) {
                        let color = e.object_material(object).base_color;
                        e.color_picker = Some(crate::editor_chrome::rgb_to_hsv([
                            color[0], color[1], color[2],
                        ]));
                    }
                }
                for channel in 0..9 {
                    let top = 326 + channel as i32 * 34;
                    if (top..top + 26).contains(&y) && x >= vw + 136 {
                        e.begin_edit(Field::Material(channel));
                    }
                }
            } else if (610..636).contains(&y) && x >= vw + 136 {
                e.edit_audio_zone(None);
            } else if (638..748).contains(&y) && x >= vw + 136 && e.selected_zone_index().is_some()
            {
                let row = (y - 638) / 28;
                if row < 4 && (y - 638) % 28 < 26 {
                    e.begin_edit(Field::AudioZone(row as usize));
                }
            } else if (310..336).contains(&y) {
                e.begin_edit(Field::Name);
            }
            for (g, top) in [366, 425, 484].into_iter().enumerate().take(
                if e.material_view || e.lighting_view || e.water_view {
                    0
                } else {
                    3
                },
            ) {
                if (top..top + 26).contains(&y) && x >= vw + 12 {
                    let field_width = (geometry.panel_width - 36) / 3;
                    let local = x - vw - 12;
                    let axis = (local / (field_width + 6)) as usize;
                    if axis < 3 && local % (field_width + 6) < field_width {
                        e.begin_edit(Field::Value(g, axis));
                    }
                }
            }
        }
    } else {
        let p = ((x - geometry.viewport_x) as f32, (y - TOP) as f32);
        if e.start_gizmo(p, geometry.viewport_width as f32, vh as f32) {
            unsafe {
                SetCapture(hwnd);
            }
        } else if !e.pick_point_light(p, geometry.viewport_width as f32, vh as f32) {
            e.pick(p, geometry.viewport_width as f32, vh as f32);
            e.lighting_view = false;
            if e.workspace != crate::editor_chrome::Workspace::Scene {
                open_workspace(e, e.workspace, e.workspace_section);
            }
        }
    }
}
unsafe extern "system" fn wnd_proc(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == 0x02e0 && lp != 0 {
        let bounds = *(lp as *const Rect);
        SetWindowPos(
            hwnd,
            0,
            bounds.left,
            bounds.top,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            0x0014,
        );
        invalidate(hwnd);
        return 0;
    }
    if CUSTOM_FRAME.with(|enabled| enabled.get()) {
        if msg == 0x0083 && wp != 0 && lp != 0 {
            if IsZoomed(hwnd) != 0 {
                let rect = &mut *(lp as *mut Rect);
                let padding = GetSystemMetrics(92);
                let x = GetSystemMetrics(32) + padding;
                let y = GetSystemMetrics(33) + padding;
                rect.left += x;
                rect.right -= x;
                rect.top += y;
                rect.bottom -= y;
            }
            return 0;
        }
        if msg == 0x0084 {
            let (sx, sy) = xy(lp);
            let mut rect = Rect::default();
            GetWindowRect(hwnd, &mut rect);
            let border_x = GetSystemMetrics(32) + GetSystemMetrics(92);
            let border_y = GetSystemMetrics(33) + GetSystemMetrics(92);
            if IsZoomed(hwnd) == 0 {
                let left = sx < rect.left + border_x;
                let right = sx >= rect.right - border_x;
                let top = sy < rect.top + border_y;
                let bottom = sy >= rect.bottom - border_y;
                let hit = match (left, right, top, bottom) {
                    (true, _, true, _) => 13,
                    (_, true, true, _) => 14,
                    (true, _, _, true) => 16,
                    (_, true, _, true) => 17,
                    (true, _, _, _) => 10,
                    (_, true, _, _) => 11,
                    (_, _, true, _) => 12,
                    (_, _, _, true) => 15,
                    _ => 0,
                };
                if hit != 0 {
                    return hit;
                }
            }
            let mut point = Point { x: sx, y: sy };
            ScreenToClient(hwnd, &mut point);
            let mut client = Rect::default();
            GetClientRect(hwnd, &mut client);
            if (0..crate::editor_chrome::TITLE_HEIGHT).contains(&point.y)
                && point.x < client.right - 3 * crate::editor_chrome::BUTTON_WIDTH
            {
                return 2;
            }
            return 1;
        }
    }
    if msg == DESTROY {
        stop_scene_audio();
        AUDIO_PREVIEW.with(|slot| {
            slot.borrow_mut().take();
        });
    }
    if msg == RAW_INPUT {
        WINDOW.with(|cell| {
            if let Ok(mut slot) = cell.try_borrow_mut() {
                if let Some(win) = slot.as_mut() {
                    if let Some([dx, dy]) = win.mouse_look.as_ref().and_then(|m| m.delta(lp)) {
                        let camera = &mut win.editor.camera;
                        camera.yaw -= dx * 0.0025;
                        camera.pitch = (camera.pitch - dy * 0.0025).clamp(-1.5, 1.5);
                        win.editor.update_play_camera();
                        invalidate(hwnd);
                    }
                }
            }
        });
        // Windows must receive foreground raw-input messages for cleanup.
        return DefWindowProcW(hwnd, msg, wp, lp);
    }

    if msg == 0x8001 {
        let is_smoke = WINDOW.with(|cell| {
            cell.try_borrow()
                .ok()
                .and_then(|slot| slot.as_ref().map(|win| win.smoke && win.painted))
                .unwrap_or(false)
        });
        if is_smoke {
            WINDOW.with(|cell| {
                if let Ok(mut slot) = cell.try_borrow_mut() {
                    if let Some(win) = slot.as_mut() {
                        detached::close(win);
                    }
                }
            });
            DestroyWindow(hwnd);
        }
        return 0;
    }
    if msg == 0x0024 && lp != 0 {
        let info = &mut *(lp as *mut MinMaxInfo);
        info.min_track = Point { x: 800, y: 600 };
        return 0;
    }
    if msg == DESTROY {
        PostQuitMessage(0);
        return 0;
    }
    if msg == ERASE {
        return 1;
    }
    if msg == PAINT {
        let mut paint: Paint = std::mem::zeroed();
        BeginPaint(hwnd, &mut paint);
        WINDOW.with(|cell| {
            if let Ok(mut slot) = cell.try_borrow_mut() {
                if let Some(win) = slot.as_mut() {
                    wglMakeCurrent(win.dc, win.rc);
                    let (w, h) = dimensions(hwnd);
                    if win.editor.ui.active && win.editor.play.is_none() {
                        let width = win.editor.dock.geometry_in(w, h).viewport_width;
                        if let Err(error) = win.editor.ui.layout_preview(width.max(1) as f32, win.editor.dock.viewport_height(h) as f32) {
                            win.editor.status = error;
                        }
                    }
                    if let Some(ui) = win.editor.play.as_mut().and_then(|play| play.ui_mut()) {
                        let width = if win.editor.player_mode {
                            w
                        } else {
                            win.editor.dock.geometry_in(w, h).viewport_width
                        };
                        let height = if win.editor.player_mode { h } else { win.editor.dock.viewport_height(h) };
                        if let Err(error) = ui.layout(width.max(1) as f32, height.max(1) as f32) {
                            win.editor.status = error;
                        }
                    }
                    if let Some(preview) = &mut win.editor.character_preview {
                        preview.view.camera = win.editor.camera;
                        if preview.upload_pending {
                            let asset = &preview.view.scene.assets[0];
                            mesh_buffer::update_dynamic(asset.id, &asset.mesh);
                            preview.upload_pending = false;
                        }
                        render::draw(&preview.view, w, h, win.font);
                        if preview.skeleton_visible() {
                            render::draw_character_bones(w, h, win.font, preview.view.camera, preview.bone_lines(), preview.selected_joint());
                        }
                        let (time, duration) = preview.timeline();
                        render::draw_character_controls(w, h, win.font, preview.playing, (time, duration, preview.speed(), preview.looping(), preview.loop_range()), render::CharacterControls { face_picker: preview.face_picker(), take_picker: preview.take_picker(), take: preview.take_info(), notice: preview.file_notice(), event_input: preview.event_input(), editing_take_name: preview.editing_take_name(), events: preview.events(), joint_keys: preview.joint_rotation_keys(), selected_joint_key: preview.selected_joint_key_time(), key_editable: preview.can_edit_selected_joint_key(), interpolation: preview.joint_rotation_interpolation(), selected_event: preview.selected_event(), playback_event: preview.playback_event(), event_log: preview.event_log() }, preview.skeleton_visible());
                        if win.smoke && !win.painted {
                            if let Err(error) = preview.tick(0.1) {
                                win.smoke_error = Some(error);
                            }
                            let asset = &preview.view.scene.assets[0];
                            mesh_buffer::update_dynamic(asset.id, &asset.mesh);
                            render::draw(&preview.view, w, h, win.font);
                            if preview.skeleton_visible() {
                                render::draw_character_bones(w, h, win.font, preview.view.camera, preview.bone_lines(), preview.selected_joint());
                            }
                            let (time, duration) = preview.timeline();
                            render::draw_character_controls(w, h, win.font, preview.playing, (time, duration, preview.speed(), preview.looping(), preview.loop_range()), render::CharacterControls { face_picker: preview.face_picker(), take_picker: preview.take_picker(), take: preview.take_info(), notice: preview.file_notice(), event_input: preview.event_input(), editing_take_name: preview.editing_take_name(), events: preview.events(), joint_keys: preview.joint_rotation_keys(), selected_joint_key: preview.selected_joint_key_time(), key_editable: preview.can_edit_selected_joint_key(), interpolation: preview.joint_rotation_interpolation(), selected_event: preview.selected_event(), playback_event: preview.playback_event(), event_log: preview.event_log() }, preview.skeleton_visible());
                        }
                        SwapBuffers(win.dc);
                        if render::pending_texture_uploads() { SetTimer(hwnd, 5, 16, 0); }
                        else { KillTimer(hwnd, 5); }
                        if win.smoke && !win.painted {
                            win.painted = true;
                            let error = glGetError();
                            println!("Character preview smoke test: OpenGL error {error}, {} buffer draws", mesh_buffer::draw_count());
                            if error != 0 || mesh_buffer::draw_count() == 0 {
                                win.smoke_error = Some("Character preview did not render successfully".into());
                            }
                            PostMessageW(hwnd, 0x8001, 0, 0);
                        }
                        return;
                    }
                    if let Some(preview) = &mut win.editor.world_preview {
                        preview.view.camera = win.editor.camera;
                        render::draw(&preview.view, w, h, win.font);
                        SwapBuffers(win.dc);
                        if render::pending_texture_uploads() {
                            SetTimer(hwnd, 5, 16, 0);
                        } else {
                            KillTimer(hwnd, 5);
                        }
                        if win.smoke && !win.painted {
                            win.painted = true;
                            let error = glGetError();
                            println!("World preview smoke test -- OpenGL error {error}");
                            if error != 0 || preview.view.scene.objects.is_empty() {
                                win.smoke_error = Some("World preview did not render successfully".into());
                            }
                            PostMessageW(hwnd, 0x8001, 0, 0);
                        }
                        return;
                    }
                    render::draw(&win.editor, w, h, win.font);
                    if !win.painted && std::env::args().any(|a| a == "--vegetation-smoke-test") {
                        for _ in 0..64 {
                            if !render::vegetation_pending() { break; }
                            render::draw(&win.editor, w, h, win.font);
                        }
                        let instances = render::vegetation_instances();
                        let pending = render::vegetation_pending();
                        win.editor.scene.vegetation_density = Some(std::sync::Arc::new(
                            gana_core::VegetationDensityMap::new([-100., -100.], 100., 3, 3, vec![0; 9]).unwrap()
                        ));
                        for _ in 0..64 {
                            render::draw(&win.editor, w, h, win.font);
                            if !render::vegetation_pending() { break; }
                        }
                        let erased_instances = render::vegetation_instances();
                        win.editor.scene.vegetation_density = None;
                        for _ in 0..64 {
                            render::draw(&win.editor, w, h, win.font);
                            if !render::vegetation_pending() { break; }
                        }
                        let restored_instances = render::vegetation_instances();
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let width = geometry.viewport_width;
                        let height = win.editor.dock.viewport_height(h);
                        let mut before = vec![0u8; width as usize * height as usize * 4];
                        let mut after = vec![0u8; before.len()];
                        render::disable_vegetation_shadows_for_smoke(false);
                        render::draw(&win.editor, w, h, win.font);
                        let shadow_instances = render::vegetation_shadow_instances();
                        let mut shadowed = vec![0u8; before.len()];
                        let mut unshadowed = vec![0u8; before.len()];
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, shadowed.as_mut_ptr().cast());
                        render::disable_vegetation_shadows_for_smoke(true);
                        render::draw(&win.editor, w, h, win.font);
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, unshadowed.as_mut_ptr().cast());
                        render::disable_vegetation_shadows_for_smoke(false);
                        let shadow_pixels = shadowed.as_chunks::<4>().0.iter().zip(unshadowed.as_chunks::<4>().0).filter(|(a,b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 3)).count();
                        render::disable_vegetation_cutouts_for_smoke(true, true);
                        render::draw(&win.editor, w, h, win.font);
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, before.as_mut_ptr().cast());
                        let depth_cutout_pixels = shadowed.as_chunks::<4>().0.iter().zip(before.as_chunks::<4>().0).filter(|(a,b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 3)).count();
                        render::disable_vegetation_cutouts_for_smoke(true, false);
                        render::disable_vegetation_shadows_for_smoke(true);
                        render::draw(&win.editor, w, h, win.font);
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, before.as_mut_ptr().cast());
                        let scene_cutout_pixels = unshadowed.as_chunks::<4>().0.iter().zip(before.as_chunks::<4>().0).filter(|(a,b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 3)).count();
                        render::disable_vegetation_cutouts_for_smoke(false, false);
                        render::disable_vegetation_shadows_for_smoke(false);
                        render::draw(&win.editor, w, h, win.font);
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, before.as_mut_ptr().cast());
                        let profile = win.editor.scene.vegetation_profile.take();
                        render::draw(&win.editor, w, h, win.font);
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, after.as_mut_ptr().cast());
                        win.editor.scene.vegetation_profile = profile;
                        let changed = before.as_chunks::<4>().0.iter().zip(after.as_chunks::<4>().0).filter(|(a,b)| a != b).count();
                        let error = glGetError();
                        println!("Vegetation smoke test: {instances} instances, {changed} changed pixels, {shadow_instances} shadow instances, {shadow_pixels} shadow pixels, {scene_cutout_pixels} scene cutout pixels, {depth_cutout_pixels} depth cutout pixels, pending {pending}, OpenGL error {error}");
                        if instances == 0 || erased_instances != 0 || restored_instances == 0 || shadow_instances == 0 || shadow_pixels < 10 || scene_cutout_pixels < 10 || depth_cutout_pixels < 10 || changed < 10 || pending || error != 0 {
                            win.smoke_error = Some("Vegetation preview did not render successfully".into());
                        }
                        render::draw(&win.editor, w, h, win.font);
                    }
                    if !win.painted && std::env::args().any(|a| a == "--sky-smoke-test") {
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let height = win.editor.dock.viewport_height(h);
                        match crate::sky::measure(win.editor.camera, geometry.viewport_width, height, win.editor.scene.lighting) {
                            Some([min, median, p95]) if glGetError() == 0 => {
                                println!("Sky shader {}x{} - synchronous min {min:.3} ms, median {median:.3} ms, p95 {p95:.3} ms", geometry.viewport_width, height);
                            }
                            _ => win.smoke_error = Some("Procedural sky shader unavailable or failed".into()),
                        }
                    }
                    if !win.painted && std::env::args().any(|a| a == "--editor-layout-smoke-test") {
                        let e = &mut win.editor;
                        e.dock = dock::Dock::standard();
                        e.replace_scene(Scene::default(), None);
                        e.add_terrain();
                        e.selected = Some(0);
                        e.reveal_selection();
                        let selected = crate::browser::page(e, 0, 0).1 == 0
                            && crate::details::rows(e).iter().any(|r| matches!(r, crate::details::Row::Section(crate::details::Section::Terrain, ..)));
                        execute(hwnd, e, Command::AddCube);
                        let created = e.scene.objects.len() == 2 && e.selected == Some(1)
                            && crate::details::rows(e).iter().any(|r| matches!(r, crate::details::Row::Section(crate::details::Section::Collision, ..)));
                        e.dock.dock_bottom();
                        let g = e.dock.geometry_in(w, h);
                        let persisted = dock::Dock::decode(&e.dock.encode()) == Some(e.dock);
                        let bottom = g.floating.is_some_and(|r| r.y == h - BOTTOM - g.bottom_height);
                        render::draw(e, w, h, win.font);
                        e.dock = dock::Dock::standard();
                        e.selected = None;
                        open_workspace(e, crate::editor_chrome::Workspace::Terrain, 0);
                        let terrain_open = crate::terrain_toolbar::visible(e);
                        render::draw(e, w, h, win.font);
                        open_workspace(e, crate::editor_chrome::Workspace::Scene, 0);
                        let error = glGetError();
                        println!("Editor layout smoke - terrain {selected}, creation {created}, bottom {bottom}, persistence {persisted}, terrain workspace {terrain_open}, GL {error}");
                        if !selected || !created || !bottom || !persisted || !terrain_open || error != 0 {
                            win.smoke_error = Some("Editor layout smoke failed".into());
                        }
                    }
                    if !win.painted && std::env::args().any(|a| a == "--runtime-tone-map-smoke-test") {
                        if let Err(error) = unsafe { crate::tone_map_smoke::run(w, h) } {
                            win.smoke_error = Some(error);
                        }
                    }
                    if !win.painted && std::env::args().any(|a| a == "--reflection-probe-smoke-test") {
                        if let Err(error) = unsafe { crate::reflection_preview::smoke_test(w, h) } {
                            win.smoke_error = Some(error);
                        }
                    }
                    if !win.painted && std::env::args().any(|arg| arg == "--adaptive-resolution-smoke-test") {
                        let enabled = win.editor.adaptive_resolution;
                        let post = win.editor.scene.post_processing;
                        if !enabled {
                            execute(hwnd, &mut win.editor, Command::ToggleAdaptiveResolution);
                        }
                        win.editor.scene.post_processing.render_scale = 0.75;
                        for _ in 0..24 {
                            render::draw(&win.editor, w, h, win.font);
                            glFinish();
                        }
                        let scale = render::adaptive_scale();
                        let measured = crate::gpu_timing::sample().is_some();
                        if win.editor.adaptive_resolution {
                            execute(hwnd, &mut win.editor, Command::ToggleAdaptiveResolution);
                        }
                        render::draw(&win.editor, w, h, win.font);
                        let reset = render::adaptive_scale().is_none();
                        win.editor.adaptive_resolution = enabled;
                        sync_viewport_timing_timer(hwnd, &mut win.editor);
                        win.editor.scene.post_processing = post;
                        let error = glGetError();
                        println!("Adaptive resolution smoke test -- scale {scale:?}, measured {measured}, reset {reset}, OpenGL error {error}");
                        if !scale.is_some_and(|s| (0.5..=0.75).contains(&s)) || !measured || !reset || error != 0 {
                            win.smoke_error = Some("Adaptive resolution preview failed".into());
                        }
                    }
                    if !win.painted && std::env::args().any(|arg| arg == "--invalid-hierarchy-smoke-test") {
                        if let Some(object) = win.editor.scene.objects.first_mut() {
                            let parent = object.parent;
                            object.parent = Some(object.id);
                            render::draw(&win.editor, w, h, win.font);
                            let rejected = render::world_transform_update() == gana_core::WorldTransformUpdate::Invalid;
                            win.editor.scene.objects[0].parent = parent;
                            render::draw(&win.editor, w, h, win.font);
                            let recovered = render::world_transform_update() != gana_core::WorldTransformUpdate::Invalid;
                            let error = glGetError();
                            println!("Invalid hierarchy smoke test -- rejected {rejected}, recovered {recovered}, OpenGL error {error}");
                            if !rejected || !recovered || error != 0 {
                                win.smoke_error = Some("Invalid hierarchy recovery failed".into());
                            }
                        } else {
                            win.smoke_error = Some("Hierarchy smoke test needs an object".into());
                        }
                    }
                    if !win.painted && std::env::args().any(|arg| arg == "--hlod-smoke-test") {
                        let proxies = render::hlod_draw_count();
                        let error = glGetError();
                        println!("HLOD smoke test - {proxies} proxies, OpenGL error {error}");
                        if proxies == 0 || error != 0 {
                            win.smoke_error = Some("HLOD proxy did not render".into());
                        }
                    }
                    if !win.painted && std::env::args().any(|arg| arg == "--terrain-lod-smoke-test") {
                        let tiles = render::terrain_draw_count();
                        let shadows = render::terrain_shadow_draw_count();
                        let error = glGetError();
                        println!("Terrain LOD smoke test - {tiles} tiles, {shadows} shadow tiles, OpenGL error {error}");
                        if tiles == 0 || (win.editor.scene.lighting.shadows && shadows == 0) || error != 0 {
                            win.smoke_error = Some("Terrain tiles did not render".into());
                        }
                    }
                    if !win.painted && std::env::args().any(|arg| arg == "--ui-text-smoke-test") {
                        let mut pixels = vec![0u8; 220 * 50 * 4];
                        glReadPixels(0, h - 50, 220, 50, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                        let bright = pixels.as_chunks::<4>().0.iter().filter(|p| p[0] > 100 && p[1] > 100 && p[2] > 100).count();
                        let error = glGetError();
                        println!("UI text smoke test: {bright} bright pixels, OpenGL error {error}");
                        if bright < 30 || error != 0 {
                            win.smoke_error = Some("UI text did not render".into());
                        }
                    }
                    if !win.painted && std::env::args().any(|arg| arg == "--ui-preview-smoke-test") {
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let mut pixel = [0u8; 4];
                        glReadPixels(geometry.viewport_x + 40, h - TOP - 40, 1, 1,
                            0x1908, 0x1401, pixel.as_mut_ptr().cast());
                        println!("UI preview smoke test: pixel {pixel:?}");
                        if pixel[0] < 220 || pixel[1] > 30 || pixel[2] > 30 {
                            win.smoke_error = Some("UI editor preview did not render".into());
                        }
                    }
                    if !win.painted && std::env::args().any(|arg| arg == "--ui-smoke-test") {
                        let mut pixel = [0u8; 4];
                        glReadPixels(40, h - 40, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast());
                        let error = glGetError();
                        println!("UI render smoke test: pixel {pixel:?}, OpenGL error {error}");
                        if pixel[0] < 220 || pixel[1] > 30 || pixel[2] > 30 || error != 0 {
                            win.smoke_error = Some("Scene UI did not render the expected color".into());
                        }
                    }
                    if !win.painted && std::env::args().any(|arg| arg == "--mip-stream-smoke-test") {
                        let mut frames = 0;
                        let initial_pending = render::pending_texture_uploads();
                        let deadline = Instant::now() + std::time::Duration::from_secs(5);
                        while render::pending_texture_uploads() && Instant::now() < deadline {
                            std::thread::sleep(std::time::Duration::from_millis(1));
                            render::draw(&win.editor, w, h, win.font);
                            frames += 1;
                        }
                        println!("Mip streaming smoke test -- {frames} refinement frames");
                        if !initial_pending || render::pending_texture_uploads() {
                            win.smoke_error = Some("Mip streaming did not converge".into());
                        }
                    }
                    if std::env::args().any(|a| a == "--contact-shading-smoke-test" || a == "--contact-shading-bench") && !win.painted {
                        win.editor.scene = gana_core::Scene::default();
                        win.editor.scene.lighting.shadows = false;
                        win.editor.scene.post_processing.strength = 0.;
                        win.editor.selected = None;
                        for (id, position, scale) in [
                            (1, [0., -0.15, 0.], [12., 0.3, 12.]),
                            (2, [0., 2., 0.], [9., 4., 0.6]),
                            (3, [-4.3, 2., 3.], [0.6, 4., 6.]),
                            (4, [1., 0.7, 2.], [1.4, 1.4, 1.4]),
                        ] {
                            win.editor.scene.objects.push(gana_core::SceneObject {
                                id, parent: None, mesh: None, material: None, name: "Contact test".into(),
                                transform: gana_core::Transform { position, scale, ..Default::default() },
                            });
                        }
                        let position = V3(5., 4., 7.);
                        let direction = (V3(0., 1., 0.) - position).unit();
                        win.editor.camera.position = position;
                        win.editor.camera.yaw = direction.0.atan2(direction.2);
                        win.editor.camera.pitch = direction.1.asin();
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let vw = geometry.viewport_width;
                        let vh = win.editor.dock.viewport_height(h);
                        let mut images = Vec::new();
                        for enabled in [false, true, false] {
                            win.editor.contact_shading = enabled;
                            render::draw(&win.editor, w, h, win.font);
                            let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                            glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                            images.push(pixels);
                        }
                        let difference = |a: &[u8], b: &[u8]| {
                            a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter())
                                .filter(|(x,y)| x[..3].iter().zip(&y[..3]).any(|(u,v)| u.abs_diff(*v) > 3))
                                .count()
                        };
                        let changed = difference(&images[0], &images[1]);
                        let restored = difference(&images[0], &images[2]);
                        println!("Contact shading smoke test -- {changed} changed pixels, {restored} after disable");
                        if changed < 100 || restored != 0 {
                            win.smoke_error = Some(format!("Contact shading comparison failed: {changed} changed, {restored} restored"));
                        }
                        let settings = win.editor.contact_settings;
                        let mut tuned = Vec::new();
                        win.editor.contact_shading = true;
                        for values in [[0.65, 0.0], [1.5, 2.0]] {
                            win.editor.contact_settings = values;
                            render::draw(&win.editor, w, h, win.font);
                            let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                            glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                            tuned.push(pixels);
                        }
                        win.editor.contact_settings = settings;
                        let zero = difference(&images[0], &tuned[0]);
                        let adjusted = difference(&images[1], &tuned[1]);
                        println!("Contact controls smoke - {zero} zero-strength differences, {adjusted} adjusted differences");
                        if zero != 0 || adjusted < 100 {
                            win.smoke_error = Some("Contact shading controls did not affect rendering as expected".into());
                        }
                        // Check the depth target with bloom disabled and FXAA enabled.
                        win.editor.scene.post_processing.bloom = false;
                        win.editor.scene.post_processing.antialiasing = gana_core::Antialiasing::FxaaLow;
                        let mut aa_images = Vec::new();
                        for enabled in [false, true] {
                            win.editor.contact_shading = enabled;
                            render::draw(&win.editor, w, h, win.font);
                            let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                            glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                            aa_images.push(pixels);
                        }
                        let aa_changed = difference(&aa_images[0], &aa_images[1]);
                        println!("Contact shading FXAA smoke test -- {aa_changed} changed pixels");
                        if aa_changed < 100 {
                            win.smoke_error = Some("Contact shading with FXAA did not change the image".into());
                        }
                        // Contact shading also requests a depth target when all other effects are off.
                        win.editor.scene.post_processing.antialiasing = gana_core::Antialiasing::Off;
                        render::draw(&win.editor, w, h, win.font);
                        win.editor.contact_shading = false;
                        if std::env::args().any(|a| a == "--contact-shading-bench") {
                            for fxaa in [false, true] {
                                win.editor.scene.post_processing.antialiasing = if fxaa {
                                    gana_core::Antialiasing::FxaaLow
                                } else {
                                    gana_core::Antialiasing::Off
                                };
                                let mut samples = [Vec::new(), Vec::new()];
                                for round in 0..2 {
                                    for step in 0..2 {
                                        let index = if round == 0 { step } else { 1 - step };
                                        win.editor.contact_shading = index == 1;
                                        for _ in 0..3 {
                                            render::draw(&win.editor, w, h, win.font);
                                            glFinish();
                                        }
                                        for _ in 0..12 {
                                            let start = std::time::Instant::now();
                                            render::draw(&win.editor, w, h, win.font);
                                            glFinish();
                                            samples[index].push(start.elapsed());
                                        }
                                    }
                                }
                                for (index, samples) in samples.iter().enumerate() {
                                    if let Some(stats) = crate::viewport_profile::Distribution::from_durations(samples) {
                                        println!("Contact shading benchmark -- FXAA {fxaa}, enabled {} synchronized p50 {:.3} p95 {:.3} ms, {} samples",
                                            index == 1, stats.median_ms, stats.p95_ms, stats.samples);
                                    }
                                }
                            }
                            win.editor.contact_shading = false;
                        }
                    }
                    if std::env::args().any(|a| a == "--occlusion-smoke-test" || a == "--occlusion-bench") && !win.painted {
                        let bench = std::env::args().any(|a| a == "--occlusion-bench");
                        if let Err(error) = crate::occlusion::verify(&mut win.editor, w, h, win.font, bench) {
                            win.smoke_error = Some(error);
                        }
                    }
                    if std::env::args().any(|a| a == "--viewport-profile" || a == "--terrain-profile") && !win.painted {
                        let result = if std::env::args().any(|a| a == "--terrain-profile") {
                            crate::viewport_profile::run_terrain(&mut win.editor, w, h, win.font)
                        } else {
                            crate::viewport_profile::run(&mut win.editor, w, h, win.font)
                        };
                        if let Err(error) = result {
                            win.smoke_error = Some(error);
                        }
                    }
                    if win.instance_bench && !win.shadow_buffer_bench && !win.cascade_bench && !win.local_light_bench && !win.uniform_bench && !win.painted {
                        let mut samples = [Vec::new(), Vec::new()];
                        for round in 0..2 {
                            for step in 0..2 {
                                let index = if round == 0 { step } else { 1 - step };
                                instancing::force_off(index == 1);
                                for _ in 0..3 {
                                    render::draw(&win.editor, w, h, win.font);
                                    glFinish();
                                }
                                for _ in 0..8 {
                                    let start = Instant::now();
                                    render::draw(&win.editor, w, h, win.font);
                                    glFinish();
                                    samples[index].push(start.elapsed());
                                }
                            }
                        }
                        for (index, samples) in samples.iter().enumerate() {
                            let stats = crate::viewport_profile::Distribution::from_durations(samples).unwrap();
                            println!("Instancing benchmark -- {} p50 {:.3} ms, p95 {:.3} ms, {} samples",
                                if index == 1 { "individual" } else { "instanced" },
                                stats.median_ms, stats.p95_ms, stats.samples);
                        }
                        let stats = samples.each_ref().map(|samples|
                            crate::viewport_profile::Distribution::from_durations(samples).unwrap());
                        let scene = if std::env::args().any(|a| a == "--instancing-cube-bench") {
                            "cube_grid_v1"
                        } else {
                            "mesh_grid_v1"
                        };
                        let device = crate::viewport_profile::device_id();
                        println!(
                            r#"GANA_BENCH {{"workload":{{"scene":"{scene}","width":{w},"height":{h},"device":"{device}","shadows":false}},"metrics":{{"instanced_p50":{{"value":{:.6},"unit":"ms","direction":"lower"}},"instanced_p95":{{"value":{:.6},"unit":"ms","direction":"lower"}},"individual_p50":{{"value":{:.6},"unit":"ms","direction":"lower"}},"individual_p95":{{"value":{:.6},"unit":"ms","direction":"lower"}}}}}}"#,
                            stats[0].median_ms, stats[0].p95_ms, stats[1].median_ms, stats[1].p95_ms
                        );
                        instancing::force_off(false);
                        if instancing::draw_count() == 0 {
                            win.smoke_error = Some("Benchmark could not draw instances".into());
                        }
                    }
                    if win.local_light_bench && !win.painted {
                        let original = win.editor.scene.point_lights.clone();
                        for count in [0, 1, 4] {
                            win.editor.scene.point_lights = (0..count).map(|i| gana_core::PointLight {
                                position: [if i % 2 == 0 { -8. } else { 8. }, 4., if i < 2 { -8. } else { 8. }],
                                color: [1., 0.7, 0.4], intensity: 30., radius: 14.,
                            }).collect();
                            render::draw(&win.editor, w, h, win.font);
                            glFinish();
                            let mut samples = Vec::new();
                            for _ in 0..15 {
                                glFinish();
                                let start = Instant::now();
                                render::draw(&win.editor, w, h, win.font);
                                glFinish();
                                samples.push(start.elapsed());
                            }
                            samples.sort_unstable();
                            println!("Local light benchmark -- {count} lights, median {:.3} ms, max {:.3} ms",
                                samples[7].as_secs_f64() * 1000., samples[14].as_secs_f64() * 1000.);
                        }
                        win.editor.scene.point_lights = original;
                    }
                    if win.uniform_bench && !win.painted {
                        instancing::force_off(true);
                        for forced in [false, true] {
                            normal_preview::force_uniform_upload(forced);
                            render::draw(&win.editor, w, h, win.font);
                            glFinish();
                            let mut samples = Vec::new();
                            for _ in 0..15 {
                                glFinish();
                                let start = Instant::now();
                                render::draw(&win.editor, w, h, win.font);
                                glFinish();
                                samples.push(start.elapsed());
                            }
                            samples.sort_unstable();
                            println!("Uniform benchmark -- {} median {:.3} ms, max {:.3} ms",
                                if forced { "forced uploads" } else { "cached" },
                                samples[7].as_secs_f64() * 1000., samples[14].as_secs_f64() * 1000.);
                        }
                        normal_preview::force_uniform_upload(false);
                        instancing::force_off(false);
                    }
                    if win.cascade_bench && !win.painted {
                        let original = win.editor.camera;
                        for moving in [false, true] {
                            render::draw(&win.editor, w, h, win.font);
                            glFinish();
                            let before = shadows::stats();
                            let mut samples = Vec::new();
                            for i in 0..15 {
                                if moving {
                                    win.editor.camera.position.0 = original.position.0 + (i + 1) as f32 * 2.;
                                }
                                glFinish();
                                let start = Instant::now();
                                render::draw(&win.editor, w, h, win.font);
                                glFinish();
                                samples.push(start.elapsed());
                            }
                            let after = shadows::stats();
                            samples.sort_unstable();
                            println!("Cascade frame benchmark -- {} median {:.3} ms, max {:.3} ms, cache hits {}, fits {}, rebuilds {}",
                                if moving { "moving" } else { "stationary" },
                                samples[7].as_secs_f64() * 1000., samples[14].as_secs_f64() * 1000.,
                                after.input_hits - before.input_hits, after.fits - before.fits, after.rebuilds - before.rebuilds);
                            if (!moving && (after.input_hits - before.input_hits != 15 || after.rebuilds != before.rebuilds))
                                || (moving && after.rebuilds <= before.rebuilds) {
                                win.smoke_error = Some("Cascade cache did not behave as expected".into());
                            }
                        }
                        win.editor.camera = original;
                    }
                    if win.shadow_buffer_bench && !win.painted {
                        let transforms = win.editor.scene.world_transforms().unwrap_or_default();
                        let mut used_batch = false;
                        for immediate in [false, true] {
                            mesh_buffer::force_immediate(immediate);
                            instancing::force_off(immediate);
                            let mut samples = Vec::new();
                            for iteration in 0..16 {
                                shadows::invalidate();
                                glFinish();
                                let start = Instant::now();
                                shadows::update(&win.editor.scene, &transforms, &[], win.editor.camera, 1.6, render::visibility_key(&win.editor), |clip| render::shadow_geometry(&win.editor, &transforms, clip));
                                glFinish();
                                if iteration > 0 { samples.push(start.elapsed()); }
                            }
                            if !immediate {
                                used_batch = instancing::shadow_draw_count() > 0;
                            }
                            samples.sort_unstable();
                            println!("Shadow rebuild benchmark -- {} median {:.3} ms, max {:.3} ms",
                                if immediate { "immediate" } else { "instanced" },
                                samples[7].as_secs_f64() * 1000., samples[14].as_secs_f64() * 1000.);
                        }
                        mesh_buffer::force_immediate(false);
                        instancing::force_off(false);
                        shadows::invalidate();
                        if !used_batch {
                            win.smoke_error = Some("Shadow benchmark did not create a batch".into());
                        }
                    }
                    if win.buffer_bench && !win.painted {
                        instancing::force_off(true);
                        for immediate in [false, true] {
                            mesh_buffer::force_immediate(immediate);
                            render::draw(&win.editor, w, h, win.font);
                            glFinish();
                            let mut samples = Vec::new();
                            for _ in 0..15 {
                                glFinish();
                                let start = Instant::now();
                                render::draw(&win.editor, w, h, win.font);
                                glFinish();
                                samples.push(start.elapsed());
                            }
                            samples.sort_unstable();
                            println!("Mesh benchmark -- {} median {:.3} ms, max {:.3} ms",
                                if immediate { "immediate" } else { "indexed" },
                                samples[7].as_secs_f64() * 1000., samples[14].as_secs_f64() * 1000.);
                        }
                        mesh_buffer::force_immediate(false);
                        instancing::force_off(false);
                        if mesh_buffer::draw_count() == 0 {
                            win.smoke_error = Some("Benchmark could not draw indexed buffers".into());
                        }
                    }
                    if win.shadow_bench && !win.painted {
                        for quality in [gana_core::ShadowQuality::Low, gana_core::ShadowQuality::Medium, gana_core::ShadowQuality::High] {
                        win.editor.scene.lighting.shadow_quality = quality;
                        render::draw(&win.editor, w, h, win.font);
                        for moving in [false, true] {
                            let mut samples = Vec::new();
                            for frame in 0..30 {
                                if moving {
                                    win.editor.scene.objects[0].transform.position[1] =
                                        0.5 + (frame % 2) as f32 * 0.1;
                                }
                                glFinish();
                                let start = Instant::now();
                                render::draw(&win.editor, w, h, win.font);
                                glFinish();
                                samples.push(start.elapsed());
                            }
                            samples.sort_unstable();
                            println!(
                                "Shadow benchmark -- {quality:?} {} 100 cubes, median {:.3} ms, max {:.3} ms",
                                if moving { "rebuild" } else { "cached" },
                                samples[15].as_secs_f64() * 1000.,
                                samples[29].as_secs_f64() * 1000.
                            );
                        }
                        }
                    }
                    if win.cascade_smoke && !win.painted {
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let vw = geometry.viewport_width;
                        let vh = win.editor.dock.viewport_height(h);
                        let mut shaded = Vec::new();
                        for z in [4., 25., 70.] {
                            let point = V3(-3., 0.01, z);
                            if let Some((x, y)) = win.editor.camera.project(point, vw as f32, vh as f32) {
                                let mut pixel = [0u8; 4];
                                glReadPixels(geometry.viewport_x + x as i32, BOTTOM + vh - y as i32 - 1, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast());
                                shaded.push((x as i32, y as i32, pixel));
                            }
                        }
                        let count = shadows::binding(win.editor.camera).map_or(0, |b| b.count);
                        win.editor.scene.lighting.shadows = false;
                        render::draw(&win.editor, w, h, win.font);
                        for (i, (x, y, pixel)) in shaded.iter().enumerate() {
                            let mut unshaded = [0u8; 4];
                            glReadPixels(geometry.viewport_x + x, BOTTOM + vh - y - 1, 1, 1, 0x1908, 0x1401, unshaded.as_mut_ptr().cast());
                            println!("Cascade {i} -- {pixel:?} vs {unshaded:?}");
                            if pixel[..3].iter().map(|&v| v as u32).sum::<u32>() >= unshaded[..3].iter().map(|&v| v as u32).sum::<u32>() {
                                win.smoke_error = Some(format!("Cascade {i} shadow not visible"));
                            }
                        }
                        if count != 3 || shaded.len() != 3 {
                            win.smoke_error = Some("Three cascades were not available".into());
                        }
                        win.editor.scene.lighting.shadows = true;
                    }
                    if win.shadow_smoke && !win.painted {
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let vw = geometry.viewport_width;
                        let vh = win.editor.dock.viewport_height(h);
                        if let Some((x, y)) =
                            win.editor
                                .camera
                                .project(V3(-1.15, 0., 0.2), vw as f32, vh as f32)
                        {
                            let mut shaded = [0u8; 4];
                            let mut unshaded = [0u8; 4];
                            let py = BOTTOM + vh - y as i32 - 1;
                            glReadPixels(
                                geometry.viewport_x + x as i32,
                                py,
                                1,
                                1,
                                0x1908,
                                0x1401,
                                shaded.as_mut_ptr().cast(),
                            );
                            win.editor.scene.lighting.shadows = false;
                            render::draw(&win.editor, w, h, win.font);
                            glReadPixels(
                                geometry.viewport_x + x as i32,
                                py,
                                1,
                                1,
                                0x1908,
                                0x1401,
                                unshaded.as_mut_ptr().cast(),
                            );
                            win.editor.scene.lighting.shadows = true;
                            if shaded[..3].iter().map(|&v| v as u32).sum::<u32>()
                                >= unshaded[..3].iter().map(|&v| v as u32).sum::<u32>()
                            {
                                win.smoke_error = Some(format!(
                                    "Ground shadow not visible: {shaded:?} vs {unshaded:?}"
                                ));
                            }
                            for quality in [
                                gana_core::ShadowQuality::Low,
                                gana_core::ShadowQuality::High,
                            ] {
                                win.editor.scene.lighting.shadow_quality = quality;
                                render::draw(&win.editor, w, h, win.font);
                                let mut pixel = [0u8; 4];
                                glReadPixels(
                                    geometry.viewport_x + x as i32,
                                    py,
                                    1,
                                    1,
                                    0x1908,
                                    0x1401,
                                    pixel.as_mut_ptr().cast(),
                                );
                                if pixel[..3] == unshaded[..3] {
                                    win.smoke_error =
                                        Some(format!("Shadow quality {quality:?} did not render"));
                                }
                            }
                            win.editor.scene.lighting.shadow_quality =
                                gana_core::ShadowQuality::Medium;
                        } else {
                            win.smoke_error =
                                Some("Could not project the shadow test point".into());
                        }
                    }
                    if win.metallic_roughness_smoke && !win.painted {
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let width = geometry.viewport_width;
                        let height = win.editor.dock.viewport_height(h);
                        let mut mapped = vec![0u8; width as usize * height as usize * 4];
                        let mut plain = vec![0u8; mapped.len()];
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, mapped.as_mut_ptr().cast());
                        let original = win.editor.scene.clone();
                        let result = (|| -> Result<(), String> {
                            let mesh_id = win.editor.selected_source().map(|s| s.mesh)
                                .or_else(|| win.editor.selected.and_then(|i| win.editor.scene.objects.get(i)?.mesh))
                                .ok_or("Missing smoke test mesh")?;
                            let index = win.editor.scene.assets.iter().position(|a| a.id == mesh_id).ok_or("Missing mesh asset")?;
                            let asset = &win.editor.scene.assets[index];
                            let mesh = (*asset.mesh).clone().with_metallic_roughness_textures(vec![None; asset.mesh.materials().len()])?;
                            let plain_asset = gana_core::MeshAsset::new(asset.name.clone(), mesh)?;
                            let plain_id = plain_asset.id;
                            win.editor.scene.assets[index] = plain_asset;
                            for object in &mut win.editor.scene.objects {
                                if object.mesh == Some(mesh_id) { object.mesh = Some(plain_id); }
                            }
                            render::draw(&win.editor, w, h, win.font);
                            glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, plain.as_mut_ptr().cast());
                            Ok(())
                        })();
                        win.editor.scene = original;
                        if let Err(error) = result {
                            win.smoke_error = Some(error);
                        } else if mapped.as_chunks::<4>().0.iter().zip(plain.as_chunks::<4>().0.iter()).filter(|(a,b)| a[..3] != b[..3]).count() < 100 {
                            win.smoke_error = Some("Metallic-roughness map did not change the rendered image".into());
                        }
                    }
                    if win.graph_smoke && !win.painted {
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let width = geometry.viewport_width;
                        let height = win.editor.dock.viewport_height(h);
                        let mut canvas = vec![0u8; width as usize * height as usize * 4];
                        let mut scene = vec![0u8; canvas.len()];
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, canvas.as_mut_ptr().cast());
                        win.editor.graph.active = false;
                        render::draw(&win.editor, w, h, win.font);
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, scene.as_mut_ptr().cast());
                        win.editor.graph.active = true;
                        let different = canvas.as_chunks::<4>().0.iter().zip(scene.as_chunks::<4>().0)
                            .filter(|(a,b)| a != b).count();
                        println!("Graph canvas smoke test: {different} differing pixels");
                        if different < 100 || win.editor.graph.graph.compile().is_err() {
                            win.smoke_error = Some("Graph canvas did not render or compile".into());
                        }
                        render::draw(&win.editor, w, h, win.font);
                    }
                    if win.play_smoke && !win.painted {
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let width = geometry.viewport_width;
                        let height = win.editor.dock.viewport_height(h);
                        let mut first = vec![0u8; width as usize * height as usize * 4];
                        let mut third = vec![0u8; first.len()];
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, first.as_mut_ptr().cast());
                        win.editor.toggle_play_camera();
                        render::draw(&win.editor, w, h, win.font);
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, third.as_mut_ptr().cast());
                        let different = first.as_chunks::<4>().0.iter().zip(third.as_chunks::<4>().0)
                            .filter(|(a,b)| a != b).count();
                        println!("Play camera smoke test: {different} differing pixels");
                        if win.editor.play.is_none() || different < 100 {
                            win.smoke_error = Some("Play camera did not render a distinct view".into());
                        }
                        stop_scene_audio();
            win.editor.stop_play();
                    }
                    if win.terrain_smoke && !win.painted {
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let width = geometry.viewport_width;
                        let height = win.editor.dock.viewport_height(h);
                        win.editor.selected = None;
                        render::draw(&win.editor, w, h, win.font);
                        let mut before = vec![0u8; width as usize * height as usize * 4];
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, before.as_mut_ptr().cast());
                        win.editor.selected = Some(win.editor.scene.objects.len() - 1);
                        win.editor.start_terrain_sculpt(gana_core::BrushMode::Raise);
                        let p = win.editor.camera.project(crate::math::V3(3., 0., 3.), width as f32, height as f32);
                        let changed = p.is_some_and(|p| win.editor.sculpt_terrain(p, width as f32, height as f32, true));
                        win.editor.terrain_brush = None;
                        win.editor.selected = None;
                        render::draw(&win.editor, w, h, win.font);
                        let mut after = vec![0u8; before.len()];
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, after.as_mut_ptr().cast());
                        let different = before.as_chunks::<4>().0.iter().zip(after.as_chunks::<4>().0).filter(|(a,b)| a != b).count();
                        println!("Terrain smoke test -- sculpted {changed}, {different} differing pixels");
                        if !changed || different < 100 {
                            win.smoke_error = Some("Terrain sculpt did not change the rendered viewport".into());
                        }
                        win.editor.selected = Some(win.editor.scene.objects.len() - 1);
                        win.editor.start_terrain_paint(1);
                        if let Some(brush) = &mut win.editor.terrain_brush { brush.radius = 8.; }
                        let painted = p.is_some_and(|p| win.editor.sculpt_terrain(p, width as f32, height as f32, true));
                        win.editor.terrain_brush = None;
                        win.editor.terrain_paint = None;
                        win.editor.selected = None;
                        render::draw(&win.editor, w, h, win.font);
                        let mut colors = vec![0u8; before.len()];
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, colors.as_mut_ptr().cast());
                        let colored = after.as_chunks::<4>().0.iter().zip(colors.as_chunks::<4>().0).filter(|(a,b)| a != b).count();
                        println!("Terrain paint smoke test -- painted {painted}, {colored} differing pixels");
                        if !painted || colored < 100 {
                            win.smoke_error = Some("Terrain paint did not change the rendered viewport".into());
                        }
                        win.editor.selected = Some(win.editor.scene.objects.len() - 1);
                        win.editor.start_terrain_paint(1);
                        let image = gana_core::Texture::new(2, 2, vec![255, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255, 255, 255, 0, 0, 255]);
                        let imported = if let Ok(image) = image {
                            win.editor.set_terrain_layer_texture(Some(image));
                            win.editor.status == "Terrain layer image updated"
                        } else { false };
                        win.editor.terrain_brush = None;
                        win.editor.terrain_paint = None;
                        win.editor.selected = None;
                        render::draw(&win.editor, w, h, win.font);
                        let mut textured = vec![0u8; before.len()];
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, textured.as_mut_ptr().cast());
                        let changed = colors.as_chunks::<4>().0.iter().zip(textured.as_chunks::<4>().0).filter(|(a,b)| a != b).count();
                        println!("Terrain layer image smoke test -- imported {imported}, {changed} differing pixels");
                        if !imported || changed < 100 {
                            win.smoke_error = Some("Terrain layer image did not change the rendered viewport".into());
                        }
                    }
                    if win.spot_smoke && !win.painted {
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let width = geometry.viewport_width;
                        let height = win.editor.dock.viewport_height(h);
                        let mut images = Vec::new();
                        for direction in [[-0.5, -0.6, -0.8], [0.5, 0.6, 0.8]] {
                            win.editor.scene.spot_lights[0].direction = direction;
                            render::draw(&win.editor, w, h, win.font);
                            let mut pixels = vec![0u8; width as usize * height as usize * 4];
                            glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                            images.push(pixels);
                        }
                        let red_response: i64 = images[0].as_chunks::<4>().0.iter()
                            .zip(images[1].as_chunks::<4>().0.iter())
                            .map(|(a,b)| (i64::from(a[0]) - i64::from(a[2])) - (i64::from(b[0]) - i64::from(b[2]))).sum();
                        println!("Spot light smoke test -- aimed red response {red_response}");
                        if red_response < 1000 {
                            win.smoke_error = Some("Spot light cone or color did not render correctly".into());
                        }
                    }
                    if win.point_smoke && !win.painted {
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let width = geometry.viewport_width;
                        let height = win.editor.dock.viewport_height(h);
                        let mut images = Vec::new();
                        for step in 0..3 {
                            match step {
                                0 => {}
                                1 => win.editor.scene.point_lights[0].position = [200., 300., 300.],
                                _ => win.editor.scene.point_lights.clear(),
                            }
                            render::draw(&win.editor, w, h, win.font);
                            let mut pixels = vec![0u8; width as usize * height as usize * 4];
                            glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                            images.push(pixels);
                        }
                        win.editor.scene.point_lights.push(gana_core::PointLight::default());
                        win.editor.lighting_view = true;
                        win.editor.point_light_index = Some(0);
                        render::draw(&win.editor, w, h, win.font);
                        let mut marker = vec![0u8; width as usize * height as usize * 4];
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, marker.as_mut_ptr().cast());
                        win.editor.lighting_view = false;
                        win.editor.point_light_index = None;
                        win.editor.scene.point_lights.clear();
                        let marker_pixels = marker.as_chunks::<4>().0.iter().zip(images[2].as_chunks::<4>().0.iter())
                            .filter(|(a,b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 4)).count();
                        if marker_pixels < 10 {
                            win.smoke_error = Some("Point light range marker was not visible".into());
                        }
                        let red: i64 = images[0].as_chunks::<4>().0.iter().map(|p| i64::from(p[0]) - i64::from(p[2])).sum();
                        let outside_diff = images[1].as_chunks::<4>().0.iter().zip(images[2].as_chunks::<4>().0.iter())
                            .filter(|(a,b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 4)).count();
                        println!("Point light smoke test -- red response {red}, outside differences {outside_diff}");
                        if red < 1000 || outside_diff > 10 {
                            win.smoke_error = Some("Point light color or radius did not render correctly".into());
                        }
                    }
                    if win.environment_smoke && !win.painted {
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let width = geometry.viewport_width;
                        let height = win.editor.dock.viewport_height(h);
                        let mut samples = Vec::new();
                        for position in [V3(4., 4., 6.), V3(-6., 4., 4.)] {
                            win.editor.camera.position = position;
                            let d = (V3(0., 1., 0.) - position).unit();
                            win.editor.camera.yaw = d.0.atan2(d.2);
                            win.editor.camera.pitch = d.1.asin();
                            render::draw(&win.editor, w, h, win.font);
                            let (x, y) = win.editor.camera.project(V3(0., 1., 0.), width as f32, height as f32).unwrap();
                            let mut pixel = [0u8; 4];
                            glReadPixels(geometry.viewport_x + x as i32, BOTTOM + height - y as i32 - 1, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast());
                            samples.push(pixel);
                        }
                        let delta = (0..3).map(|c| samples[0][c].abs_diff(samples[1][c])).max().unwrap();
                        println!("Environment smoke test -- {samples:?}, maximum difference {delta}");
                        if delta > 4 || samples[0][0] == 0 {
                            win.smoke_error = Some("Ambient lighting changed with camera orientation".into());
                        }
                    }
                    if win.pbr_smoke && !win.painted {
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let width = geometry.viewport_width;
                        let height = win.editor.dock.viewport_height(h);
                        let mut images = Vec::new();
                        for (roughness, metallic) in [(0.12, 0.), (0.9, 0.), (0.12, 1.)] {
                            let material = win.editor.scene.objects[0].material.as_mut().unwrap();
                            material.roughness = roughness;
                            material.metallic = metallic;
                            render::draw(&win.editor, w, h, win.font);
                            let mut pixels = vec![0u8; width as usize * height as usize * 4];
                            glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                            images.push(pixels);
                        }
                        for other in &images[1..] {
                            let different = images[0].as_chunks::<4>().0.iter().zip(other.as_chunks::<4>().0.iter())
                                .filter(|(a,b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 8)).count();
                            println!("PBR smoke test -- {different} differing pixels");
                            if different < 100 {
                                win.smoke_error = Some("PBR material changes were not visible".into());
                            }
                        }
                        let mut brightness = Vec::new();
                        for exposure in [-2., 0., 2.] {
                            win.editor.scene.lighting.exposure = exposure;
                            render::draw(&win.editor, w, h, win.font);
                            let mut pixels = vec![0u8; width as usize * height as usize * 4];
                            glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                            let sum: u64 = pixels.as_chunks::<4>().0.iter().map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])).sum();
                            brightness.push(sum);
                        }
                        if !brightness.windows(2).all(|pair| pair[0] < pair[1]) {
                            win.smoke_error = Some(format!("Exposure did not increase brightness: {brightness:?}"));
                        }
                        win.editor.scene.lighting.exposure = 0.;
                        let lighting = win.editor.scene.lighting;
                        let original = win.editor.scene.objects[0].material.unwrap();
                        win.editor.scene.lighting.intensity = 0.;
                        win.editor.scene.lighting.ambient = 0.;
                        let mut samples = Vec::new();
                        for emission in [[0.; 3], [0.1, 0.5, 0.9]] {
                            win.editor.scene.objects[0].material.as_mut().unwrap().emissive = emission;
                            render::draw(&win.editor, w, h, win.font);
                            let mut pixels = vec![0u8; width as usize * height as usize * 4];
                            glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                            samples.push(pixels);
                        }
                        let changed = samples[0].as_chunks::<4>().0.iter().zip(samples[1].as_chunks::<4>().0.iter())
                            .filter(|(a,b)| b[2] > a[2].saturating_add(20)).count();
                        println!("Emission smoke test -- {changed} brighter blue pixels without lighting");
                        if changed < 100 {
                            win.smoke_error = Some("Emission was not visible without lighting".into());
                        }
                        let original_mesh = win.editor.scene.objects[0].mesh.unwrap();
                        let source = win.editor.scene.asset(original_mesh).unwrap().mesh.clone();
                        let uv = source.vertices().iter().map(|p| [p[0] + 0.5, p[1] + 0.5]).collect();
                        let count = source.materials().len();
                        let maps = (*source).clone().with_textures(
                            uv,
                            vec![
                                gana_core::Texture::new(1, 1, vec![255, 0, 0, 255]).unwrap(),
                                gana_core::Texture::new(1, 1, vec![0, 0, 0, 255]).unwrap(),
                            ],
                            vec![None; count],
                        ).unwrap();
                        let unbound = win.editor.scene.add_asset(gana_core::MeshAsset::new("Smoke surface".into(), maps.clone()).unwrap()).unwrap();
                        let bound = maps.with_surface_textures(vec![gana_core::SurfaceTextures {
                            emissive: Some(0),
                            occlusion: Some(gana_core::OcclusionTexture { texture: 1, strength: 1. }),
                        }; count]).unwrap();
                        let bound = win.editor.scene.add_asset(gana_core::MeshAsset::new("Smoke maps".into(), bound).unwrap()).unwrap();
                        win.editor.scene.objects[0].material.as_mut().unwrap().emissive = [1.; 3];
                        let mut pixels = Vec::new();
                        for mesh in [unbound, bound] {
                            win.editor.scene.objects[0].mesh = Some(mesh);
                            render::draw(&win.editor, w, h, win.font);
                            let mut image = vec![0u8; width as usize * height as usize * 4];
                            glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, image.as_mut_ptr().cast());
                            pixels.push(image);
                        }
                        let red = pixels[0].as_chunks::<4>().0.iter().zip(pixels[1].as_chunks::<4>().0.iter())
                            .filter(|(a,b)| a[1] > b[1].saturating_add(20) && b[0] > b[1].saturating_add(20)).count();
                        win.editor.scene.lighting.ambient = 1.;
                        win.editor.scene.objects[0].material.as_mut().unwrap().emissive = [0.; 3];
                        let mut ambient = Vec::new();
                        for mesh in [unbound, bound] {
                            win.editor.scene.objects[0].mesh = Some(mesh);
                            render::draw(&win.editor, w, h, win.font);
                            let mut image = vec![0u8; width as usize * height as usize * 4];
                            glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, image.as_mut_ptr().cast());
                            ambient.push(image);
                        }
                        let shaded = ambient[0].as_chunks::<4>().0.iter().zip(ambient[1].as_chunks::<4>().0.iter())
                            .filter(|(a,b)| a[0] > b[0].saturating_add(20)).count();
                        println!("Surface map smoke test -- {red} red emission pixels, {shaded} occluded pixels");
                        if red < 100 || shaded < 100 {
                            win.smoke_error = Some("Surface maps were not visible".into());
                        }
                        win.editor.scene.objects[0].mesh = Some(original_mesh);
                        win.editor.scene.lighting.ambient = 1.;
                        win.editor.scene.lighting.intensity = 0.;
                        win.editor.scene.lighting.exposure = 0.;
                        win.editor.scene.objects[0].material = Some(gana_core::Material {
                            metallic: 1., roughness: 0.15, ..Default::default()
                        });
                        let mut environments = Vec::new();
                        for (color, reflection) in [([1., 0., 0.], 1.), ([0., 0., 1.], 1.), ([0., 0., 1.], 0.)] {
                            win.editor.scene.lighting.environment = gana_core::EnvironmentLighting {
                                sky: color, ground: color, reflection, background: false,
                            };
                            render::draw(&win.editor, w, h, win.font);
                            let mut image = vec![0u8; width as usize * height as usize * 4];
                            glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, image.as_mut_ptr().cast());
                            environments.push(image);
                        }
                        let colored = environments[0].as_chunks::<4>().0.iter().zip(environments[1].as_chunks::<4>().0.iter())
                            .filter(|(a,b)| a[0] > b[0].saturating_add(15) && b[2] > a[2].saturating_add(15)).count();
                        let reflected = environments[1].as_chunks::<4>().0.iter().zip(environments[2].as_chunks::<4>().0.iter())
                            .filter(|(a,b)| a[2] > b[2].saturating_add(15)).count();
                        println!("Environment smoke test -- {colored} colored pixels, {reflected} reflection pixels");
                        if colored < 100 || reflected < 100 {
                            win.smoke_error = Some("Environment reflections were not visible".into());
                        }
                        win.editor.scene.lighting.environment.background = true;
                        render::draw(&win.editor, w, h, win.font);
                        let mut sky = vec![0u8; width as usize * height as usize * 4];
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, sky.as_mut_ptr().cast());
                        let sky_pixels = sky.as_chunks::<4>().0.iter().zip(environments[2].as_chunks::<4>().0.iter())
                            .filter(|(a,b)| a[2] > b[2].saturating_add(30)).count();
                        println!("Sky background smoke test -- {sky_pixels} blue pixels");
                        if sky_pixels < 1000 { win.smoke_error = Some("Sky background was not visible".into()); }
                        win.editor.scene.lighting.environment = lighting.environment;
                        win.editor.scene.lighting.ambient = 0.;
                        win.editor.scene.lighting.intensity = 0.;
                        win.editor.scene.lighting.exposure = 3.;
                        win.editor.scene.objects[0].material.as_mut().unwrap().emissive = [1., 0., 0.];
                        let mut bloom_images = Vec::new();
                        let bloom_enabled = win.editor.scene.post_processing.bloom;
                        for enabled in [false, true] {
                            win.editor.scene.post_processing.bloom = enabled;
                            render::draw(&win.editor, w, h, win.font);
                            let mut image = vec![0u8; width as usize * height as usize * 4];
                            glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, image.as_mut_ptr().cast());
                            bloom_images.push(image);
                        }
                        let halo = bloom_images[0].as_chunks::<4>().0.iter().zip(bloom_images[1].as_chunks::<4>().0.iter())
                            .filter(|(a,b)| a[0].abs_diff(a[1]) < 4 && b[0] > a[0].saturating_add(8)).count();
                        println!("Bloom smoke test -- {halo} halo pixels");
                        if !crate::bloom::available() || halo < 100 {
                            win.smoke_error = Some("HDR bloom halo was not visible".into());
                        }
                        let post = win.editor.scene.post_processing;
                        win.editor.scene.post_processing.strength = 0.;
                        render::draw(&win.editor, w, h, win.font);
                        let mut no_glow = vec![0u8; width as usize * height as usize * 4];
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, no_glow.as_mut_ptr().cast());
                        let controlled = bloom_images[1].as_chunks::<4>().0.iter().zip(no_glow.as_chunks::<4>().0.iter())
                            .filter(|(a,b)| a[0] > b[0].saturating_add(8) && b[0].abs_diff(b[1]) < 4).count();
                        println!("Bloom strength smoke test -- {controlled} changed halo pixels");
                        if controlled < 100 { win.smoke_error = Some("Bloom strength did not affect the halo".into()); }
                        win.editor.scene.post_processing = gana_core::PostProcessing {
                            bloom: true, strength: 0., ..post
                        };
                        render::draw(&win.editor, w, h, win.font);
                        let mut baseline = vec![0u8; width as usize * height as usize * 4];
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, baseline.as_mut_ptr().cast());
                        let mut counts = Vec::new();
                        for (mode, scale) in [
                            (gana_core::Antialiasing::FxaaLow, 1.),
                            (gana_core::Antialiasing::FxaaHigh, 1.),
                            (gana_core::Antialiasing::Off, 0.5),
                        ] {
                            win.editor.scene.post_processing = gana_core::PostProcessing {
                                bloom: false, antialiasing: mode, render_scale: scale, ..post
                            };
                            render::draw(&win.editor, w, h, win.font);
                            let mut image = vec![0u8; width as usize * height as usize * 4];
                            glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, image.as_mut_ptr().cast());
                            counts.push(baseline.as_chunks::<4>().0.iter().zip(image.as_chunks::<4>().0.iter())
                                .filter(|(a,b)| a[..3].iter().zip(&b[..3]).any(|(x,y)| x.abs_diff(*y) > 5)).count());
                        }
                        println!("Antialiasing and scale smoke test -- changed pixels {counts:?}");
                        if counts.iter().any(|&n| n < 100) { win.smoke_error = Some("Antialiasing or render scale did not affect output".into()); }
                        win.editor.scene.post_processing = post;
                        let diagnostics = win.editor.viewport_diagnostics;
                        win.editor.viewport_diagnostics = false;
                        render::draw(&win.editor, w, h, win.font);
                        let mut without = vec![0u8; width as usize * height as usize * 4];
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, without.as_mut_ptr().cast());
                        win.editor.viewport_diagnostics = true;
                        render::draw(&win.editor, w, h, win.font);
                        let mut with = vec![0u8; width as usize * height as usize * 4];
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, with.as_mut_ptr().cast());
                        let overlay = without.as_chunks::<4>().0.iter().zip(with.as_chunks::<4>().0.iter())
                            .filter(|(a,b)| a[..3].iter().zip(&b[..3]).any(|(x,y)| x.abs_diff(*y) > 10)).count();
                        println!("Viewport diagnostics smoke test -- {overlay} overlay pixels");
                        if overlay < 100 { win.smoke_error = Some("Viewport diagnostics overlay was not visible".into()); }
                        glFinish();
                        render::draw(&win.editor, w, h, win.font);
                        glFinish();
                        match crate::gpu_timing::status() {
                            crate::gpu_timing::Status::Ready(sample)
                                if sample.world_ms.is_finite() && sample.post_ms.is_finite()
                                    && sample.world_ms >= 0. && sample.post_ms >= 0. => {
                                println!("GPU timing smoke test -- world {:.3} ms post {:.3} ms", sample.world_ms, sample.post_ms);
                            }
                            crate::gpu_timing::Status::Unavailable => println!("GPU timing smoke test -- unavailable on this OpenGL context"),
                            status => win.smoke_error = Some(format!("GPU timing did not resolve: {status:?}")),
                        }
                        win.editor.viewport_diagnostics = diagnostics;
                        if std::env::args().any(|a| a == "--gpu-timing-bench") {
                            let mut times: [Vec<f64>; 2] = std::array::from_fn(|_| Vec::new());
                            for round in 0..2 {
                                for step in 0..2 {
                                    let index = if round == 0 { step } else { 1 - step };
                                    win.editor.viewport_diagnostics = index == 1;
                                    for _ in 0..3 {
                                        render::draw(&win.editor, w, h, win.font);
                                    }
                                    glFinish();
                                    for _ in 0..10 {
                                        let start = std::time::Instant::now();
                                        render::draw(&win.editor, w, h, win.font);
                                        glFinish();
                                        times[index].push(start.elapsed().as_secs_f64() * 1000.);
                                    }
                                }
                            }
                            for (index, samples) in times.iter_mut().enumerate() {
                                samples.sort_by(f64::total_cmp);
                                println!("GPU timing benchmark -- diagnostics {}, synchronized frame median {:.3} ms, {} frames", index == 1, samples[samples.len()/2], samples.len());
                            }
                            win.editor.viewport_diagnostics = diagnostics;
                        }
                        if std::env::args().any(|a| a == "--post-bench") {
                            let mut times: [Vec<f64>; 4] = std::array::from_fn(|_| Vec::new());
                            let configs = [
                                gana_core::PostProcessing { bloom: false, antialiasing: gana_core::Antialiasing::Off, render_scale: 1., ..post },
                                post.with_quality(gana_core::RenderQuality::Performance),
                                gana_core::PostProcessing { bloom: false, antialiasing: gana_core::Antialiasing::FxaaLow, render_scale: 1., ..post },
                                gana_core::PostProcessing { bloom: false, antialiasing: gana_core::Antialiasing::FxaaHigh, render_scale: 1., ..post },
                            ];
                            // Warm each target after resizing, then measure steady-state frames.
                            for round in 0..2 {
                                for step in 0..4 {
                                    let index = if round % 2 == 0 { step } else { 3 - step };
                                    win.editor.scene.post_processing = configs[index];
                                    for _ in 0..3 {
                                        render::draw(&win.editor, w, h, win.font);
                                    }
                                    glFinish();
                                    for _ in 0..7 {
                                        let start = std::time::Instant::now();
                                        render::draw(&win.editor, w, h, win.font);
                                        glFinish();
                                        times[index].push(start.elapsed().as_secs_f64() * 1000.);
                                    }
                                }
                            }
                            for (index, samples) in times.iter_mut().enumerate() {
                                samples.sort_by(f64::total_cmp);
                                println!("Post benchmark -- config {index}, median {:.3} ms, {} frames", samples[samples.len()/2], samples.len());
                            }
                        }
                        win.editor.scene.post_processing = post;
                        win.editor.scene.post_processing.bloom = bloom_enabled;
                        win.editor.scene.lighting = lighting;
                        win.editor.scene.objects[0].material = Some(original);
                    }
                    if win.lighting_smoke && !win.painted {
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let vw = geometry.viewport_width;
                        let vh = win.editor.dock.viewport_height(h);
                        if let Some((x, y)) =
                            win.editor
                                .camera
                                .project(V3(0.27, 1., 0.21), vw as f32, vh as f32)
                        {
                            let mut bright = [0u8; 4];
                            let mut dark = [0u8; 4];
                            let py = BOTTOM + vh - y as i32 - 1;
                            glReadPixels(
                                geometry.viewport_x + x as i32,
                                py,
                                1,
                                1,
                                0x1908,
                                0x1401,
                                bright.as_mut_ptr().cast(),
                            );
                            let original = win.editor.scene.lighting;
                            win.editor.scene.lighting.intensity = 0.;
                            win.editor.scene.lighting.ambient = 0.05;
                            render::draw(&win.editor, w, h, win.font);
                            glReadPixels(
                                geometry.viewport_x + x as i32,
                                py,
                                1,
                                1,
                                0x1908,
                                0x1401,
                                dark.as_mut_ptr().cast(),
                            );
                            win.editor.scene.lighting = original;
                            if bright[..3] == dark[..3] {
                                win.smoke_error =
                                    Some("Lighting did not change the sampled pixel".into());
                            }
                        } else {
                            win.smoke_error =
                                Some("Could not project the lighting test point".into());
                        }
                    }
                    if let Some(side) = win.dock_drag {
                        render::draw_dock_preview(side, w, h, win.editor.dock.geometry_in(w, h).panel_width);
                    } else {
                        render::draw_tooltip(&win.hover, w, h, win.font);
                    }
                    if win.buffer_smoke && !win.painted {
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let width = geometry.viewport_width;
                        let height = win.editor.dock.viewport_height(h);
                        let mut buffered = vec![0u8; width as usize * height as usize * 4];
                        let mut immediate = vec![0u8; buffered.len()];
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, buffered.as_mut_ptr().cast());
                        mesh_buffer::force_immediate(true);
                        render::draw(&win.editor, w, h, win.font);
                        glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, immediate.as_mut_ptr().cast());
                        mesh_buffer::force_immediate(false);
                        let different = buffered.as_chunks::<4>().0.iter().zip(immediate.as_chunks::<4>().0.iter())
                            .filter(|(a,b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 4)).count();
                        println!("Buffer smoke test -- {} draws, {different} differing pixels", mesh_buffer::draw_count());
                        if mesh_buffer::draw_count() == 0 || different > (width as usize * height as usize / 200).max(10) {
                            win.smoke_error = Some("Buffered rendering differs from the immediate preview or no buffer was drawn".into());
                        }
                    }
                    if win.uniform_smoke && !win.painted {
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let width = geometry.viewport_width;
                        let height = win.editor.dock.viewport_height(h);
                        let mut cached = vec![0u8; width as usize * height as usize * 4];
                        let mut forced = vec![0u8; cached.len()];
                        let original = win.editor.camera;
                        let lighting = win.editor.scene.lighting;
                        for step in 0..3 {
                            win.editor.camera.position.0 = original.position.0 + step as f32;
                            win.editor.scene.lighting.shadow_quality = if step == 1 {
                                gana_core::ShadowQuality::Low
                            } else { gana_core::ShadowQuality::Medium };
                            win.editor.scene.lighting.shadows = step != 2;
                            win.editor.scene.lighting.intensity = 1. + step as f32 * 0.2;
                            win.editor.scene.lighting.exposure = step as f32 - 1.;
                            normal_preview::force_uniform_upload(false);
                            render::draw(&win.editor, w, h, win.font);
                            glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, cached.as_mut_ptr().cast());
                            normal_preview::force_uniform_upload(true);
                            render::draw(&win.editor, w, h, win.font);
                            glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, forced.as_mut_ptr().cast());
                            let different = cached.as_chunks::<4>().0.iter().zip(forced.as_chunks::<4>().0.iter())
                                .filter(|(a,b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 4)).count();
                            println!("Uniform smoke step {step} -- {different} differing pixels");
                            if different > (width as usize * height as usize / 2000).max(10) {
                                win.smoke_error = Some("Cached uniforms differ from forced uploads".into());
                            }
                        }
                        normal_preview::force_uniform_upload(false);
                        win.editor.camera = original;
                        win.editor.scene.lighting = lighting;
                        render::draw(&win.editor, w, h, win.font);
                    }
                    if win.instance_smoke && !win.painted {
                        let geometry = win.editor.dock.geometry_in(w, h);
                        let (viewport_x, viewport_bottom, width, height) = if win.editor.player_mode {
                            (0, 0, w.max(1), h.max(1))
                        } else {
                            (
                                geometry.viewport_x,
                                BOTTOM,
                                geometry.viewport_width,
                                win.editor.dock.viewport_height(h),
                            )
                        };
                        let mut batched = vec![0u8; width as usize * height as usize * 4];
                        let mut individual = vec![0u8; batched.len()];
                        let before = instancing::cache_stats();
                        render::draw(&win.editor, w, h, win.font);
                        let reused = instancing::cache_stats();
                        glReadPixels(viewport_x, viewport_bottom, width, height, 0x1908, 0x1401, batched.as_mut_ptr().cast());
                        if win.shadow_buffer_smoke {
                            let has_batch = instancing::shadow_draw_count() > 0;
                            mesh_buffer::force_immediate(true);
                            instancing::force_off(true);
                            shadows::invalidate();
                            render::draw(&win.editor, w, h, win.font);
                            glReadPixels(viewport_x, viewport_bottom, width, height, 0x1908, 0x1401, individual.as_mut_ptr().cast());
                            mesh_buffer::force_immediate(false);
                            instancing::force_off(false);
                            shadows::invalidate();
                            let different = batched.as_chunks::<4>().0.iter().zip(individual.as_chunks::<4>().0.iter())
                                .filter(|(a,b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 4)).count();
                            println!("Shadow buffer smoke test -- batch {has_batch}, {different} differing pixels");
                            if !has_batch || different > (width as usize * height as usize / 1000).max(10) {
                                win.smoke_error = Some("Shadow buffer rendering differs from immediate rendering or no shadow batch occurred".into());
                            }
                            render::draw(&win.editor, w, h, win.font);
                        }
                        instancing::force_off(true);
                        render::draw(&win.editor, w, h, win.font);
                        glReadPixels(viewport_x, viewport_bottom, width, height, 0x1908, 0x1401, individual.as_mut_ptr().cast());
                        instancing::force_off(false);
                        let different = batched.as_chunks::<4>().0.iter().zip(individual.as_chunks::<4>().0.iter())
                            .filter(|(a,b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 4)).count();
                        println!("{} -- {} draws, {different} differing pixels",
                            if win.editor.player_mode { "Standalone player instancing smoke test" } else { "Instancing smoke test" },
                            instancing::draw_count());
                        if instancing::draw_count() == 0 || different > (width as usize * height as usize / 2000).max(10) {
                            win.smoke_error = Some(if win.editor.player_mode {
                                "Standalone player instancing differs from individual rendering or no instanced draw occurred".into()
                            } else {
                                "Instanced rendering differs from individual rendering or no instanced draw occurred".into()
                            });
                        }
                        if !win.editor.player_mode {
                            win.editor.scene.objects[0].transform.position[1] += 0.2;
                            render::draw(&win.editor, w, h, win.font);
                            let changed = instancing::cache_stats();
                            glReadPixels(viewport_x, viewport_bottom, width, height, 0x1908, 0x1401, batched.as_mut_ptr().cast());
                            instancing::force_off(true);
                            render::draw(&win.editor, w, h, win.font);
                            glReadPixels(viewport_x, viewport_bottom, width, height, 0x1908, 0x1401, individual.as_mut_ptr().cast());
                            instancing::force_off(false);
                            let moved_different = batched.as_chunks::<4>().0.iter().zip(individual.as_chunks::<4>().0.iter())
                                .filter(|(a,b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 4)).count();
                            win.editor.scene.objects[0].transform.position[1] -= 0.2;
                            if reused.1 <= before.1 || changed.2 <= reused.2 || moved_different > (width as usize * height as usize / 2000).max(10) {
                                win.smoke_error = Some("Instance cache did not reuse or correctly update transforms".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--instancing-cube-smoke-test") {
                            let before = instancing::cached_buffers();
                            let objects = std::mem::take(&mut win.editor.scene.objects);
                            render::draw(&win.editor, w, h, win.font);
                            let after = instancing::cached_buffers();
                            win.editor.scene.objects = objects;
                            render::draw(&win.editor, w, h, win.font);
                            println!("Instance cleanup smoke test -- {before} buffers before, {after} after");
                            if before == 0 || after != 0 {
                                win.smoke_error = Some("Removed scene meshes retained instance buffers".into());
                            }
                        }
                    }
                    SwapBuffers(win.dc);
                    if render::pending_texture_uploads() || crate::reflection_preview::pending() {
                        SetTimer(hwnd, 5, 16, 0);
                    } else {
                        KillTimer(hwnd, 5);
                    }
                    if render::vegetation_pending() {
                        SetTimer(hwnd, 14, 33, 0);
                    } else {
                        KillTimer(hwnd, 14);
                    }
                    if win.smoke && !win.detached_smoke && !win.painted {
                        win.painted = true;
                        let err = glGetError();
                        let p = glGetString(0x1f02);
                        let version = if p.is_null() {
                            "unknown".into()
                        } else {
                            std::ffi::CStr::from_ptr(p.cast())
                                .to_string_lossy()
                                .into_owned()
                        };
                        println!("Viewport smoke test -- {w}x{h}, OpenGL {version}, error {err}");
                        if std::env::args().any(|a| a == "--cinematic-smoke-test") {
                            win.editor.add_cube();
                            win.editor.clear_camera_sequence();
                            win.editor.camera.roll = 0.;
                            win.editor.camera.vertical_fov = 45.;
                            win.editor.capture_camera_key();
                            win.editor.camera.roll = 0.8;
                            win.editor.capture_camera_key();
                            win.editor.camera.vertical_fov = 85.;
                            win.editor.capture_camera_key();
                            win.editor.start_cinematic_play();
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let width = geometry.viewport_width;
                            let height = win.editor.dock.viewport_height(h);
                            let mut images = Vec::new();
                            for time in [0., 1., 2.] {
                                if let Some(play) = &mut win.editor.play {
                                    let _ = play.seek_cinematic(time);
                                }
                                win.editor.update_play_camera();
                                render::draw(&win.editor, w, h, win.font);
                                let mut pixels = vec![0u8; width as usize * height as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                            }
                            let changed = |a: &[u8], b: &[u8]| {
                                a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter())
                                    .filter(|(x,y)| (0..3).any(|c| x[c].abs_diff(y[c]) > 4)).count()
                            };
                            let roll = changed(&images[0], &images[1]);
                            let fov = changed(&images[1], &images[2]);
                            win.editor.stop_cinematic_camera();
                            win.editor.stop_play();
                            println!("Cinematic lens smoke - {roll} roll pixels, {fov} FOV pixels");
                            if roll == 0 || fov == 0 || glGetError() != 0 {
                                win.smoke_error = Some("Cinematic roll or FOV did not render".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--cinematic-smoke-test") {
                            win.editor.add_cube();
                            win.editor.capture_camera_key();
                            win.editor.camera.position = win.editor.camera.position + V3(4., 1., 0.);
                            win.editor.camera.yaw += 0.8;
                            win.editor.capture_camera_key();
                            win.editor.start_cinematic_play();
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let width = geometry.viewport_width;
                            let height = win.editor.dock.viewport_height(h);
                            let mut images = Vec::new();
                            for time in [0., 0.5] {
                                if let Some(play) = &mut win.editor.play {
                                    let _ = play.seek_cinematic(time);
                                }
                                win.editor.update_play_camera();
                                render::draw(&win.editor, w, h, win.font);
                                let mut pixels = vec![0u8; width as usize * height as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                            }
                            let changed = images[0].as_chunks::<4>().0.iter().zip(images[1].as_chunks::<4>().0.iter())
                                .filter(|(a,b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 4)).count();
                            win.editor.stop_cinematic_camera();
                            win.editor.stop_play();
                            println!("Cinematic smoke - {changed} changed viewport pixels");
                            if changed == 0 || glGetError() != 0 {
                                win.smoke_error = Some("Cinematic camera did not render a distinct view".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--scene-camera-smoke-test") {
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let width = geometry.viewport_width;
                            let height = win.editor.dock.viewport_height(h);
                            let mut images = Vec::new();
                            let saved = win.editor.scene.scene_camera;
                            let view = win.editor.camera;
                            let position = (view.position + view.forward() * 3.).array();
                            for camera in [None, Some(gana_core::SceneCamera {
                                position, yaw: view.yaw + 0.8, pitch: 0.1,
                            })] {
                                win.editor.scene.scene_camera = camera;
                                render::draw(&win.editor, w, h, win.font);
                                let mut pixels = vec![0u8; width as usize * height as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, width, height, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                            }
                            win.editor.scene.scene_camera = saved;
                            let changed = images[0].as_chunks::<4>().0.iter().zip(images[1].as_chunks::<4>().0.iter())
                                .filter(|(a,b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 4)).count();
                            println!("Scene camera smoke - {changed} changed viewport pixels");
                            if changed == 0 || glGetError() != 0 {
                                win.smoke_error = Some("Scene camera frustum did not render".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--render-snapshot-smoke-test") {
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let vw = geometry.viewport_width;
                            let vh = win.editor.dock.viewport_height(h);
                            let selected = win.editor.selected;
                            let mut images = Vec::new();
                            for selection in [selected, None] {
                                win.editor.selected = selection;
                                render::draw(&win.editor, w, h, win.font);
                                render::draw(&win.editor, w, h, win.font);
                                let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                            }
                            win.editor.selected = selected;
                            let changed = images[0].as_chunks::<4>().0.iter().zip(images[1].as_chunks::<4>().0.iter())
                                .filter(|(a,b)| a[..3] != b[..3]).count();
                            println!("Render snapshot smoke - {changed} selection-dependent world pixels");
                            if selected.is_none() || changed != 0 || glGetError() != 0 {
                                win.smoke_error = Some("Selection affected the play world render".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--water-inspector-smoke-test") {
                            let geometry = win.editor.dock.geometry_in(w, h);
                            if let Some(ix) = geometry.inspector_x.or(geometry.panel_x) {
                                let offset = if geometry.inspector_x.is_some() && geometry.panel_x != geometry.inspector_x {
                                    geometry.inspector_offset
                                } else { 0 };
                                let before = win.editor.scene.water_waves.waves().len();
                                click(hwnd, &mut win.editor, ix + 20, 320 + offset, w, h);
                                let added = win.editor.scene.water_waves.waves().len() == before + 1;
                                click(hwnd, &mut win.editor, ix + 145, 490 + offset, w, h);
                                let edit = win.editor.edit.as_ref().is_some_and(|e| e.field == Field::WaterWave(1));
                                win.editor.edit = None;
                                let mut pixels = vec![0u8; w as usize * h as usize * 4];
                                render::draw(&win.editor, w, h, win.font);
                                glReadPixels(0, 0, w, h, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                click(hwnd, &mut win.editor, ix + 20, 425 + offset, w, h);
                                let preview = win.editor.water_preview.is_some();
                                let width = (geometry.panel_width - 32) as f32 / 3.;
                                click(hwnd, &mut win.editor, ix + 15 + (width + 4.) as i32, 425 + offset, w, h);
                                let paused = win.editor.water_preview.as_ref().is_some_and(|p| p.paused);
                                click(hwnd, &mut win.editor, ix + 15 + (2. * (width + 4.)) as i32, 425 + offset, w, h);
                                let stepped = win.editor.water_preview.as_ref().is_some_and(|p| p.seconds > 0.);
                                click(hwnd, &mut win.editor, ix + 20, 425 + offset, w, h);
                                println!("Water inspector smoke - add {added}, edit {edit}, preview {preview}, pause {paused}, step {stepped}");
                                if !added || !edit || !preview || !paused || !stepped || glGetError() != 0 {
                                    win.smoke_error = Some("Water inspector controls failed".into());
                                }
                            } else {
                                win.smoke_error = Some("Water inspector is hidden".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--particle-inspector-smoke-test") {
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let ix = geometry.inspector_x.or(geometry.panel_x);
                            let mut images = Vec::new();
                            if let Some(ix) = ix {
                                let offset = if geometry.inspector_x.is_some() && geometry.panel_x != geometry.inspector_x {
                                    geometry.inspector_offset
                                } else { 0 };
                                let width = (geometry.panel_width - 32) as f32 / 3.;
                                for page in 0..3 {
                                    click(hwnd, &mut win.editor, ix + 15 + (page as f32 * (width + 4.)) as i32, 320 + offset, w, h);
                                    if win.editor.particle_page != Some(page) {
                                        win.smoke_error = Some("Particle inspector tab click failed".into());
                                    }
                                    render::draw(&win.editor, w, h, win.font);
                                    let mut pixels = vec![0u8; w as usize * h as usize * 4];
                                    glReadPixels(0, 0, w, h, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                    images.push(pixels);
                                }
                                click(hwnd, &mut win.editor, ix + 15, 320 + offset, w, h);
                                click(hwnd, &mut win.editor, ix + 145, 685 + offset, w, h);
                                let radius_edit = win.editor.edit.as_ref().is_some_and(|e| e.field == Field::Particle(26));
                                win.editor.edit = None;
                                if !radius_edit {
                                    win.smoke_error = Some("Particle radius field click failed".into());
                                }
                                let button_width = (geometry.panel_width - 32) as f32 / 3.;
                                win.editor.particle_page = Some(2);
                                let texture = gana_core::Texture::new(1, 1, vec![255; 4]).unwrap();
                                win.editor.set_particle_sprite_texture(texture);
                                click(hwnd, &mut win.editor, ix + 15 + (2. * (button_width + 4.)) as i32, 690 + offset, w, h);
                                if win.editor.scene.particle_emitters[0].settings.sprite_texture.is_some() {
                                    win.smoke_error = Some("Particle inspector clear sprite failed".into());
                                }
                                click(hwnd, &mut win.editor, ix + 15, 690 + offset, w, h);
                                if win.editor.scene.particle_emitters[0].settings.sprite != gana_core::ParticleSprite::Soft {
                                    win.smoke_error = Some("Particle inspector shape toggle failed".into());
                                }
                                click(hwnd, &mut win.editor, ix + 15, 425 + offset, w, h);
                                let preview_started = win.editor.particle_preview.is_some();
                                click(hwnd, &mut win.editor, ix + 15 + (2. * (button_width + 4.)) as i32, 425 + offset, w, h);
                                let burst_visible = win.editor.particle_instances.len() == 32;
                                click(hwnd, &mut win.editor, ix + 15 + (button_width + 4.) as i32, 391 + offset, w, h);
                                let paused = win.editor.particle_preview.as_ref().is_some_and(|p| p.paused);
                                let before_step = win.editor.particle_instances.clone();
                                click(hwnd, &mut win.editor, ix + 15 + (2. * (button_width + 4.)) as i32, 391 + offset, w, h);
                                let stepped = before_step != win.editor.particle_instances;
                                click(hwnd, &mut win.editor, ix + 15 + (button_width + 4.) as i32, 391 + offset, w, h);
                                click(hwnd, &mut win.editor, ix + 15 + (button_width + 4.) as i32, 425 + offset, w, h);
                                let restarted = win.editor.particle_instances.is_empty();
                                click(hwnd, &mut win.editor, ix + 15, 425 + offset, w, h);
                                let stopped = win.editor.particle_preview.is_none();
                                if !(preview_started && burst_visible && paused && stepped && restarted && stopped) {
                                    win.smoke_error = Some("Particle inspector preview controls failed".into());
                                }
                                let distinct = images.windows(2).all(|pair| pair[0] != pair[1]);
                                println!("Particle inspector smoke - three distinct pages: {distinct}, preview controls: {}", preview_started && burst_visible && restarted && stopped);
                                if !distinct || glGetError() != 0 {
                                    win.smoke_error = Some("Particle inspector did not render".into());
                                }
                            } else {
                                win.smoke_error = Some("Particle inspector is hidden".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--decal-alpha-smoke-test") {
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let vw = geometry.viewport_width;
                            let vh = win.editor.dock.viewport_height(h);
                            let decal = win.editor.scene.objects.pop().unwrap();
                            let mut images = Vec::new();
                            for mode in 0..3 {
                                if mode > 0 {
                                    let mut object = decal.clone();
                                    if mode == 2 { object.mesh = win.editor.scene.assets.last().map(|a| a.id); }
                                    win.editor.scene.objects.push(object);
                                }
                                render::draw(&win.editor, w, h, win.font);
                                let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                                if mode > 0 { win.editor.scene.objects.pop(); }
                            }
                            win.editor.scene.objects.push(decal);
                            // Ignore viewport labels at the edges, which include object counts.
                            let difference = |a: usize, b: usize| {
                                images[a].as_chunks::<4>().0.iter().zip(images[b].as_chunks::<4>().0.iter())
                                    .enumerate().filter(|(i,(a,b))| {
                                        let x = i % vw as usize;
                                        let y = i / vw as usize;
                                        x >= vw as usize / 4 && x < vw as usize * 3 / 4
                                            && y >= vh as usize / 4 && y < vh as usize * 3 / 4
                                            && a[..3] != b[..3]
                                    }).count()
                            };
                            let clear = difference(0, 1);
                            let opaque = difference(0, 2);
                            println!("Decal alpha smoke - transparent {clear}, opaque {opaque} pixels changed");
                            if clear > 10 || opaque < 100 || glGetError() != 0 {
                                win.smoke_error = Some("Decal alpha blending failed".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--decal-smoke-test" || a == "--view-decal-smoke-test") {
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let vw = geometry.viewport_width;
                            let vh = win.editor.dock.viewport_height(h);
                            let decal = win.editor.scene.objects.pop();
                            let mut images = Vec::new();
                            for visible in [false, true] {
                                if visible { win.editor.scene.objects.push(decal.clone().unwrap()); }
                                render::draw(&win.editor, w, h, win.font);
                                let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                            }
                            crate::water_refraction::set_distortion_pixels(8.);
                            let changed = images[0].as_chunks::<4>().0.iter().zip(images[1].as_chunks::<4>().0.iter())
                                .filter(|(a,b)| a[..3] != b[..3]).count();
                            println!("Decal smoke - {changed} pixels changed");
                            if changed < 100 || glGetError() != 0 {
                                win.smoke_error = Some("Baked decal did not render".into());
                            }
                            if std::env::args().any(|a| a == "--view-decal-smoke-test") {
                                win.editor.decal_projector_visible = true;
                                render::draw(&win.editor, w, h, win.font);
                                let mut overlay = vec![0u8; vw as usize * vh as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, overlay.as_mut_ptr().cast());
                                let pixels = images[1].as_chunks::<4>().0.iter().zip(overlay.as_chunks::<4>().0.iter())
                                    .filter(|(a,b)| a[..3] != b[..3]).count();
                                win.editor.decal_projector_visible = false;
                                println!("Decal projector smoke - {pixels} pixels changed");
                                if pixels < 50 || glGetError() != 0 {
                                    win.smoke_error = Some("Decal projector overlay did not render".into());
                                }
                            }
                        }
                        if std::env::args().any(|a| a == "--water-reflection-smoke-test") {
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let vw = geometry.viewport_width;
                            let vh = win.editor.dock.viewport_height(h);
                            let mut images = Vec::new();
                            for strength in [0., 1.] {
                                crate::water_refraction::set_reflection_strength(strength);
                                render::draw(&win.editor, w, h, win.font);
                                let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                            }
                            let changed = images[0].as_chunks::<4>().0.iter().zip(images[1].as_chunks::<4>().0.iter())
                                .filter(|(a, b)| a[..3] != b[..3]).count();
                            println!("Water reflection smoke - {changed} changed pixels");
                            let original_post = win.editor.scene.post_processing;
                            for quality in [
                                gana_core::RenderQuality::Performance,
                                gana_core::RenderQuality::Balanced,
                                gana_core::RenderQuality::Quality,
                            ] {
                                win.editor.scene.post_processing = original_post.with_quality(quality);
                                let mut frames = Vec::new();
                                for strength in [0., 1.] {
                                    crate::water_refraction::set_reflection_strength(strength);
                                    render::draw(&win.editor, w, h, win.font);
                                    let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                                    glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                    frames.push(pixels);
                                }
                                let count = frames[0].as_chunks::<4>().0.iter().zip(frames[1].as_chunks::<4>().0.iter())
                                    .filter(|(a, b)| a[..3] != b[..3]).count();
                                println!("Water reflection {quality:?} smoke - {count} changed pixels");
                                if count < 20 {
                                    win.smoke_error = Some("Water reflection quality preset did not render".into());
                                }
                            }
                            win.editor.scene.post_processing = original_post;
                            for strength in [0., 1.] {
                                crate::water_refraction::set_reflection_strength(strength);
                                for _ in 0..10 {
                                    render::draw(&win.editor, w, h, win.font);
                                }
                                glFinish();
                                let start = std::time::Instant::now();
                                for _ in 0..30 {
                                    render::draw(&win.editor, w, h, win.font);
                                }
                                glFinish();
                                println!("Water reflection benchmark - strength {strength}, {:.3} ms/frame (30 synchronized full draws)", start.elapsed().as_secs_f64() * 1000. / 30.);
                            }
                            if changed < 20 || glGetError() != 0 {
                                win.smoke_error = Some("Water reflection did not render".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--water-depth-smoke-test") {
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let vw = geometry.viewport_width;
                            let vh = win.editor.dock.viewport_height(h);
                            crate::water_refraction::set_depth_debug(true);
                            crate::water_refraction::set_distortion_pixels(128.);
                            render::draw(&win.editor, w, h, win.font);
                            let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                            glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                            crate::water_refraction::set_depth_debug(false);
                            crate::water_refraction::set_distortion_pixels(8.);
                            let rejected = pixels.as_chunks::<4>().0.iter().filter(|p| p[0] > 240 && p[1] < 10 && p[2] < 10).count();
                            let accepted = pixels.as_chunks::<4>().0.iter().filter(|p| p[1] > 240 && p[0] < 10 && p[2] < 10).count();
                            println!("Water depth smoke - rejected {rejected}, accepted {accepted}");
                            if rejected < 5 || accepted < 100 || glGetError() != 0 {
                                win.smoke_error = Some("Water depth rejection did not render".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--water-refraction-smoke-test") {
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let vw = geometry.viewport_width;
                            let vh = win.editor.dock.viewport_height(h);
                            let mut images = Vec::new();
                            for distortion in [0., 8.] {
                                crate::water_refraction::set_distortion_pixels(distortion);
                                render::draw(&win.editor, w, h, win.font);
                                let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                            }
                            let changed = images[0].as_chunks::<4>().0.iter().zip(images[1].as_chunks::<4>().0.iter())
                                .filter(|(a, b)| a[..3] != b[..3]).count();
                            println!("Water refraction smoke - {changed} changed pixels");
                            if changed < 100 || glGetError() != 0 {
                                win.smoke_error = Some("Water refraction did not render".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--water-alpha-smoke-test") {
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let vw = geometry.viewport_width;
                            let vh = win.editor.dock.viewport_height(h);
                            let index = win.editor.scene.objects.len() - 1;
                            let mut images = Vec::new();
                            for alpha in [None, Some(0.), Some(1.)] {
                                win.editor.scene.objects[index].material = alpha.map(|a| {
                                    let mut material = gana_core::water_mesh().unwrap().materials()[0];
                                    material.base_color[3] = a;
                                    material
                                });
                                render::draw(&win.editor, w, h, win.font);
                                let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                            }
                            let difference = |a: usize, b: usize| images[a].as_chunks::<4>().0.iter()
                                .zip(images[b].as_chunks::<4>().0.iter())
                                .enumerate().filter(|(i,(a,b))| {
                                    let x = i % vw as usize;
                                    let y = i / vw as usize;
                                    x >= vw as usize / 4 && x < vw as usize * 3 / 4
                                        && y >= vh as usize / 4 && y < vh as usize * 3 / 4 && a[..3] != b[..3]
                                }).count();
                            let clear = difference(0, 1);
                            let opaque = difference(0, 2);
                            println!("Water alpha smoke - default vs clear {clear}, default vs opaque {opaque}");
                            if clear < 100 || opaque < 100 || !crate::normal_preview::water_surface_supported() || glGetError() != 0 {
                                win.smoke_error = Some("Water transparency did not render".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--water-play-smoke-test") {
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let vw = geometry.viewport_width;
                            let vh = win.editor.dock.viewport_height(h);
                            let mut images = Vec::new();
                            for _ in 0..2 {
                                render::draw(&win.editor, w, h, win.font);
                                let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                                if let Some(play) = win.editor.play.as_mut() {
                                    for _ in 0..3 { let _ = play.advance(0.1); }
                                }
                            }
                            let changed = images[0].as_chunks::<4>().0.iter().zip(images[1].as_chunks::<4>().0.iter())
                                .filter(|(a,b)| a[..3] != b[..3]).count();
                            println!("Water play smoke - {changed} pixels changed");
                            if changed < 100 || glGetError() != 0 {
                                win.smoke_error = Some("Play water did not render".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--water-wave-smoke-test") {
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let vw = geometry.viewport_width;
                            let vh = win.editor.dock.viewport_height(h);
                            let mut images = Vec::new();
                            for _ in 0..2 {
                                render::draw(&win.editor, w, h, win.font);
                                let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                                for _ in 0..3 { win.editor.advance_water_preview(0.1); }
                            }
                            let changed = images[0].as_chunks::<4>().0.iter().zip(images[1].as_chunks::<4>().0.iter())
                                .filter(|(a,b)| a[..3] != b[..3]).count();
                            println!("Water wave smoke - {changed} pixels changed");
                            if changed < 100 || glGetError() != 0 {
                                win.smoke_error = Some("Water wave preview did not render".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--particle-sprite-smoke-test") {
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let vw = geometry.viewport_width;
                            let vh = win.editor.dock.viewport_height(h);
                            let original = win.editor.particle_instances.clone();
                            let mut images = Vec::new();
                            for sprite in [gana_core::ParticleSprite::Square, gana_core::ParticleSprite::Soft] {
                                for p in &mut win.editor.particle_instances { p.sprite = sprite; }
                                render::draw(&win.editor, w, h, win.font);
                                let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                            }
                            let texture = gana_core::Texture::new(2, 2, vec![
                                0, 255, 0, 255, 0, 0, 255, 0,
                                0, 255, 0, 255, 0, 0, 255, 0,
                            ]).unwrap();
                            let old_texture = win.editor.scene.particle_emitters[0].settings.sprite_texture.replace(texture.clone());
                            for p in &mut win.editor.particle_instances {
                                p.sprite_texture_id = Some(texture.content_id());
                                p.color = [1.; 4];
                            }
                            render::draw(&win.editor, w, h, win.font);
                            let mut custom = vec![0u8; vw as usize * vh as usize * 4];
                            glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, custom.as_mut_ptr().cast());
                            win.editor.scene.particle_emitters[0].settings.sprite_texture = old_texture;
                            win.editor.particle_instances = original;
                            let custom_changed = images[1].as_chunks::<4>().0.iter().zip(custom.as_chunks::<4>().0.iter())
                                .filter(|(a,b)| a[..3] != b[..3]).count();
                            let green_pixels = custom.as_chunks::<4>().0.iter().filter(|p| {
                                u16::from(p[1]) > u16::from(p[0]) + 40 && u16::from(p[1]) > u16::from(p[2]) + 40
                            }).count();
                            println!("Custom particle sprite smoke - {custom_changed} pixels changed, {green_pixels} green pixels");
                            if custom_changed < 100 || green_pixels < 100 {
                                win.smoke_error = Some("Custom particle sprite did not render".into());
                            }
                            let changed = images[0].as_chunks::<4>().0.iter().zip(images[1].as_chunks::<4>().0.iter())
                                .filter(|(a,b)| a[..3] != b[..3]).count();
                            println!("Particle sprite smoke - {changed} pixels changed");
                            if changed < 100 || glGetError() != 0 {
                                win.smoke_error = Some("Soft particle sprite did not render".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--particle-preview-smoke-test") {
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let vw = geometry.viewport_width;
                            let vh = win.editor.dock.viewport_height(h);
                            let instances = win.editor.particle_instances.clone();
                            let mut images = Vec::new();
                            for visible in [true, false] {
                                if !visible { win.editor.particle_instances.clear(); }
                                render::draw(&win.editor, w, h, win.font);
                                let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                            }
                            win.editor.particle_instances = instances;
                            let changed = images[0].as_chunks::<4>().0.iter().zip(images[1].as_chunks::<4>().0.iter())
                                .filter(|(a,b)| a[..3] != b[..3]).count();
                            println!("Particle preview smoke - {changed} pixels changed");
                            if changed < 100 || glGetError() != 0 {
                                win.smoke_error = Some("Editor particle preview did not render".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--particle-smoke-test") {
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let vw = geometry.viewport_width;
                            let vh = win.editor.dock.viewport_height(h);
                            let mut images = Vec::new();
                            for visible in [true, false] {
                                if !visible { win.editor.particle_instances.clear(); }
                                render::draw(&win.editor, w, h, win.font);
                                if visible {
                                    let stats = render::particle_view_stats();
                                    if stats.visible_batches != 1 || stats.culled_batches != 1 || stats.visible_instances != 1 {
                                        win.smoke_error = Some(format!("Unexpected particle view stats: {stats:?}"));
                                    }
                                }
                                let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                            }
                            let changed = images[0].as_chunks::<4>().0.iter().zip(images[1].as_chunks::<4>().0.iter())
                                .filter(|(a,b)| a[..3] != b[..3]).count();
                            println!("Particle smoke - {changed} pixels changed");
                            if changed < 100 || glGetError() != 0 {
                                win.smoke_error = Some("Particle quads did not render".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--audio-zone-smoke-test") {
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let vw = geometry.viewport_width;
                            let vh = win.editor.dock.viewport_height(h);
                            let zones = win.editor.scene.audio_zones.clone();
                            let mut images = Vec::new();
                            for visible in [true, false] {
                                if !visible { win.editor.scene.audio_zones.clear(); }
                                render::draw(&win.editor, w, h, win.font);
                                let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                            }
                            win.editor.scene.audio_zones = zones;
                            let changed = images[0].as_chunks::<4>().0.iter().zip(images[1].as_chunks::<4>().0.iter())
                                .filter(|(a,b)| a[..3] != b[..3]).count();
                            println!("Audio zone smoke - {changed} gizmo pixels changed");
                            if changed < 100 || glGetError() != 0 {
                                win.smoke_error = Some("Audio zone gizmo did not render".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--obj-surface-smoke-test") {
                            let original = win.editor.scene.assets[0].clone();
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let vw = geometry.viewport_width;
                            let vh = win.editor.dock.viewport_height(h);
                            let mut images = Vec::new();
                            for mode in 0..4 {
                                let mut mesh = (*original.mesh).clone();
                                let count = mesh.materials().len();
                                if mode == 1 {
                                    mesh = mesh.with_normal_textures(vec![None; count]).unwrap();
                                } else if mode == 2 {
                                    mesh = mesh.with_surface_textures(vec![gana_core::SurfaceTextures::default(); count]).unwrap();
                                } else if mode == 3 {
                                    mesh = mesh.with_metallic_roughness_textures(vec![None; count]).unwrap();
                                }
                                let asset = gana_core::MeshAsset::new(original.name.clone(), mesh).unwrap();
                                for object in &mut win.editor.scene.objects {
                                    object.mesh = Some(asset.id);
                                }
                                win.editor.scene.assets[0] = asset;
                                for _ in 0..16 {
                                    render::draw(&win.editor, w, h, win.font);
                                    if !render::pending_texture_uploads() { break; }
                                }
                                let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                            }
                            let changed = |a: &[u8], b: &[u8]| a.as_chunks::<4>().0.iter()
                                .zip(b.as_chunks::<4>().0.iter()).filter(|(a, b)| a[..3] != b[..3]).count();
                            let normal = changed(&images[0], &images[1]);
                            let emissive = changed(&images[0], &images[2]);
                            let pbr = changed(&images[0], &images[3]);
                            println!("OBJ surface smoke - {normal} normal, {emissive} emission and {pbr} PBR pixels changed");
                            if normal < 100 || emissive < 100 || pbr < 100 || glGetError() != 0 {
                                win.smoke_error = Some("OBJ surface maps did not render".into());
                            }
                        }
                        if std::env::args().any(|a| a == "--obj-smoke-test") {
                            let assets = &win.editor.scene.assets;
                            let valid = assets.len() == 1
                                && assets[0].mesh.triangles().len() == 4
                                && assets[0].mesh.textures().len() == 1
                                && !win.editor.scene.objects.is_empty();
                            let geometry = win.editor.dock.geometry_in(w, h);
                            let vw = geometry.viewport_width;
                            let vh = win.editor.dock.viewport_height(h);
                            let mut images = Vec::new();
                            for visible in [true, false] {
                                let objects = if !visible {
                                    Some(std::mem::take(&mut win.editor.scene.objects))
                                } else {
                                    None
                                };
                                render::draw(&win.editor, w, h, win.font);
                                let mut pixels = vec![0u8; vw as usize * vh as usize * 4];
                                glReadPixels(geometry.viewport_x, BOTTOM, vw, vh, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
                                images.push(pixels);
                                if let Some(objects) = objects {
                                    win.editor.scene.objects = objects;
                                }
                            }
                            let changed = images[0].as_chunks::<4>().0.iter().zip(images[1].as_chunks::<4>().0.iter())
                                .filter(|(a, b)| a[..3] != b[..3]).count();
                            println!("OBJ smoke test - scene valid {valid}, {changed} visible pixels, OpenGL error {err}");
                            if !valid || changed < 100 || glGetError() != 0 {
                                win.smoke_error = Some("OBJ scene did not render successfully".into());
                            }
                        }
                        if err != 0 {
                            win.smoke_error =
                                Some(format!("OpenGL smoke test failed with error {err}"));
                        } else if (win.normal_smoke
                            || win.lighting_smoke
                            || win.shadow_smoke
                            || win.shadow_bench)
                            && !normal_preview::ready()
                        {
                            win.smoke_error =
                                Some("Lighting shader could not be initialized".into());
                        }
                        PostMessageW(hwnd, 0x8001, 0, 0);
                    }
                }
            }
        });
        EndPaint(hwnd, &paint);
        return 0;
    }
    let handled = WINDOW.with(|cell| {
        let Ok(mut slot) = cell.try_borrow_mut() else {
            return false;
        };
        let Some(win) = slot.as_mut() else {
            return false;
        };
        let e = &mut win.editor;
        if !e.player_mode && heightmap_modal_input(hwnd, e, msg, wp, lp) {
            return true;
        }
        if msg == MOVE {
            if let Some(WorkspaceDrag {
                offset: (dx, dy), ..
            }) = win.workspace_drag
            {
                let (x, y) = xy(lp);
                let (w, h) = dimensions(hwnd);
                let geometry = e.dock.geometry_in(w, h);
                let bounds = crate::editor_chrome::workspace_panel(
                    e.workspace,
                    geometry.viewport_x,
                    geometry.viewport_width,
                    h,
                );
                e.workspace_positions[e.workspace as usize] =
                    Some((x - bounds.x - dx, y - bounds.y - dy));
                invalidate(hwnd);
                return true;
            }
        }
        if msg == MOVE && !e.player_mode {
            let (x, y) = xy(lp);
            let (w, _) = dimensions(hwnd);
            let hover = crate::editor_chrome::hover_at(x, y, w, e.open_menu);
            if hover != e.chrome_hover {
                e.chrome_hover = hover;
                e.menu_selected = None;
                if let Some(crate::editor_chrome::Hover::Menu(menu)) = hover {
                    if e.open_menu.is_some() {
                        e.open_menu = Some(menu);
                    }
                }
                invalidate(hwnd);
            }
        }
        if !e.player_mode && (msg == KEY || msg == 0x0104) {
            use crate::editor_chrome::{SettingsPage, MENUS};
            if wp == 121 && e.settings.page == SettingsPage::Closed && e.color_picker.is_none() {
                if lp & (1 << 30) == 0 {
                    e.palette = None;
                    e.open_menu = if e.open_menu.is_some() { None } else { Some(0) };
                    e.menu_selected = e.open_menu.map(|_| 0);
                    e.chrome_hover = None;
                    invalidate(hwnd);
                }
                return true;
            }
            if let Some(menu) = e.open_menu {
                let count = MENUS[menu].1.len();
                match wp {
                    37 | 39 => {
                        e.open_menu = Some(if wp == 37 {
                            (menu + MENUS.len() - 1) % MENUS.len()
                        } else {
                            (menu + 1) % MENUS.len()
                        });
                        e.menu_selected = Some(0);
                    }
                    38 | 40 => {
                        let row = e.menu_selected.unwrap_or(0);
                        e.menu_selected = Some(if wp == 38 {
                            (row + count - 1) % count
                        } else {
                            (row + 1) % count
                        });
                    }
                    13 => {
                        let action = MENUS[menu].1[e.menu_selected.unwrap_or(0)].action;
                        e.open_menu = None;
                        e.menu_selected = None;
                        chrome_action(hwnd, e, action);
                    }
                    27 => {
                        e.open_menu = None;
                        e.menu_selected = None;
                    }
                    _ => return true,
                }
                e.chrome_hover = None;
                invalidate(hwnd);
                return true;
            }
            if (e.color_picker.is_some() || e.settings.page != SettingsPage::Closed) && wp != 27 {
                return true;
            }
        }
        if msg == 0x0105 && wp == 121 {
            return true;
        }
        if (msg == CHAR || msg == 0x0106)
            && (e.open_menu.is_some()
                || e.color_picker.is_some()
                || e.settings.page != crate::editor_chrome::SettingsPage::Closed)
        {
            return true;
        }
        if e.color_picker.is_some() && msg == MOVE && GetKeyState(1) < 0 {
            let (x, y) = xy(lp);
            let (w, h) = dimensions(hwnd);
            picker_update(e, x, y, w, h);
            invalidate(hwnd);
            return true;
        }
        if msg == KEY
            && wp == 27
            && (e.color_picker.is_some()
                || e.open_menu.is_some()
                || e.settings.page != crate::editor_chrome::SettingsPage::Closed)
        {
            e.color_picker = None;
            e.open_menu = None;
            e.settings.page = crate::editor_chrome::SettingsPage::Closed;
            invalidate(hwnd);
            return true;
        }
        if e.character_preview.is_some() {
            if e.character_preview
                .as_ref()
                .unwrap()
                .event_input()
                .is_some()
                && (msg == KEY || msg == CHAR || msg == DOWN || msg == UP)
            {
                let preview = e.character_preview.as_mut().unwrap();
                if msg == CHAR {
                    preview.type_event_char(wp as u16);
                } else if msg == KEY && (wp == 13 || wp == 27) {
                    if let Err(error) = preview.finish_event_input(wp == 13) {
                        preview.view.status = error;
                        alert(hwnd, &preview.view.status);
                    }
                }
                invalidate(hwnd);
                return true;
            }
            if msg == CAPTURE_CHANGED {
                e.character_preview.as_mut().unwrap().scrubbing = false;
                return true;
            }
            if msg == MOVE || msg == UP {
                let preview = e.character_preview.as_mut().unwrap();
                if preview.scrubbing {
                    let (w, _) = dimensions(hwnd);
                    let (x, _) = xy(lp);
                    let fraction = crate::character_preview::timeline_drag_fraction(w, x);
                    if let Err(error) = preview.seek(fraction * preview.timeline().1) {
                        preview.view.status = error;
                    }
                    if msg == UP {
                        preview.scrubbing = false;
                        ReleaseCapture();
                    }
                    invalidate(hwnd);
                    return true;
                }
            }
            if msg == DOWN {
                let (w, _) = dimensions(hwnd);
                let (x, y) = xy(lp);
                match e.character_preview.as_mut().unwrap().pick_face(w, x, y) {
                    Ok(true) => {
                        KillTimer(hwnd, 6);
                        invalidate(hwnd);
                        return true;
                    }
                    Ok(false) => {}
                    Err(error) => {
                        e.character_preview.as_mut().unwrap().view.status = error;
                        invalidate(hwnd);
                        return true;
                    }
                }
                let (w, h) = dimensions(hwnd);
                let (x, y) = xy(lp);
                if crate::character_preview::smooth_rotation_control_at(x, y) {
                    KillTimer(hwnd, 6);
                    let preview = e.character_preview.as_mut().unwrap();
                    match preview.smooth_joint_rotation() {
                        Ok(()) => preview.set_file_notice("Rotation tangents smoothed"),
                        Err(error) => {
                            preview.view.status = error;
                            alert(hwnd, &preview.view.status);
                        }
                    }
                    invalidate(hwnd);
                    return true;
                }
                if crate::character_preview::interpolation_control_at(x, y) {
                    KillTimer(hwnd, 6);
                    let preview = e.character_preview.as_mut().unwrap();
                    match preview.cycle_joint_interpolation() {
                        Ok(()) => preview.set_file_notice("Interpolation changed"),
                        Err(error) => {
                            preview.view.status = error;
                            alert(hwnd, &preview.view.status);
                        }
                    }
                    invalidate(hwnd);
                    return true;
                }
                if let Some(action) = crate::character_preview::joint_key_control_at(x, y) {
                    KillTimer(hwnd, 6);
                    let preview = e.character_preview.as_mut().unwrap();
                    match preview.joint_key_control(action) {
                        Ok(()) => preview.set_file_notice("Rotation key edited"),
                        Err(error) => {
                            preview.view.status = error;
                            alert(hwnd, &preview.view.status);
                        }
                    }
                    invalidate(hwnd);
                    return true;
                }
                if crate::character_preview::key_joint_control_at(x, y) {
                    KillTimer(hwnd, 6);
                    let preview = e.character_preview.as_mut().unwrap();
                    match preview.key_selected_joint() {
                        Ok(()) => preview.set_file_notice("Keyed take created"),
                        Err(error) => {
                            preview.view.status = error;
                            alert(hwnd, &preview.view.status);
                        }
                    }
                    invalidate(hwnd);
                    return true;
                }
                if crate::character_preview::event_log_control_at(x, y) {
                    e.character_preview.as_mut().unwrap().toggle_event_log();
                    invalidate(hwnd);
                    return true;
                }
                match e
                    .character_preview
                    .as_mut()
                    .unwrap()
                    .pick_joint_key_marker(w, h, x, y)
                {
                    Ok(false) => {}
                    Ok(true) => {
                        KillTimer(hwnd, 6);
                        invalidate(hwnd);
                        return true;
                    }
                    Err(error) => {
                        e.character_preview.as_mut().unwrap().view.status = error;
                        invalidate(hwnd);
                        return true;
                    }
                }
                let picked = e
                    .character_preview
                    .as_mut()
                    .unwrap()
                    .pick_event_marker(w, h, x, y);
                match picked {
                    Ok(false) => {}
                    Ok(true) => {
                        KillTimer(hwnd, 6);
                        invalidate(hwnd);
                        return true;
                    }
                    Err(error) => {
                        KillTimer(hwnd, 6);
                        e.character_preview.as_mut().unwrap().view.status = error;
                        invalidate(hwnd);
                        return true;
                    }
                }
                if let Some(action) = crate::character_preview::event_file_control_at(w, h, x, y) {
                    let preview = e.character_preview.as_mut().unwrap();
                    if action >= 2 {
                        KillTimer(hwnd, 6);
                        let result = if action == 2 {
                            preview.begin_event_rename()
                        } else {
                            preview.move_event_to_playhead()
                        };
                        if let Err(error) = result {
                            preview.view.status = error;
                            alert(hwnd, &preview.view.status);
                        }
                    } else {
                        character_events_dialog(hwnd, preview, action == 0);
                    }
                    invalidate(hwnd);
                    return true;
                }
                if let Some(action) = crate::character_preview::event_control_at(w, h, x, y) {
                    let preview = e.character_preview.as_mut().unwrap();
                    KillTimer(hwnd, 6);
                    if let Err(error) = preview.event_action(action) {
                        preview.view.status = error;
                        alert(hwnd, &preview.view.status);
                    }
                    invalidate(hwnd);
                    return true;
                }
                if let Some(action) = crate::character_preview::loop_control_at(w, h, x, y) {
                    let preview = e.character_preview.as_mut().unwrap();
                    if let Err(error) = preview.loop_action(action) {
                        preview.view.status = error;
                    }
                    invalidate(hwnd);
                    return true;
                }
                if crate::character_preview::take_picker_toggle_at(x, y) {
                    KillTimer(hwnd, 6);
                    e.character_preview.as_mut().unwrap().toggle_take_picker();
                    invalidate(hwnd);
                    return true;
                }
                match e.character_preview.as_mut().unwrap().pick_take(w, x, y) {
                    Ok(true) => {
                        KillTimer(hwnd, 6);
                        invalidate(hwnd);
                        return true;
                    }
                    Ok(false) => e.character_preview.as_mut().unwrap().dismiss_take_picker(),
                    Err(error) => {
                        e.character_preview.as_mut().unwrap().view.status = error;
                        invalidate(hwnd);
                        return true;
                    }
                }
                if crate::character_preview::animation_rename_at(w, h, x, y) {
                    KillTimer(hwnd, 6);
                    let preview = e.character_preview.as_mut().unwrap();
                    if let Err(error) = preview.begin_take_rename() {
                        preview.view.status = error;
                        alert(hwnd, &preview.view.status);
                    }
                    invalidate(hwnd);
                    return true;
                }
                if crate::character_preview::animation_duplicate_at(w, h, x, y) {
                    KillTimer(hwnd, 6);
                    let preview = e.character_preview.as_mut().unwrap();
                    match preview.duplicate_take() {
                        Ok(()) => preview.set_file_notice("Take copied"),
                        Err(error) => {
                            preview.view.status = error;
                            alert(hwnd, &preview.view.status);
                        }
                    }
                    invalidate(hwnd);
                    return true;
                }
                if crate::character_preview::animation_remove_at(w, h, x, y) {
                    let preview = e.character_preview.as_mut().unwrap();
                    match preview.remove_session_take() {
                        Ok(()) => {
                            preview.set_file_notice("Clip removed");
                            preview.view.status = "Session clip removed".into();
                        }
                        Err(error) => preview.view.status = error,
                    }
                    invalidate(hwnd);
                    return true;
                }
                if crate::character_preview::animation_import_at(w, h, x, y) {
                    character_animation_import(hwnd, e.character_preview.as_mut().unwrap());
                    invalidate(hwnd);
                    return true;
                }
                if crate::character_preview::animation_retarget_at(w, h, x, y) {
                    character_animation_retarget(
                        hwnd,
                        e.character_preview.as_mut().unwrap(),
                        false,
                        None,
                    );
                    invalidate(hwnd);
                    return true;
                }
                if crate::character_preview::animation_retarget_root_at(w, h, x, y) {
                    character_animation_retarget(
                        hwnd,
                        e.character_preview.as_mut().unwrap(),
                        true,
                        None,
                    );
                    invalidate(hwnd);
                    return true;
                }
                if crate::character_preview::animation_retarget_map_at(w, h, x, y) {
                    character_animation_retarget_map(hwnd, e.character_preview.as_mut().unwrap());
                    invalidate(hwnd);
                    return true;
                }
                if let Some(action) = crate::character_preview::take_file_control_at(w, h, x, y) {
                    character_take_dialog(hwnd, e.character_preview.as_mut().unwrap(), action == 0);
                    invalidate(hwnd);
                    return true;
                }
                if let Some(action) = crate::character_preview::morph_file_control_at(w, h, x, y) {
                    character_morph_dialog(
                        hwnd,
                        e.character_preview.as_mut().unwrap(),
                        action == 0,
                    );
                    invalidate(hwnd);
                    return true;
                }
                if crate::character_preview::face_key_at(w, h, x, y) {
                    KillTimer(hwnd, 6);
                    let preview = e.character_preview.as_mut().unwrap();
                    match preview.key_facial_expression() {
                        Ok(()) => preview.set_file_notice("Facial take created"),
                        Err(error) => {
                            preview.view.status = error;
                            alert(hwnd, &preview.view.status);
                        }
                    }
                    invalidate(hwnd);
                    return true;
                }
                if let Some(action) =
                    crate::character_preview::facial_expression_control_at(w, h, x, y)
                {
                    let preview = e.character_preview.as_mut().unwrap();
                    if action == 2 {
                        KillTimer(hwnd, 6);
                        preview.toggle_face_picker();
                    } else {
                        character_expression_dialog(hwnd, preview, action == 0);
                    }
                    invalidate(hwnd);
                    return true;
                }
                if crate::character_preview::animation_save_map_at(w, h, x, y) {
                    character_retarget_map_template(hwnd, e.character_preview.as_mut().unwrap());
                    invalidate(hwnd);
                    return true;
                }
                if crate::character_preview::animation_export_at(w, h, x, y) {
                    character_animation_export(hwnd, e.character_preview.as_mut().unwrap());
                    invalidate(hwnd);
                    return true;
                }
                if let Some(action) = crate::character_preview::offset_control_at(w, h, x, y) {
                    let preview = e.character_preview.as_mut().unwrap();
                    character_offsets_dialog(hwnd, preview, action == 0);
                    invalidate(hwnd);
                    return true;
                }
                if let Some(fraction) = crate::character_preview::timeline_fraction(w, h, x, y) {
                    let preview = e.character_preview.as_mut().unwrap();
                    preview.scrubbing = true;
                    SetCapture(hwnd);
                    let result = preview.seek(fraction * preview.timeline().1);
                    KillTimer(hwnd, 6);
                    if let Err(error) = result {
                        preview.view.status = error;
                    }
                    invalidate(hwnd);
                    return true;
                }
                if y < h - 200 {
                    let preview = e.character_preview.as_mut().unwrap();
                    if preview.pick_joint(e.camera, w, h, x, y) {
                        invalidate(hwnd);
                    }
                    return true;
                }
            }
            if msg == KEY {
                let preview = e.character_preview.as_mut().unwrap();
                match preview.take_picker_key(wp) {
                    Ok(true) => {
                        KillTimer(hwnd, 6);
                        invalidate(hwnd);
                        return true;
                    }
                    Ok(false) => {}
                    Err(error) => {
                        preview.view.status = error;
                        invalidate(hwnd);
                        return true;
                    }
                }
            }
            let action = if msg == KEY {
                Some(wp)
            } else if msg == DOWN {
                let (w, h) = dimensions(hwnd);
                let (x, y) = xy(lp);
                crate::character_preview::control_at(w, h, x, y)
                    .map(|i| [37, 32, 39, 27][i])
                    .or_else(|| {
                        crate::character_preview::transport_control_at(w, h, x, y)
                            .map(|i| [189, 187, 76, 188, 190][i])
                    })
                    .or_else(|| {
                        crate::character_preview::skeleton_control_at(w, h, x, y).then_some(66)
                    })
            } else {
                None
            };
            if let Some(action) = action {
                if action == 27 {
                    let preview = e.character_preview.take().unwrap();
                    if preview.scrubbing {
                        ReleaseCapture();
                    }
                    e.camera = preview.saved_camera;
                    e.status = "Character preview closed".into();
                    KillTimer(hwnd, 6);
                    if e.right_drag.take().is_some() {
                        ReleaseCapture();
                        KillTimer(hwnd, 1);
                    }
                } else if let Some(preview) = &mut e.character_preview {
                    match action {
                        83 | 79 if GetAsyncKeyState(17) < 0 && GetAsyncKeyState(16) < 0 => {
                            character_events_dialog(hwnd, preview, action == 83);
                        }
                        83 | 79 if GetAsyncKeyState(17) < 0 => {
                            character_offsets_dialog(hwnd, preview, action == 83);
                        }
                        90 | 89 if GetAsyncKeyState(17) < 0 => {
                            let result = if action == 90 {
                                preview.undo_joint_edit()
                            } else {
                                preview.redo_joint_edit()
                            };
                            if let Err(error) = result {
                                preview.view.status = error;
                            }
                        }
                        68 if GetAsyncKeyState(17) < 0 => {
                            KillTimer(hwnd, 6);
                            match preview.duplicate_selected_joint_key() {
                                Ok(()) => preview.set_file_notice("Rotation key duplicated"),
                                Err(error) => {
                                    preview.view.status = error;
                                    alert(hwnd, &preview.view.status);
                                }
                            }
                        }
                        88..=90 if preview.selected_joint().is_some() => {
                            let mut axis = [0.; 3];
                            axis[action - 88] = if GetAsyncKeyState(16) < 0 { -1. } else { 1. };
                            if let Err(error) = preview.rotate_selected(axis) {
                                preview.view.status = error;
                            }
                        }
                        82 if preview.selected_joint().is_some() => {
                            if let Err(error) = preview.reset_selected_joint() {
                                preview.view.status = error;
                            }
                        }
                        66 => {
                            if let Err(error) = preview.toggle_skeleton() {
                                preview.view.status = error;
                            }
                        }
                        73 | 79 | 85 => {
                            let control = match action {
                                73 => 0,
                                79 => 1,
                                _ => 2,
                            };
                            if let Err(error) = preview.loop_action(control) {
                                preview.view.status = error;
                            }
                        }
                        76 => preview.toggle_loop(),
                        86 => preview.toggle_event_log(),
                        84 => {
                            KillTimer(hwnd, 6);
                            match preview.key_selected_joint() {
                                Ok(()) => preview.set_file_notice("Keyed take created"),
                                Err(error) => {
                                    preview.view.status = error;
                                    alert(hwnd, &preview.view.status);
                                }
                            }
                        }
                        113 => {
                            KillTimer(hwnd, 6);
                            if let Err(error) = preview.begin_event_rename() {
                                preview.view.status = error;
                                alert(hwnd, &preview.view.status);
                            }
                        }
                        77 | 46 if GetAsyncKeyState(17) < 0 => {
                            KillTimer(hwnd, 6);
                            match preview.edit_selected_joint_key(action == 77) {
                                Ok(()) => preview.set_file_notice("Rotation key edited"),
                                Err(error) => {
                                    preview.view.status = error;
                                    alert(hwnd, &preview.view.status);
                                }
                            }
                        }
                        77 => {
                            KillTimer(hwnd, 6);
                            if let Err(error) = preview.move_event_to_playhead() {
                                preview.view.status = error;
                                alert(hwnd, &preview.view.status);
                            }
                        }
                        45 | 46 | 74 | 75 => {
                            KillTimer(hwnd, 6);
                            let control = match action {
                                45 => 0,
                                46 => 1,
                                74 => 2,
                                _ => 3,
                            };
                            if let Err(error) = preview.event_action(control) {
                                preview.view.status = error;
                                alert(hwnd, &preview.view.status);
                            }
                        }
                        35 | 36 => {
                            KillTimer(hwnd, 6);
                            if let Err(error) = preview.seek_endpoint(action == 35) {
                                preview.view.status = error;
                            }
                        }
                        219 | 221 => {
                            KillTimer(hwnd, 6);
                            if let Err(error) = preview.seek_loop_boundary(action == 221) {
                                preview.view.status = error;
                            }
                        }
                        187 | 107 | 189 | 109 => {
                            preview.change_speed(action == 187 || action == 107)
                        }
                        188 | 190 if GetAsyncKeyState(16) < 0 => {
                            KillTimer(hwnd, 6);
                            if let Err(error) = preview.seek_joint_key(action == 190) {
                                preview.view.status = error;
                            }
                        }
                        188 | 190 => {
                            let result = preview.step_frame(action == 190);
                            KillTimer(hwnd, 6);
                            if let Err(error) = result {
                                preview.view.status = error;
                            }
                        }
                        32 => {
                            preview.toggle();
                            if preview.playing {
                                SetTimer(hwnd, 6, 33, 0);
                            } else {
                                KillTimer(hwnd, 6);
                            }
                        }
                        37 | 39 => {
                            if let Err(error) = preview.change_take(action == 39) {
                                preview.playing = false;
                                KillTimer(hwnd, 6);
                                preview.view.status = error;
                            }
                        }
                        _ => {}
                    }
                }
                invalidate(hwnd);
                return true;
            }
            if msg == CHAR || msg == DOWN {
                return true;
            }
        }
        if e.world_preview.is_some() {
            if msg == KEY && wp == 27 {
                let preview = e.world_preview.take().unwrap();
                e.camera = preview.saved_camera;
                e.status = "World preview closed".into();
                if e.right_drag.take().is_some() {
                    ReleaseCapture();
                    KillTimer(hwnd, 1);
                }
                KillTimer(hwnd, 4);
                invalidate(hwnd);
                return true;
            }
            if msg == KEY || msg == CHAR || msg == DOWN {
                return true;
            }
        }
        if win.ui_capture && (e.play.as_ref().is_none_or(|play| play.paused()) || msg == KILL_FOCUS)
        {
            win.ui_capture = false;
            if let Some(play) = e.play.as_mut() {
                play.ui_input(gana_runtime::UiInput::CancelPointer);
            }
            ReleaseCapture();
        }
        if e.play.is_some() {
            if win.ui_capture && (msg == KILL_FOCUS || msg == CAPTURE_CHANGED) {
                win.ui_capture = false;
                if let Some(play) = e.play.as_mut() {
                    play.ui_input(gana_runtime::UiInput::CancelPointer);
                }
            }
            if msg == DOWN || (msg == UP && win.ui_capture) {
                let mouse_captured = win.mouse_look.as_ref().is_some_and(|m| m.captured());
                if !mouse_captured {
                    let (x, y) = xy(lp);
                    let (w, h) = dimensions(hwnd);
                    let geometry = e.dock.geometry_in(w, h);
                    let (left, top, width, height) = if e.player_mode {
                        (0, 0, w, h)
                    } else {
                        (
                            geometry.viewport_x,
                            TOP,
                            geometry.viewport_width,
                            h - TOP - BOTTOM,
                        )
                    };
                    let point = [(x - left) as f32, (y - top) as f32];
                    let inside = x >= left && x < left + width && y >= top && y < top + height;
                    if let Some(play) = e.play.as_mut() {
                        if msg == DOWN && inside {
                            if let Some(event) =
                                play.ui_input(gana_runtime::UiInput::PointerDown(point))
                            {
                                win.ui_capture = true;
                                SetCapture(hwnd);
                                e.status = format!("UI {event:?}");
                                invalidate(hwnd);
                                return true;
                            }
                        } else if msg == UP && win.ui_capture {
                            let event = play.ui_input(gana_runtime::UiInput::PointerUp(point));
                            win.ui_capture = false;
                            ReleaseCapture();
                            if let Some(event) = event {
                                e.status = format!("UI {event:?}");
                            }
                            invalidate(hwnd);
                            return true;
                        }
                    }
                }
            }
            if msg == KEY && lp & (1 << 30) == 0 && (wp == 9 || wp == 13) {
                let input = if wp == 9 {
                    gana_runtime::UiInput::FocusNext
                } else {
                    gana_runtime::UiInput::Activate
                };
                if let Some(event) = e.play.as_mut().and_then(|play| play.ui_input(input)) {
                    if let Some(mouse) = win.mouse_look.as_mut() {
                        mouse.release();
                    }
                    e.status = format!("UI {event:?}");
                    invalidate(hwnd);
                    return true;
                }
            }
            if e.player_mode {
                if let Some(mouse) = win.mouse_look.as_mut() {
                    if msg == DOWN && e.play.as_ref().is_some_and(|p| !p.paused()) {
                        mouse.capture(hwnd);
                        return true;
                    }
                    if msg == RIGHT_DOWN && mouse.captured() {
                        return true;
                    }
                    if msg == KILL_FOCUS || msg == CAPTURE_CHANGED {
                        mouse.release();
                    }
                }
            }
            if msg == DOWN && !e.player_mode {
                let (x, y) = xy(lp);
                if tooltip::hit(x, y)
                    .is_some_and(|i| tooltip::TOOLS[i].command == Some(Command::PlayScene))
                {
                    stop_scene_audio();
                    e.stop_play();
                    KillTimer(hwnd, 3);
                    if e.right_drag.take().is_some() {
                        ReleaseCapture();
                    }
                    invalidate(hwnd);
                }
            }
            if msg == DOWN || msg == WHEEL || msg == CHAR {
                return true;
            }
            if (msg == KEY || msg == KEY_UP) && wp == 69 {
                if let Some(play) = e.play.as_mut() {
                    if !play.paused() {
                        play.input().set_key(69, msg == KEY);
                    }
                }
                return true;
            }
            if msg == KEY {
                if lp & (1 << 30) == 0 {
                    match wp {
                        27 => {
                            if e.player_mode {
                                if let Some(mouse) = win.mouse_look.as_mut() {
                                    if mouse.captured() {
                                        mouse.release();
                                        return true;
                                    }
                                }
                                PostMessageW(hwnd, CLOSE, 0, 0);
                                return true;
                            }
                            stop_scene_audio();
                            e.stop_play();
                            KillTimer(hwnd, 3);
                            if e.right_drag.take().is_some() {
                                ReleaseCapture();
                            }
                        }
                        80 => {
                            if let Some(mouse) = win.mouse_look.as_mut() {
                                mouse.release();
                            }
                            e.toggle_play_pause();
                        }
                        190 => e.step_play(),
                        86 => e.toggle_play_camera(),
                        _ => {}
                    }
                }
                invalidate(hwnd);
                return true;
            }
            if msg == KILL_FOCUS && e.play.as_ref().is_some_and(|p| !p.paused()) {
                e.toggle_play_pause();
            }
        }
        if msg == KEY && wp == 27 && e.ui.dragging() {
            e.ui.end_drag(true);
            ReleaseCapture();
            e.status = "UI drag cancelled".into();
            invalidate(hwnd);
            return true;
        }
        if msg == KEY && e.ui.dragging() {
            return true;
        }
        match msg {
            PANEL_SYNC => {}
            PANEL_CLOSE => {
                e.commit_edit();
                if win.detached_smoke && win.painted {
                    if e.scene.objects.first().is_none_or(|o| o.name != "Z") {
                        win.smoke_error =
                            Some("Detached Inspector edit did not reach the scene".into());
                    }
                    PostMessageW(hwnd, 0x8001, 0, 0);
                }
                e.dock.join_inspector();
                e.dock.inspector_visible = true;
                e.dock.visible = true;
                e.status = "Inspector returned to dock".into();
            }
            SIZE => {
                e.window_maximized = wp == 2;
            }
            CLOSE => {
                if e.dependency_job.as_ref().is_some_and(|job| job.exporting()) {
                    e.status = "Wait for the dependency snapshot export to finish".into();
                    invalidate(hwnd);
                    return true;
                }
                if can_discard_project_registry(hwnd, e) && can_discard(hwnd, e) {
                    detached::close(win);
                    DestroyWindow(hwnd);
                }
                return true;
            }
            DOUBLE => {
                let (x, y) = xy(lp);
                let (w, h) = dimensions(hwnd);
                if let Some((crate::scene_outline::Item::Folder(id), _, _)) = outline_at(e, x, y, w, h) {
                    e.begin_edit(Field::SceneFolderName(id));
                    invalidate(hwnd);
                    return true;
                }
                let g = e.dock.geometry_in(w, h);
                if let Some(layout) = crate::browser::Layout::new(w, h, e.dock) {
                    if let Some(index) = layout.hit(x, y) {
                        let item =
                            crate::browser::page(e, e.browser.scroll * layout.columns + index, 1)
                                .0
                                .first()
                                .map(|v| v.0);
                        if let Some(crate::browser::Item::Mesh(_) | crate::browser::Item::Project(_) | crate::browser::Item::Paged(_)) = item {
                            browser_click(hwnd, e, x, y, w, h);
                            e.dock.float_inspector();
                        }
                        invalidate(hwnd);
                        return true;
                    }
                }
                if e.asset_view
                    && (if e.project_view {
                        e.project_registry.focused().is_some()
                    } else {
                        e.details.asset.is_some()
                    })
                    && e.dock.scene_visible
                    && g.panel_x
                        .is_some_and(|left| (left..left + g.panel_width).contains(&x))
                    && (112 + crate::editor::PANEL_SHIFT..256 + crate::editor::PANEL_SHIFT)
                        .contains(&y)
                {
                    e.dock.float_inspector();
                    invalidate(hwnd);
                }
                return true;
            }
            DOWN => {
                win.hover.clear();
                KillTimer(hwnd, 2);
                let (x, y) = xy(lp);
                let (w, h) = dimensions(hwnd);
                if !e.player_mode && e.palette.is_none() && e.parenting.is_none() && e.distance_source.is_none() {
                    let geometry = e.dock.geometry_in(w, h);
                    if e.dock.scene_split_at(geometry, x, y) {
                        win.scene_resize = Some(e.dock.scene_height);
                        SetCapture(hwnd);
                        return true;
                    }
                    let bottom = e.dock.bottom_pixels(h);
                    if bottom > 0
                        && (h - BOTTOM - bottom - 3..=h - BOTTOM - bottom + 3).contains(&y)
                    {
                        win.bottom_resize = Some(e.dock.bottom_height);
                        SetCapture(hwnd);
                        return true;
                    }
                    if browser_click(hwnd, e, x, y, w, h) {
                        return true;
                    }
                    let inspector_header = geometry.inspector_x.is_some_and(|left| {
                        (left + 8..left + geometry.panel_width - 28).contains(&x)
                            && (272 + crate::editor::PANEL_SHIFT + geometry.inspector_offset
                                ..298 + crate::editor::PANEL_SHIFT + geometry.inspector_offset)
                                .contains(&y)
                    });
                    if inspector_header
                        && (geometry.floating.is_none() || e.dock.inspector_bottom)
                        && crate::details::active(e)
                    {
                        let left = geometry.inspector_x.unwrap();
                        let top = 264 + geometry.inspector_offset;
                        win.inspector_drag = Some((e.dock, x, y, x - left, y - top));
                        SetCapture(hwnd);
                        return true;
                    }
                    if let Some(crate::details::Hit::Row(crate::details::Row::Property(
                        _,
                        _,
                        field,
                    ))) = crate::details::hit(e, e.dock.geometry_in(w, h), h, x, y)
                    {
                        if crate::details::numeric(field) {
                            e.commit_edit();
                            e.begin_edit(field);
                            if let Some(value) =
                                e.edit.as_ref().and_then(|v| v.text.parse::<f32>().ok())
                            {
                                win.value_drag = Some(ValueDrag {
                                    field,
                                    start_x: x,
                                    value,
                                    moved: false,
                                });
                                SetCapture(hwnd);
                                invalidate(hwnd);
                                return true;
                            }
                        }
                    }
                }
                if !e.player_mode && chrome_click(hwnd, e, x, y, w, h) {
                    return true;
                }
                if !e.player_mode
                    && !matches!(
                        e.workspace,
                        crate::editor_chrome::Workspace::Scene
                            | crate::editor_chrome::Workspace::Scripting
                    )
                    && e.play.is_none()
                {
                    let geometry = e.dock.geometry_in(w, h);
                    let panel = crate::editor_chrome::positioned_panel(
                        e,
                        geometry.viewport_x,
                        geometry.viewport_width,
                        h,
                    );
                    if panel.contains(x, y)
                        && y < panel.y + 34
                        && !(x >= panel.x + panel.width - 108)
                    {
                        win.workspace_drag = Some(WorkspaceDrag {
                            offset: (x - panel.x, y - panel.y),
                            original: e.workspace_positions[e.workspace as usize],
                        });
                        let bounds = crate::editor_chrome::workspace_panel(
                            e.workspace,
                            geometry.viewport_x,
                            geometry.viewport_width,
                            h,
                        );
                        e.workspace_positions[e.workspace as usize] =
                            Some((panel.x - bounds.x, panel.y - bounds.y));
                        e.workspace_dragging = true;
                        SetCapture(hwnd);
                        return true;
                    }
                }
                if !e.player_mode && workspace_click(hwnd, e, x, y, w, h) {
                    return true;
                }
                let geometry = e.dock.geometry_in(w, h);
                if e.ui.active
                    && e.palette.is_none()
                    && e.parenting.is_none() && e.distance_source.is_none()
                    && geometry.floating.is_none_or(|r| !r.contains(x, y))
                    && (geometry.viewport_x..geometry.viewport_x + geometry.viewport_width)
                        .contains(&x)
                    && (TOP..h - BOTTOM - e.dock.bottom_pixels(h)).contains(&y)
                {
                    e.commit_edit();
                    let point = [(x - geometry.viewport_x) as f32, (y - TOP) as f32];
                    if e.ui.begin_drag(point) {
                        SetCapture(hwnd);
                        e.status = format!("Selected UI node {} (drag to move)", e.ui.selected);
                        invalidate(hwnd);
                    } else if let Some(id) = e.ui.select_at(point) {
                        e.status = format!("Selected UI node {id}");
                        invalidate(hwnd);
                    }
                    return true;
                }
                if let Some(r) = geometry.floating.filter(|r| r.contains(x, y)) {
                    if e.palette.is_none()
                        && e.parenting.is_none() && e.distance_source.is_none()
                        && y < r.y + 34
                        && (r.x + 12..r.x + 110).contains(&x)
                    {
                        e.commit_edit();
                        win.float_drag = Some((e.dock.floating.unwrap(), x - r.x, y - r.y));
                        SetCapture(hwnd);
                    } else {
                        click(hwnd, e, x, y, w, h);
                    }
                } else if let Some(side) = dock::divider_side_at(x, y, geometry, h)
                    .filter(|_| e.palette.is_none() && e.parenting.is_none() && e.distance_source.is_none())
                {
                    e.commit_edit();
                    win.dock_resize = Some((e.dock.width, side));
                    e.status = "Resize panel dock".into();
                    SetCapture(hwnd);
                } else if e.palette.is_none()
                    && e.parenting.is_none() && e.distance_source.is_none()
                    && e.dock.scene_visible
                    && dock::grip_at(x, y, e.dock.geometry_in(w, h))
                {
                    e.commit_edit();
                    win.dock_drag = Some(e.dock.side);
                    e.status = "Drag the dock to either side".into();
                    SetCapture(hwnd);
                } else if e.graph.active
                    && e.palette.is_none()
                    && e.parenting.is_none() && e.distance_source.is_none()
                    && (geometry.viewport_x..geometry.viewport_x + geometry.viewport_width)
                        .contains(&x)
                    && (TOP..h - BOTTOM - e.dock.bottom_pixels(h)).contains(&y)
                {
                    e.status = e
                        .graph
                        .click([(x - geometry.viewport_x) as f32, (y - TOP) as f32]);
                    if e.graph.dragging() {
                        SetCapture(hwnd);
                    }
                } else if e.terrain_path.is_some()
                    && e.palette.is_none()
                    && e.parenting.is_none() && e.distance_source.is_none()
                    && x >= geometry.viewport_x
                    && x < geometry.viewport_x + geometry.viewport_width
                    && y >= TOP
                    && y < h - BOTTOM - e.dock.bottom_pixels(h)
                {
                    e.add_path_point(
                        ((x - geometry.viewport_x) as f32, (y - TOP) as f32),
                        geometry.viewport_width as f32,
                        e.dock.viewport_height(h) as f32,
                    );
                } else if e.terrain_brush.is_some()
                    && e.palette.is_none()
                    && e.parenting.is_none() && e.distance_source.is_none()
                    && x >= geometry.viewport_x
                    && x < geometry.viewport_x + geometry.viewport_width
                    && y >= TOP
                    && y < h - BOTTOM - e.dock.bottom_pixels(h)
                {
                    let changed = e.sculpt_terrain(
                        ((x - geometry.viewport_x) as f32, (y - TOP) as f32),
                        geometry.viewport_width as f32,
                        e.dock.viewport_height(h) as f32,
                        true,
                    );
                    win.terrain_stroke = Some((x, y, Instant::now(), changed));
                    SetCapture(hwnd);
                } else {
                    let member = if !e.player_mode && e.palette.is_none() && e.parenting.is_none()
                        && e.distance_source.is_none() && e.folder_move.is_none() {
                        outline_at(e, x, y, w, h).and_then(|(item, _, _)| crate::scene_outline::Member::from_item(&e.scene, item))
                    } else { None };
                    click(hwnd, e, x, y, w, h);
                    if let Some(member) = member {
                        win.outline_drag = Some((member, x, y, false));
                        SetCapture(hwnd);
                    }
                }
            }
            UP => {
                if let Some((member, _, _, moved)) = win.outline_drag.take() {
                    let (x, y) = xy(lp);
                    let (w, h) = dimensions(hwnd);
                    if moved {
                        if let Some((crate::scene_outline::Item::Folder(id), _, _)) = outline_at(e, x, y, w, h) {
                            e.folder_move = Some(member);
                            e.finish_folder_move(id);
                        }
                    }
                    e.outline_drop = None;
                    ReleaseCapture();
                    invalidate(hwnd);
                    return true;
                }
                if let Some((original, sx, sy, _, _)) = win.inspector_drag.take() {
                    let (x, y) = xy(lp);
                    if (x - sx).abs() + (y - sy).abs() >= 4 {
                        let (w, h) = dimensions(hwnd);
                        if y >= h - BOTTOM - e.dock.bottom_pixels(h).max(32) {
                            e.dock.dock_bottom();
                        } else if x < e.dock.width || x >= w - e.dock.width {
                            e.dock.dock_inspector(dock::side_at(x, w));
                        }
                    } else {
                        e.dock = original;
                    }
                    ReleaseCapture();
                    invalidate(hwnd);
                    return true;
                }
                if win.scene_resize.take().is_some() {
                    ReleaseCapture();
                    invalidate(hwnd);
                    return true;
                }
                if win.bottom_resize.take().is_some() {
                    ReleaseCapture();
                    invalidate(hwnd);
                    return true;
                }
                if let Some(drag) = win.value_drag.take() {
                    if drag.moved {
                        e.commit_edit();
                    }
                    ReleaseCapture();
                    invalidate(hwnd);
                    return true;
                }
                if win.workspace_drag.take().is_some() {
                    e.workspace_dragging = false;
                    ReleaseCapture();
                    invalidate(hwnd);
                    return true;
                }
                if e.ui.dragging() {
                    e.ui.end_drag(false);
                    ReleaseCapture();
                    e.status = "UI node moved".into();
                }
                if e.graph.dragging() {
                    e.graph.end_drag();
                    ReleaseCapture();
                }
                if win.terrain_stroke.take().is_some() {
                    ReleaseCapture();
                }
                if win.float_drag.take().is_some() {
                    e.status = "Floating inspector moved".into();
                    ReleaseCapture();
                }
                if win.dock_resize.take().is_some() {
                    e.status = "Panel width changed".into();
                    ReleaseCapture();
                }
                if win.dock_drag.take().is_some() {
                    let (x, _) = xy(lp);
                    let (w, _) = dimensions(hwnd);
                    e.dock.move_to(dock::side_at(x, w));
                    e.status = "Panel dock moved".into();
                    ReleaseCapture();
                }
                if e.drag.is_some() {
                    e.finish_gizmo(false);
                    ReleaseCapture();
                }
            }
            RIGHT_DOWN => {
                if e.graph.active {
                    return true;
                }
                let (w, h) = dimensions(hwnd);
                let (x, y) = xy(lp);
                if e.dock
                    .geometry_in(w, h)
                    .floating
                    .is_some_and(|r| r.contains(x, y))
                {
                    return true;
                }
                win.hover.clear();
                KillTimer(hwnd, 2);
                e.commit_edit();
                e.right_drag = Some(xy(lp));
                win.tick = Instant::now();
                SetCapture(hwnd);
                if e.play.is_none() {
                    SetTimer(hwnd, 1, 16, 0);
                }
            }
            RIGHT_UP => {
                e.right_drag = None;
                KillTimer(hwnd, 1);
                ReleaseCapture();
            }
            MOVE => {
                let (x, y) = xy(lp);
                let (w, h) = dimensions(hwnd);
                if let Some((member, sx, sy, moved)) = win.outline_drag {
                    let moved = moved || (x - sx).abs() + (y - sy).abs() >= 5;
                    win.outline_drag = Some((member, sx, sy, moved));
                    if moved {
                        e.outline_drop = match outline_at(e, x, y, w, h) {
                            Some((crate::scene_outline::Item::Folder(id), _, _)) => Some(id),
                            _ => None,
                        };
                        e.status = "Drop on a scene folder".into();
                        invalidate(hwnd);
                    }
                    return true;
                }
                if let Some((_, sx, sy, dx, dy)) = win.inspector_drag {
                    if (x - sx).abs() + (y - sy).abs() >= 4 {
                        if e.dock.floating.is_none() {
                            e.dock.float_inspector();
                        }
                        e.dock.move_float(x - dx, y - dy, w, h);
                        invalidate(hwnd);
                    }
                    return true;
                }
                if win.scene_resize.is_some() {
                    e.dock.scene_height = (y - 102).clamp(120, 500);
                    SetCursor(LoadCursorW(0, 32645usize as *const u16));
                    invalidate(hwnd);
                    return true;
                }
                if win.bottom_resize.is_some() {
                    e.dock.bottom_height = (h - BOTTOM - y).clamp(74, 500);
                    SetCursor(LoadCursorW(0, 32645usize as *const u16));
                    invalidate(hwnd);
                    return true;
                }
                if let Some(drag) = win.value_drag.as_mut() {
                    let pixels = x - drag.start_x;
                    if pixels.abs() >= 3 || drag.moved {
                        drag.moved = true;
                        if let Some(edit) = e.edit.as_mut().filter(|v| v.field == drag.field) {
                            edit.text = format!(
                                "{:.3}",
                                crate::details::drag_value(
                                    drag.value,
                                    pixels,
                                    drag.field,
                                    GetAsyncKeyState(0x10) < 0
                                )
                            );
                            edit.replace = false;
                        }
                        invalidate(hwnd);
                    }
                    let _ = y;
                    return true;
                }
                if e.ui.dragging() {
                    let geometry = e.dock.geometry_in(w, h);
                    e.ui.drag_to([(x - geometry.viewport_x) as f32, (y - TOP) as f32]);
                    invalidate(hwnd);
                    return true;
                }
                if e.graph.dragging() {
                    let geometry = e.dock.geometry_in(w, h);
                    e.graph
                        .move_pointer([(x - geometry.viewport_x) as f32, (y - TOP) as f32]);
                    invalidate(hwnd);
                    return true;
                }
                if let Some((_, dx, dy)) = win.float_drag {
                    e.dock.move_float(x - dx, y - dy, w, h);
                    invalidate(hwnd);
                    return true;
                }
                if let Some((_, side)) = win.dock_resize {
                    SetCursor(LoadCursorW(0, 32644usize as *const u16));
                    e.dock.resize(x, w, side);
                    invalidate(hwnd);
                    return true;
                }
                if win.dock_drag.is_some() {
                    win.dock_drag = Some(dock::side_at(x, w));
                    invalidate(hwnd);
                    return true;
                }
                let detail_hit = crate::details::hit(e, e.dock.geometry_in(w, h), h, x, y);
                let numeric_field = matches!(detail_hit,
                    Some(crate::details::Hit::Row(crate::details::Row::Property(_, _, field))) if crate::details::numeric(field));
                let detail_action = matches!(detail_hit, Some(crate::details::Hit::Row(
                    crate::details::Row::Action(..) | crate::details::Row::Section(..))));
                let divider = !e
                    .dock
                    .geometry_in(w, h)
                    .floating
                    .is_some_and(|r| r.contains(x, y))
                    && dock::divider_at(x, y, e.dock.geometry_in(w, h), h);
                let cursor = if numeric_field || divider {
                    32644
                } else if detail_action {
                    32649
                } else {
                    32512
                };
                SetCursor(LoadCursorW(0, cursor as *const u16));
                let target = tooltip::target_at(x, y, w, h, e);
                if win.hover.update(target) {
                    KillTimer(hwnd, 2);
                    if target.is_some() {
                        let mut track = TrackMouse {
                            size: std::mem::size_of::<TrackMouse>() as u32,
                            flags: 2,
                            hwnd,
                            hover_time: 0,
                        };
                        TrackMouseEvent(&mut track);
                        SetTimer(hwnd, 2, 650, 0);
                    }
                    invalidate(hwnd);
                }
                if e.drag.is_some() {
                    e.drag_gizmo((
                        (x - e.dock.geometry_in(w, h).viewport_x) as f32,
                        (y - TOP) as f32,
                    ));
                }
                if let Some((ox, oy)) = e.right_drag {
                    e.camera.yaw -= (x - ox) as f32 * 0.005;
                    e.camera.pitch = (e.camera.pitch - (y - oy) as f32 * 0.005).clamp(-1.5, 1.5);
                    e.right_drag = Some((x, y));
                    if e.play.is_some() {
                        e.update_play_camera();
                    }
                }
                if e.terrain_brush.is_some() {
                    let mut track = TrackMouse {
                        size: std::mem::size_of::<TrackMouse>() as u32,
                        flags: 2,
                        hwnd,
                        hover_time: 0,
                    };
                    TrackMouseEvent(&mut track);
                    let geometry = e.dock.geometry_in(w, h);
                    let inside = x >= geometry.viewport_x
                        && x < geometry.viewport_x + geometry.viewport_width
                        && y >= TOP
                        && y < h - BOTTOM - e.dock.bottom_pixels(h)
                        && !(e.workspace == crate::editor_chrome::Workspace::Terrain
                            && crate::editor_chrome::positioned_panel(
                                e,
                                geometry.viewport_x,
                                geometry.viewport_width,
                                h,
                            )
                            .contains(x, y));
                    e.terrain_hover = if inside && e.right_drag.is_none() {
                        e.terrain_hit(
                            ((x - geometry.viewport_x) as f32, (y - TOP) as f32),
                            geometry.viewport_width as f32,
                            e.dock.viewport_height(h) as f32,
                        )
                    } else {
                        None
                    };
                    if let Some((lx, ly, time, changed)) = win.terrain_stroke {
                        if inside
                            && time.elapsed().as_millis() >= 50
                            && (x - lx).abs() + (y - ly).abs() >= 3
                        {
                            let applied = e.sculpt_terrain(
                                ((x - geometry.viewport_x) as f32, (y - TOP) as f32),
                                geometry.viewport_width as f32,
                                e.dock.viewport_height(h) as f32,
                                !changed,
                            );
                            win.terrain_stroke = Some((x, y, Instant::now(), changed || applied));
                        }
                    }
                    invalidate(hwnd);
                }
                if e.drag.is_none() && e.right_drag.is_none() {
                    return true;
                }
            }
            MOUSE_LEAVE => {
                win.hover.clear();
                e.chrome_hover = None;
                e.terrain_hover = None;
                KillTimer(hwnd, 2);
            }
            TIMER if wp == 2 => {
                KillTimer(hwnd, 2);
                let mut point = Point::default();
                if GetCursorPos(&mut point) != 0 && ScreenToClient(hwnd, &mut point) != 0 {
                    let (w, h) = dimensions(hwnd);
                    win.hover
                        .reveal(tooltip::target_at(point.x, point.y, w, h, e));
                } else {
                    win.hover.clear();
                }
            }
            CAPTURE_CHANGED | KILL_FOCUS => {
                if win.value_drag.take().is_some() {
                    e.edit = None;
                }
                if let Some(WorkspaceDrag { original, .. }) = win.workspace_drag.take() {
                    e.workspace_dragging = false;
                    e.workspace_positions[e.workspace as usize] = original;
                }
                e.ui.end_drag(true);
                e.graph.end_drag();
                win.terrain_stroke = None;
                if let Some((original, _, _)) = win.float_drag.take() {
                    e.dock.floating = Some(original);
                }
                if let Some((original, ..)) = win.inspector_drag.take() {
                    e.dock = original;
                }
                if let Some(height) = win.scene_resize.take() {
                    e.dock.scene_height = height;
                }
                if let Some(height) = win.bottom_resize.take() {
                    e.dock.bottom_height = height;
                }
                if let Some((width, _)) = win.dock_resize.take() {
                    e.dock.width = width;
                }
                win.dock_drag = None;
                win.hover.clear();
                KillTimer(hwnd, 2);
                e.finish_gizmo(true);
                e.right_drag = None;
                KillTimer(hwnd, 1);
            }
            TIMER if wp == 13 => {
                if !e.player_mode && (e.adaptive_resolution || e.viewport_diagnostics) {
                    invalidate(hwnd);
                } else {
                    KillTimer(hwnd, 13);
                }
            }
            TIMER if wp == 12 => {
                if e.water_preview.as_ref().is_some_and(|p| !p.paused) {
                    e.advance_water_preview(0.033);
                    invalidate(hwnd);
                } else {
                    KillTimer(hwnd, 12);
                }
            }
            TIMER if wp == 10 => {
                poll_scene_reimport(hwnd, e);
            }
            TIMER if wp == 11 => {
                if !e.poll_hlod_bake() {
                    unsafe {
                        KillTimer(hwnd, 11);
                    }
                }
            }
            TIMER if wp == 9 => {
                poll_project_watch(hwnd, e);
            }
            TIMER if wp == 8 => {
                poll_project_index(hwnd, e);
            }
            TIMER if wp == 7 => {
                let finished =
                    AUDIO_PREVIEW.with(|slot| slot.borrow().as_ref().is_none_or(|p| p.finished()));
                if finished {
                    let result =
                        AUDIO_PREVIEW.with(|slot| slot.borrow_mut().take().map(|p| p.finish()));
                    KillTimer(hwnd, 7);
                    e.status = match result {
                        Some(Err(error)) => format!("Audio preview failed: {error}"),
                        _ => "Audio preview finished".into(),
                    };
                }
            }
            TIMER if wp == 5 => {
                KillTimer(hwnd, 5);
            }
            TIMER if wp == 16 => {
                if e.paged_catalog.as_ref().is_some_and(|p| p.poll_search()) {
                    invalidate(hwnd);
                }
                if !e.paged_catalog.as_ref().is_some_and(|p| p.searching())
                    && !e.edit.as_ref().is_some_and(|edit| edit.field == Field::BrowserSearch)
                {
                    KillTimer(hwnd, 16);
                }
            }
            TIMER if wp == 17 => {
                if poll_dependency_job(hwnd, e) { invalidate(hwnd); }
            }
            TIMER if wp == 18 => {
                if poll_virtual_texture_job(hwnd, e) { invalidate(hwnd); }
            }
            TIMER if wp == 19 => {
                poll_heightmap_import(hwnd, e);
            }
            TIMER if wp == 20 => {
                if !e.poll_connected_erosion() {
                    KillTimer(hwnd, 20);
                }
                invalidate(hwnd);
            }
            TIMER if wp == 15 => {
                if !poll_project_scan(Some(hwnd), e) {
                    KillTimer(hwnd, 15);
                }
            }
            TIMER if wp == 14 => {
                if !render::vegetation_pending() {
                    KillTimer(hwnd, 14);
                }
            }
            TIMER if wp == 6 => {
                let Some(preview) = &mut e.character_preview else {
                    KillTimer(hwnd, 6);
                    return true;
                };
                match preview.tick_now() {
                    Ok(false) => return true,
                    Ok(true) => {
                        if !preview.playing {
                            KillTimer(hwnd, 6);
                        }
                    }
                    Err(error) => {
                        preview.playing = false;
                        preview.view.status = error;
                        KillTimer(hwnd, 6);
                    }
                }
            }
            TIMER if wp == 4 => {
                let Some(preview) = &mut e.world_preview else {
                    KillTimer(hwnd, 4);
                    return true;
                };
                match preview.update(e.camera) {
                    Ok(false) => return true,
                    Ok(true) => {}
                    Err(error) => {
                        preview.view.status = format!("World preview: {error} | Esc to close");
                    }
                }
            }
            TIMER if wp == 3 => {
                let now = Instant::now();
                let elapsed = e
                    .play_tick
                    .replace(now)
                    .map_or(0., |last| now.duration_since(last).as_secs_f64());
                let Some(play) = &mut e.play else {
                    stop_scene_audio();
                    KillTimer(hwnd, 3);
                    return true;
                };
                if play.paused() {
                    update_scene_audio(e, elapsed as f32);
                    return true;
                }
                for key in [65, 68, 87, 83, 32] {
                    play.input().set_key(key, GetAsyncKeyState(key as i32) < 0);
                }
                let result = play
                    .set_view_direction(e.camera.yaw, e.camera.pitch)
                    .and_then(|()| play.advance(elapsed));
                let simulation_seconds =
                    result.as_ref().map_or(0., |plan| plan.simulated_seconds());
                if let Err(error) = result {
                    play.drain_trigger_events();
                    e.toggle_play_pause();
                    e.status = error;
                } else {
                    let events = play.drain_trigger_events();
                    let signals = play.drain_graph_signals();
                    let cinematic_events = play.drain_cinematic_events();
                    let (unhandled, dropped) = if e.player_mode {
                        play.scene_behaviors_mut().map_or_else(
                            || (Vec::new(), 0),
                            |runtime| runtime.service_standalone_actions(),
                        )
                    } else {
                        (Vec::new(), 0)
                    };
                    if let Some((entity, action)) = unhandled.first() {
                        e.status = format!("No player action handler for {entity}: {action}");
                    } else if dropped > 0 {
                        e.status = format!("Behavior events dropped: {dropped}");
                    } else if let Some(event) = events.last() {
                        e.status = format!(
                            "Trigger {}: {} object {}",
                            event.trigger,
                            if event.entered {
                                "entered by"
                            } else {
                                "exited by"
                            },
                            event.other
                        );
                    } else if let Some(signal) = signals.last() {
                        e.status = format!("Graph signal {signal}");
                    } else if let Some(event) = cinematic_events.last() {
                        e.status = format!("Cinematic marker | {}", event.name);
                    }
                }
                e.update_play_camera();
                if simulation_seconds > 0. && !e.play.as_ref().is_some_and(|p| p.paused()) {
                    e.advance_particles(simulation_seconds);
                }
                update_scene_audio(e, elapsed as f32);
            }
            TIMER if wp == 1 => {
                poll_prefabs(e, &mut win.prefab_files, &mut win.prefab_checked);
                let dt = win.tick.elapsed().as_secs_f32().min(0.05);
                win.tick = Instant::now();
                if e.camera_playback.is_some() {
                    e.advance_camera_playback(f64::from(dt));
                    invalidate(hwnd);
                    return true;
                }
                if e.particle_preview
                    .as_ref()
                    .is_some_and(|preview| !preview.paused)
                {
                    e.advance_particle_preview(f64::from(dt));
                    invalidate(hwnd);
                }
                if e.right_drag.is_some() {
                    let down = |k: i32| if GetAsyncKeyState(k) < 0 { 1. } else { 0. };
                    let v = V3(
                        down(68) - down(65),
                        down(69) - down(81),
                        down(87) - down(83),
                    );
                    if v.length() == 0. {
                        return true;
                    }
                    e.move_camera(v, dt, GetAsyncKeyState(0x10) < 0);
                } else {
                    return true;
                }
            }
            WHEEL => {
                let delta = ((wp >> 16) as u16 as i16) as f32 / 120.;
                let mut point = Point::default();
                GetCursorPos(&mut point);
                ScreenToClient(hwnd, &mut point);
                let (w, h) = dimensions(hwnd);
                let geometry = e.dock.geometry_in(w, h);
                if let Some(layout) = crate::browser::Layout::new(w, h, e.dock).filter(|l| {
                    point.y >= l.top && point.y < h - BOTTOM && point.x < e.dock.browser_width(w)
                }) {
                    let count = crate::browser::page(e, 0, 0).1;
                    let max = count.div_ceil(layout.columns).saturating_sub(layout.rows);
                    e.browser.scroll = (e.browser.scroll as i32 - delta.round() as i32)
                        .clamp(0, max as i32) as usize;
                    invalidate(hwnd);
                    return true;
                }
                if crate::details::active(e)
                    && geometry
                        .inspector_x
                        .is_some_and(|left| (left..left + geometry.panel_width).contains(&point.x))
                {
                    let (_, top, bottom) = crate::details::content_bounds(geometry, h);
                    if (top..bottom).contains(&point.y) {
                        let count = crate::details::rows(e).len();
                        let visible = ((bottom - top).max(0) / crate::details::ROW_HEIGHT) as usize;
                        e.details
                            .scroll_by(-(delta.round() as i32) * 3, count, visible);
                        invalidate(hwnd);
                        return true;
                    }
                }
                if geometry
                    .floating
                    .is_some_and(|r| r.contains(point.x, point.y))
                {
                    return true;
                }
                if geometry
                    .panel_x
                    .is_some_and(|left| (left..left + geometry.panel_width).contains(&point.x))
                    && e.dock.scene_visible
                    && point.y < 262 + crate::editor::PANEL_SHIFT
                {
                    if e.asset_view {
                        let count = e.asset_indices().count();
                        let max = count.saturating_sub(6);
                        e.asset_scroll = (e.asset_scroll as i32 - delta.round() as i32)
                            .clamp(0, max as i32) as usize;
                    } else {
                        let max = crate::scene_outline::rows(&e.scene, &e.outline_collapsed)
                            .len()
                            .saturating_sub(e.dock.scene_rows(geometry, h).max(1));
                        e.list_scroll = (e.list_scroll as i32 - delta.round() as i32)
                            .clamp(0, max as i32) as usize;
                    }
                } else if (geometry.viewport_x..geometry.viewport_x + geometry.viewport_width)
                    .contains(&point.x)
                {
                    if e.graph.active {
                        let axis = if key_down(0x10) { 0 } else { 1 };
                        e.graph.pan[axis] =
                            (e.graph.pan[axis] - delta * 64.).clamp(-10000., 10000.);
                    } else {
                        e.camera.position = e.camera.position + e.camera.forward() * delta * 1.5;
                    }
                }
            }
            KEY => {
                win.hover.clear();
                KillTimer(hwnd, 2);
                if wp == 27 {
                    if let Some(WorkspaceDrag { original, .. }) = win.workspace_drag.take() {
                        e.workspace_dragging = false;
                        e.workspace_positions[e.workspace as usize] = original;
                        ReleaseCapture();
                        invalidate(hwnd);
                        return true;
                    }
                    if let Some((original, _, _)) = win.float_drag.take() {
                        e.dock.floating = Some(original);
                        ReleaseCapture();
                        e.status = "Floating panel move cancelled".into();
                        invalidate(hwnd);
                        return true;
                    }
                    if let Some((width, _)) = win.dock_resize.take() {
                        e.dock.width = width;
                        ReleaseCapture();
                        e.status = "Panel resize cancelled".into();
                        invalidate(hwnd);
                        return true;
                    }
                }
                if wp == 27 && win.dock_drag.take().is_some() {
                    ReleaseCapture();
                    e.status = "Dock move cancelled".into();
                    invalidate(hwnd);
                    return true;
                }
                let ctrl = key_down(0x11);
                let shift = key_down(0x10);
                if e.distance_source.is_some() {
                    if wp == 27 {
                        e.distance_source = None;
                        e.status = "Distance limit selection cancelled".into();
                    } else {
                        return false;
                    }
                } else if e.parenting.is_some() {
                    if wp == 27 || wp == 80 {
                        e.parenting = None;
                        e.status = "Parenting cancelled".into();
                    } else {
                        return false;
                    }
                } else if let Some(palette) = &mut e.palette {
                    match wp {
                        38 => palette.step(-1),
                        40 => palette.step(1),
                        27 => e.palette = None,
                        13 => {
                            let command = palette.current();
                            e.palette = None;
                            if let Some(command) = command {
                                execute(hwnd, e, command);
                            }
                        }
                        _ => return false,
                    }
                } else if e.graph.value_edit.is_some() && e.graph.active {
                    match wp {
                        27 => {
                            e.graph.value_edit = None;
                            e.status = "Value edit cancelled".into();
                        }
                        13 => {
                            e.status = match e.graph.commit_value() {
                                Ok(()) => "Graph value updated".into(),
                                Err(error) => error,
                            };
                        }
                        8 => {
                            e.graph.value_backspace();
                            e.status = format!(
                                "Value: {}",
                                e.graph.value_edit.as_ref().map_or("", |v| v.text.as_str())
                            );
                        }
                        _ => return false,
                    }
                } else if ctrl && wp == 80 {
                    e.commit_edit();
                    e.palette = Some(Palette::default());
                } else if e.graph.active && ctrl && (wp == 90 || wp == 89) {
                    if wp == 89 || shift {
                        e.graph.redo();
                    } else {
                        e.graph.undo();
                    }
                } else if e.ui.active && e.edit.is_none() && ctrl && (wp == 90 || wp == 89) {
                    if wp == 89 || shift {
                        e.ui.redo();
                    } else {
                        e.ui.undo();
                    }
                } else if e.graph.active && !ctrl {
                    match wp {
                        27 if e.graph.pending.is_some() => {
                            e.graph.pending = None;
                        }
                        27 => {
                            e.graph.active = false;
                            e.graph.end_drag();
                        }
                        46 => {
                            e.graph.delete_selected();
                            e.status = "Selected node deleted".into();
                        }
                        187 | 189 => e.graph.adjust_selected(if wp == 187 { 1 } else { -1 }),
                        _ => return false,
                    }
                } else if e.terrain_path.is_some() && wp == 13 {
                    e.finish_terrain_path();
                } else if e.terrain_path.is_some() && wp == 27 {
                    e.cancel_terrain_path();
                } else if e.folder_move.is_some() && wp == 27 {
                    e.folder_move = None;
                    e.status = "Folder move cancelled".into();
                } else if e.edit.is_some() {
                    match wp {
                        13 => e.commit_edit(),
                        27 => e.edit = None,
                        _ => return false,
                    }
                } else if ctrl {
                    match wp {
                        78 => new_scene(hwnd, e),
                        79 => open(hwnd, e),
                        83 => {
                            save(hwnd, e, shift);
                        }
                        68 if shift => execute(hwnd, e, Command::TogglePanels),
                        68 => e.duplicate(),
                        73 => import_mesh(hwnd, e),
                        90 if shift => e.redo(),
                        90 => e.undo(),
                        89 => e.redo(),
                        _ => return false,
                    }
                } else {
                    match wp {
                        46 => e.delete(),
                        70 => e.focus(),
                        71 => e.toggle_snap(),
                        80 => e.begin_parent(),
                        49..=51 => {
                            e.terrain_brush = None;
                            e.vegetation_paint = None;
                            e.terrain_paint = None;
                            e.terrain_hover = None;
                            e.mode = match wp {
                                49 => Mode::Move,
                                50 => Mode::Rotate,
                                _ => Mode::Scale,
                            };
                        }
                        27 if e.parenting.take().is_some() => {
                            e.status = "Parenting cancelled".into()
                        }
                        27 if e.terrain_brush.take().is_some() => {
                            e.terrain_paint = None;
                            e.vegetation_paint = None;
                            e.terrain_hover = None;
                            e.status = "Terrain sculpt ended".into()
                        }
                        27 => e.finish_gizmo(true),
                        _ => return false,
                    }
                }
            }
            CHAR => {
                if let Some(ch) = crate::ui_text::decode_char(&mut win.pending_surrogate, wp as u16)
                {
                    if let Some(palette) = &mut e.palette {
                        palette.input(ch);
                    } else if e.graph.active && e.graph.value_edit.is_some() {
                        e.graph.value_char(ch);
                        e.status = format!(
                            "Value: {}",
                            e.graph.value_edit.as_ref().map_or("", |v| v.text.as_str())
                        );
                    } else {
                        e.edit_char(ch);
                    }
                }
            }
            _ => return false,
        }
        title(hwnd, e);
        detached::sync(win);
        true
    });
    if handled {
        invalidate(hwnd);
        0
    } else {
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

fn init_gl(hwnd: Handle) -> Result<(Handle, Handle, u32), String> {
    unsafe {
        let dc = GetDC(hwnd);
        if dc == 0 {
            return Err("Could not acquire window device context".into());
        }
        let mut p: PixelFormat = std::mem::zeroed();
        p.size = std::mem::size_of::<PixelFormat>() as u16;
        p.version = 1;
        p.flags = 0x25;
        p.pixel_type = 0;
        p.color_bits = 32;
        p.depth_bits = 24;
        p.stencil_bits = 8;
        let format = ChoosePixelFormat(dc, &p);
        if format == 0 || SetPixelFormat(dc, format, &p) == 0 {
            ReleaseDC(hwnd, dc);
            return Err("Could not set OpenGL pixel format".into());
        }
        let rc = wglCreateContext(dc);
        if rc == 0 || wglMakeCurrent(dc, rc) == 0 {
            if rc != 0 {
                wglDeleteContext(rc);
            }
            ReleaseDC(hwnd, dc);
            return Err("Could not create an OpenGL context".into());
        }
        let font = CreateFontW(
            -15,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            0,
            0,
            wide(if crate::ui_text::install_font() {
                "Inter"
            } else {
                "Arial"
            })
            .as_ptr(),
        );
        let mut base = 0;
        if font != 0 {
            let old = SelectObject(dc, font);
            base = glGenLists(96);
            if base != 0 && wglUseFontBitmapsW(dc, 32, 96, base) == 0 {
                glDeleteLists(base, 96);
                base = 0;
            }
            SelectObject(dc, old);
            DeleteObject(font);
        }
        if base == 0 {
            wglMakeCurrent(0, 0);
            wglDeleteContext(rc);
            ReleaseDC(hwnd, dc);
            return Err("Could not initialize editor text".into());
        }
        Ok((dc, rc, base))
    }
}
pub fn run() -> Result<(), String> {
    crate::occlusion::force_off(std::env::args().any(|a| a == "--no-occlusion"));
    if std::env::args().any(|arg| arg == "--player-package-smoke-test") {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let player = crate::player_export::player_executable(&executable)?;
        crate::player_export::smoke_launch(&player)?;
        println!("Exported player package smoke test passed");
        return Ok(());
    }
    if std::env::args().any(|arg| arg == "--audio-smoke-test") {
        let clip = gana_core::AudioClip::new(48_000, 1, vec![0.; 4_800])?;
        let preview = audio_output::AudioPreview::play(clip)?;
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while !preview.finished() && Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if !preview.finished() {
            return Err("Audio output timed out".into());
        }
        preview.finish()?;
        let clip = gana_core::AudioClip::new(48_000, 1, vec![0.; 4_800])?;
        let preview = audio_output::AudioPreview::play_with_settings(
            clip,
            gana_runtime::VoiceSettings {
                gain: 0.5,
                pitch: 2.,
                ..Default::default()
            },
        )?;
        while !preview.finished() && Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if !preview.finished() {
            return Err("Configured audio preview timed out".into());
        }
        preview.finish()?;
        let mut wav = b"RIFF".to_vec();
        wav.extend((36u32 + 9600).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(48_000u32.to_le_bytes());
        wav.extend(96_000u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(9600u32.to_le_bytes());
        wav.resize(wav.len() + 9600, 0);
        let scene_wav = wav.clone();
        let source = gana_assets::WavStream::new(std::io::Cursor::new(wav))?;
        let stream = gana_runtime::AudioStream::new(source, 1024, 4)?;
        let preview = audio_output::AudioPreview::play_stream(stream, Default::default())?;
        while !preview.finished() && Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if !preview.finished() {
            return Err("Streaming audio preview timed out".into());
        }
        preview.finish()?;
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "gana-scene-audio-smoke-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&root).map_err(|e| e.to_string())?;
        let result = (|| -> Result<(), String> {
            let path = root.join("silence.wav");
            std::fs::write(&path, scene_wav).map_err(|e| e.to_string())?;
            let reference = gana_assets::stage_scene_audio_stream(&path, &root)?;
            let mut scene = Scene::default();
            scene.objects.push(gana_core::SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Speaker".into(),
                transform: Default::default(),
            });
            scene.audio_clips.push(gana_core::SceneAudioClip {
                id: 2,
                clip: gana_core::AudioClip::from_stream(reference)?,
            });
            scene.audio_emitters.push(gana_core::AudioEmitter {
                object: 1,
                clip: 2,
                looping: true,
                ..Default::default()
            });
            let output = audio_output::SceneOutput::start_with_root(&scene, &root)?;
            std::thread::sleep(std::time::Duration::from_millis(100));
            output.check()?;
            drop(output);
            Ok(())
        })();
        let cleanup = std::fs::remove_dir_all(&root).map_err(|e| e.to_string());
        result?;
        cleanup?;
        println!("Audio output, configured preview and streamed scene smoke test passed");
        return Ok(());
    }

    let uniform_smoke = std::env::args().any(|a| a == "--uniform-smoke-test");
    let uniform_bench = std::env::args().any(|a| a == "--uniform-bench");
    let cascade_bench = std::env::args().any(|a| a == "--cascade-bench");
    let shadow_buffer_bench = std::env::args().any(|a| a == "--shadow-buffer-bench");
    let local_light_bench = std::env::args().any(|a| a == "--local-light-bench");
    let cube_instance_bench = std::env::args().any(|a| a == "--instancing-cube-bench");
    let instance_bench = local_light_bench
        || cube_instance_bench
        || uniform_bench
        || cascade_bench
        || shadow_buffer_bench
        || std::env::args().any(|a| a == "--instancing-bench");
    let unshadowed_instance_smoke =
        std::env::args().any(|a| a == "--instancing-unshadowed-smoke-test");
    let player_instancing_smoke = std::env::args().any(|a| a == "--player-instancing-smoke-test");
    let cube_instance_smoke = std::env::args().any(|a| a == "--instancing-cube-smoke-test");
    let shadow_buffer_smoke =
        std::env::args().any(|a| a == "--shadow-buffer-smoke-test") || cube_instance_smoke;
    let material_instance_smoke = std::env::args().any(|a| a == "--instancing-material-smoke-test");
    let instance_smoke = uniform_smoke
        || shadow_buffer_smoke
        || material_instance_smoke
        || cube_instance_smoke
        || unshadowed_instance_smoke
        || player_instancing_smoke
        || std::env::args().any(|a| a == "--instancing-smoke-test");
    let buffer_smoke = std::env::args().any(|a| a == "--buffer-smoke-test");
    let buffer_bench = std::env::args().any(|a| a == "--buffer-bench");
    let asset_smoke = std::env::args().any(|a| a == "--asset-smoke-test");
    let obj_smoke = std::env::args().any(|a| a == "--obj-smoke-test");
    let audio_zone_smoke = std::env::args().any(|a| a == "--audio-zone-smoke-test");
    let decal_alpha_smoke = std::env::args().any(|a| a == "--decal-alpha-smoke-test");
    let decal_smoke = std::env::args().any(|a| a == "--decal-smoke-test");
    let view_decal_smoke = std::env::args().any(|a| a == "--view-decal-smoke-test");
    let water_wave_smoke = std::env::args().any(|a| a == "--water-wave-smoke-test");
    let water_alpha_smoke = std::env::args().any(|a| a == "--water-alpha-smoke-test");
    let water_refraction_smoke = std::env::args().any(|a| a == "--water-refraction-smoke-test");
    let water_depth_smoke = std::env::args().any(|a| a == "--water-depth-smoke-test");
    let water_reflection_smoke = std::env::args().any(|a| a == "--water-reflection-smoke-test");
    let water_play_smoke = std::env::args().any(|a| a == "--water-play-smoke-test");
    let particle_sprite_smoke = std::env::args().any(|a| a == "--particle-sprite-smoke-test");
    let particle_preview_smoke = std::env::args().any(|a| a == "--particle-preview-smoke-test");
    let particle_smoke = std::env::args().any(|a| a == "--particle-smoke-test");
    let particle_inspector_smoke = std::env::args().any(|a| a == "--particle-inspector-smoke-test");
    let water_inspector_smoke = std::env::args().any(|a| a == "--water-inspector-smoke-test");
    let render_snapshot_smoke = std::env::args().any(|a| a == "--render-snapshot-smoke-test");
    let obj_surface_smoke = std::env::args().any(|a| a == "--obj-surface-smoke-test");
    let texture_smoke = std::env::args().any(|a| a == "--texture-smoke-test");
    let mip_smoke = std::env::args().any(|a| a == "--mip-stream-smoke-test");
    let normal_smoke = std::env::args().any(|a| a == "--normal-smoke-test");
    let metallic_roughness_smoke = std::env::args().any(|a| a == "--metallic-roughness-smoke-test");
    let registry_smoke = std::env::args().any(|a| a == "--registry-smoke-test");
    let project_smoke =
        registry_smoke || std::env::args().any(|a| a == "--project-assets-smoke-test");
    let smooth_smoke = std::env::args().any(|a| a == "--smooth-smoke-test");
    let point_smoke = std::env::args().any(|a| a == "--point-light-smoke-test");
    let spot_smoke = std::env::args().any(|a| a == "--spot-light-smoke-test");
    let terrain_smoke = std::env::args().any(|a| a == "--terrain-smoke-test");
    let terrain_lod_smoke = std::env::args().any(|a| a == "--terrain-lod-smoke-test");
    let vegetation_smoke = std::env::args().any(|a| a == "--vegetation-smoke-test");
    let hlod_smoke = std::env::args().any(|a| a == "--hlod-smoke-test");
    let play_smoke = std::env::args().any(|a| a == "--play-smoke-test");
    let graph_smoke = std::env::args().any(|a| a == "--graph-smoke-test");
    let world_preview_smoke = std::env::args().any(|a| a == "--world-preview-smoke-test");
    let character_smoke = std::env::args().any(|a| a == "--character-preview-smoke-test");
    let world_terrain_smoke = std::env::args().any(|a| a == "--world-terrain-smoke-test");
    let navigation_smoke = std::env::args().any(|a| a == "--navigation-smoke-test");
    let environment_smoke = std::env::args().any(|a| a == "--environment-smoke-test");
    let contact_smoke = std::env::args()
        .any(|a| a == "--contact-shading-smoke-test" || a == "--contact-shading-bench");
    let occlusion_smoke =
        std::env::args().any(|a| a == "--occlusion-smoke-test" || a == "--occlusion-bench");
    let viewport_profile =
        std::env::args().any(|a| a == "--viewport-profile" || a == "--terrain-profile");
    let post_bench = std::env::args().any(|a| a == "--post-bench");
    let gpu_timing_bench = std::env::args().any(|a| a == "--gpu-timing-bench");
    let pbr_smoke =
        post_bench || gpu_timing_bench || std::env::args().any(|a| a == "--pbr-smoke-test");
    let lighting_smoke = std::env::args().any(|a| a == "--lighting-smoke-test");
    let cascade_bench = std::env::args().any(|a| a == "--cascade-bench");
    let cascade_smoke = std::env::args().any(|a| a == "--cascade-smoke-test");
    let shadow_smoke = std::env::args().any(|a| a == "--shadow-smoke-test");
    let shadow_bench = std::env::args().any(|a| a == "--shadow-bench");
    let mut editor = Editor::default();
    let (project_settings, preferences) = settings_paths();
    editor.settings.load(&project_settings, &preferences);
    if hlod_smoke {
        let mesh = gana_core::Mesh::new(
            vec![[-2., 0., 0.], [2., 0., 0.], [0., 3., 0.]],
            vec![[0, 1, 2]],
        )?;
        let asset = gana_core::MeshAsset::new("HLOD proxy".into(), mesh)?;
        let id = editor.scene.add_asset(asset)?;
        editor.scene.objects[0].mesh = Some(id);
        editor.scene.objects.push(gana_core::SceneObject {
            id: 2,
            parent: Some(1),
            mesh: None,
            material: None,
            name: "Detail".into(),
            transform: Default::default(),
        });
        editor.create_hlod();
        if editor.hlod_groups.is_empty() {
            return Err(editor.status.clone());
        }
        editor.hlod_groups[0].min_distance = 5.;
        editor.bake_all_hlod();
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while editor.poll_hlod_bake() {
            if Instant::now() >= deadline {
                return Err("HLOD background bake timed out".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        if !editor.status.starts_with("Baked ") {
            return Err(editor.status.clone());
        }
        editor.selected = None;
    }
    let ui_preview_smoke = std::env::args().any(|a| a == "--ui-preview-smoke-test");
    if ui_preview_smoke {
        editor.ui.add(gana_runtime::UiContent::Panel)?;
        editor.ui.set_value(0, 80.)?;
        editor.ui.set_value(1, 80.)?;
        editor.ui.set_value(6, 1.)?;
        editor.ui.set_value(7, 0.)?;
        editor.ui.set_value(8, 0.)?;
        editor.ui.active = true;
    }
    let ui_smoke = std::env::args().any(|a| a == "--ui-smoke-test");
    let ui_text_smoke = std::env::args().any(|a| a == "--ui-text-smoke-test");
    let player_smoke = ui_smoke
        || ui_text_smoke
        || player_instancing_smoke
        || std::env::args().any(|a| a == "--player-smoke-test");
    let mut args = std::env::args_os().skip(1);
    let mut player_path = None;
    while let Some(arg) = args.next() {
        if arg == "--play-scene" {
            player_path = Some(std::path::PathBuf::from(
                args.next()
                    .ok_or("Expected a scene path after --play-scene")?,
            ));
            break;
        }
    }
    if player_path.is_none()
        && std::env::current_exe()
            .ok()
            .is_some_and(|p| p.file_stem().is_some_and(|name| name == "gana_player"))
    {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        player_path = Some(
            exe.parent()
                .and_then(|p| p.parent())
                .ok_or("Invalid player location")?
                .join("assets")
                .join("main.gana-scene"),
        );
    }
    let player_mode = player_path.is_some() || player_smoke;
    CUSTOM_FRAME.with(|enabled| enabled.set(!player_mode));
    if player_mode {
        if ui_text_smoke {
            use gana_runtime::{UiContent, UiDocument, UiLength, UiNode};
            let root = UiNode::panel(1, None);
            let mut label = UiNode::panel(2, Some(1));
            label.content = UiContent::Label("Î©Ã©Ð– UI".into());
            label.offset = [20., 5.];
            label.size = [UiLength::Pixels(200.), UiLength::Pixels(40.)];
            label.color = [1.; 4];
            editor.scene.visual_ui = Some(
                UiDocument {
                    nodes: vec![root, label],
                }
                .encode()?,
            );
        }
        if ui_smoke {
            use gana_runtime::{UiDocument, UiLength, UiNode};
            let mut root = UiNode::panel(1, None);
            root.color = [0.; 4];
            let mut panel = UiNode::panel(2, Some(1));
            panel.offset = [20., 20.];
            panel.size = [UiLength::Pixels(80.); 2];
            panel.color = [1., 0., 0., 1.];
            editor.scene.visual_ui = Some(
                UiDocument {
                    nodes: vec![root, panel],
                }
                .encode()?,
            );
        }
        let mut behavior_bundle = None;
        if let Some(path) = player_path {
            let scene = scene_io::load_scene(&path)?;
            editor.replace_scene(scene, Some(path.clone()));
            let behavior_path = path.with_extension("gana-ai");
            if behavior_path.try_exists().map_err(|e| e.to_string())? {
                behavior_bundle = Some(gana_runtime::SceneBehaviorBundle::load(
                    &behavior_path,
                    &editor.scene,
                )?);
            }
            let hlod_path = path.with_extension("gana-hlod");
            if hlod_path.exists() {
                if std::fs::metadata(&hlod_path)
                    .map_err(|e| e.to_string())?
                    .len()
                    > 2 * 1024 * 1024
                {
                    return Err("HLOD document is too large".into());
                }
                let text = std::fs::read_to_string(hlod_path).map_err(|e| e.to_string())?;
                editor.hlod_groups = gana_runtime::HlodTree::decode(&editor.scene, &text)?;
                editor.hlod_preview = true;
            }
        }
        editor.player_mode = true;
        editor.dock.visible = false;
        editor.selected = None;
        editor.start_play();
        if editor.play.is_none() {
            return Err(editor.status.clone());
        }
        if let Some(bundle) = behavior_bundle {
            editor
                .play
                .as_mut()
                .ok_or("Player session is missing")?
                .attach_scene_behavior_bundle(
                    &bundle,
                    gana_runtime::SimulationLodConfig::default(),
                    4096,
                )?;
        }
    }
    if character_smoke {
        let source = gana_assets::import_first_gltf_character(std::path::Path::new(
            "examples/assets/animated-character.gltf",
        ))?;
        let mut preview = crate::character_preview::CharacterPreview::new(source, editor.camera)?;
        let duration = preview.timeline().1;
        if duration <= 0. {
            return Err("Character preview smoke requires an animated take".into());
        }
        preview.seek(duration * 0.25)?;
        preview.toggle_skeleton()?;
        if preview.bone_lines().is_empty() {
            return Err("Character preview smoke requires skeleton lines".into());
        }
        preview.step_frame(true)?;
        preview.change_speed(true);
        let before = preview.timeline().0;
        preview.toggle();
        preview.tick(0.1)?;
        if preview.speed() != 2. || preview.timeline().0 == before {
            return Err("Character preview transport did not advance".into());
        }
        editor.camera = preview.view.camera;
        editor.character_preview = Some(Box::new(preview));
    }
    if navigation_smoke {
        editor.add_terrain();
        editor.build_terrain_navigation();
        if editor.navigation_preview.is_none() {
            return Err(editor.status.clone());
        }
    }
    let mut preview_root = None;
    if world_preview_smoke || world_terrain_smoke {
        if world_terrain_smoke {
            editor.add_terrain();
        }
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-preview-smoke-{nonce}"));
        let bundle = gana_runtime::WorldBundle::export_new(&root, &editor.scene, 128.)?;
        let mut preview = crate::world_preview::WorldPreview::new(bundle, editor.camera)?;
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while preview.view.scene.objects.is_empty()
            || (world_terrain_smoke && preview.view.hidden_objects.is_empty())
        {
            preview.update(editor.camera)?;
            if Instant::now() >= deadline {
                return Err("World preview loading timed out".into());
            }
            std::thread::yield_now();
        }
        editor.world_preview = Some(Box::new(preview));
        preview_root = Some(root);
    }
    if graph_smoke {
        editor.graph.active = true;
    }
    if terrain_smoke || terrain_lod_smoke {
        editor.add_terrain();
        if terrain_lod_smoke {
            editor.selected = None;
        }
    }
    if vegetation_smoke {
        editor.scene.lighting.shadows = true;
        let mesh = gana_core::Mesh::new(
            vec![
                [-0.7, 0., -0.7],
                [0.7, 0., -0.7],
                [0.7, 0., 0.7],
                [-0.7, 0., 0.7],
                [0., 2.5, 0.],
            ],
            vec![[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]],
        )?
        .with_materials(vec![gana_core::Material::default()], vec![0; 4])?
        .with_textures(
            vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.], [0.5, 0.5]],
            vec![gana_core::Texture::new(
                8,
                8,
                (0..64)
                    .flat_map(|i| [90, 160, 70, if i % 8 < 4 { 255 } else { 0 }])
                    .collect(),
            )?],
            vec![Some(0)],
        )?;
        let asset = gana_core::MeshAsset::new("Vegetation test mesh".into(), mesh)?;
        editor.import_asset(asset);
        crate::vegetation_fields::add_species(&mut editor);
        if editor.scene.vegetation_mesh_bindings.is_empty() {
            return Err(editor.status.clone());
        }
        editor.add_terrain();
        editor.selected = None;
    }
    if play_smoke {
        editor.add_terrain();
        editor.start_play();
        if editor.play.is_none() {
            return Err(editor.status.clone());
        }
    }
    if project_smoke {
        scan_project_assets(&mut editor, std::path::Path::new("examples/assets"));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while poll_project_scan(None, &mut editor) {
            if std::time::Instant::now() >= deadline {
                return Err("Project scan timed out".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if editor.project_catalog.is_none() || editor.content_catalog.is_none() {
            return Err(editor.status.clone());
        }
    }
    if registry_smoke {
        let catalog = editor
            .project_catalog
            .as_ref()
            .ok_or("Missing project catalog")?;
        let index = catalog
            .assets
            .iter()
            .position(|a| a.relative_path == std::path::Path::new("pyramid.gltf"))
            .ok_or("Missing registry smoke fixture")?;
        editor.project_registry.focus(catalog, index)?;
        editor.project_registry.index(&catalog.root)?;
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let file = std::env::temp_dir().join(format!("gana-registry-smoke-{nonce}.gana-registry"));
        let result = (|| {
            editor.project_registry.save(&file)?;
            editor.project_registry.load(&file)?;
            let report = editor.project_registry.report()?;
            if !report.contains("Affected assets") {
                return Err("Registry impact report missing".to_owned());
            }
            Ok(())
        })();
        let _ = std::fs::remove_file(&file);
        result?;
        editor.project_registry.start_index(catalog)?;
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        loop {
            match editor.project_registry.poll_index() {
                Some(crate::project_registry::IndexUpdate::Finished {
                    indexed, failed, ..
                }) if indexed == catalog.assets.len() && failed == 0 => break,
                Some(crate::project_registry::IndexUpdate::Failed(error)) => return Err(error),
                Some(
                    crate::project_registry::IndexUpdate::Running { .. }
                    | crate::project_registry::IndexUpdate::Unchanged,
                ) => {}
                _ => return Err("Registry batch indexing failed".into()),
            }
            if Instant::now() >= deadline {
                return Err("Registry indexing timed out".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        editor.project_registry.start_watch(&catalog.root)?;
        loop {
            match editor.project_registry.poll_watch() {
                crate::project_registry::WatchUpdate::Ready => break,
                crate::project_registry::WatchUpdate::Unchanged => {}
                crate::project_registry::WatchUpdate::Failed(error) => return Err(error),
                _ => return Err("Unexpected asset watch state".into()),
            }
            if Instant::now() >= deadline {
                return Err("Asset watch startup timed out".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        editor.project_registry.stop_watch();
        println!(
            "Registry smoke test - index, save, load, impact, background indexing and watch passed"
        );
    }
    let layout_smoke = std::env::args().any(|a| a == "--editor-layout-smoke-test");
    let sky_smoke = std::env::args().any(|a| a == "--sky-smoke-test");
    let dock_smoke = std::env::args().any(|a| a == "--dock-left-smoke-test");
    let hidden_smoke = std::env::args().any(|a| a == "--panels-hidden-smoke-test");
    let inspector_smoke = std::env::args().any(|a| a == "--inspector-only-smoke-test");
    let split_smoke = std::env::args().any(|a| a == "--split-dock-smoke-test");
    let detached_smoke = std::env::args().any(|a| a == "--detached-inspector-smoke-test");
    let float_smoke = std::env::args().any(|a| a == "--floating-inspector-smoke-test");
    let scene_smoke = std::env::args().any(|a| a == "--scene-only-smoke-test");
    let interactive = !editor.player_mode && !std::env::args().skip(1).any(|a| a.starts_with("--"));
    if interactive && std::env::args().len() == 1 {
        editor.scene = Scene::default();
        editor.selected = None;
        editor.grid_visible = false;
        editor.scene.lighting.environment = editor.settings.new_scene_environment.lighting();
        editor.scene.lighting.direction = [-0.32, 0.24, -0.93];
        editor.scene.lighting.ambient = 0.30;
        editor.scene.lighting.shadows = false;
        match crate::starter_scene::landscape() {
            Ok(field) => editor.add_terrain_field(field),
            Err(error) => editor.status = error,
        }
        let scene = editor.scene.clone();
        editor.replace_scene(scene, None);
        editor.selected = None;
        editor.camera.position = V3(30., 12., 45.);
        let direction = (V3(0., 3., -25.) - editor.camera.position).unit();
        editor.camera.yaw = direction.0.atan2(direction.2);
        editor.camera.pitch = direction.1.asin();
        editor.status = "Ready".into();
    }
    let layout_path = if interactive {
        dock::layout_path()
    } else {
        None
    };
    if let Some(path) = &layout_path {
        editor.dock = dock::load_layout(path);
    }
    if dock_smoke {
        editor.dock.move_to(Side::Left);
    }
    if detached_smoke {
        editor.dock.detach_inspector();
    }
    if float_smoke {
        editor.dock.float_inspector();
    }
    if split_smoke {
        editor.dock.dock_inspector(Side::Left);
    }
    if inspector_smoke {
        editor.dock.scene_visible = false;
    }
    if scene_smoke {
        editor.dock.inspector_visible = false;
    }
    if hidden_smoke {
        editor.dock.visible = false;
    }
    if cascade_smoke {
        use gana_core::{SceneObject, Transform};
        editor.scene = Scene::default();
        editor.scene.lighting.direction = [1., 1., 0.];
        for (i, z) in [4., 25., 70.].into_iter().enumerate() {
            for (offset, name, position, scale) in [
                (0, "Caster", [0., 2., z], [2., 4., 2.]),
                (1, "Ground", [0., -0.5, z], [18., 1., 18.]),
            ] {
                editor.scene.objects.push(SceneObject {
                    id: (i * 2 + offset + 1) as u64,
                    parent: None,
                    mesh: None,
                    material: None,
                    name: name.into(),
                    transform: Transform {
                        position,
                        scale,
                        ..Transform::default()
                    },
                });
            }
        }
        editor.selected = None;
        editor.camera.position = V3(-4., 3., -4.);
        editor.camera.yaw = 0.;
        editor.camera.pitch = -0.15;
    }
    if shadow_bench {
        editor.selected = None;
        let cube = editor.scene.objects[0].clone();
        for i in 1..100 {
            let mut object = cube.clone();
            object.id = i + 1;
            object.transform.position =
                [(i % 10) as f32 * 1.5 - 7., 0.5, (i / 10) as f32 * 1.5 - 7.];
            editor.scene.objects.push(object);
        }
        editor.scene.objects[0].transform.position = [-7., 0.5, -7.];
    }
    if shadow_smoke {
        editor.selected = None;
        editor.scene.lighting.direction = [1., 1., 0.];
    }
    if spot_smoke {
        editor.selected = None;
        editor.scene.lighting.intensity = 0.;
        editor.scene.lighting.ambient = 0.;
        editor.scene.lighting.shadows = false;
        editor.scene.spot_lights.push(gana_core::SpotLight {
            point: gana_core::PointLight {
                position: [2., 3., 3.],
                color: [1., 0.1, 0.05],
                intensity: 30.,
                radius: 10.,
            },
            direction: [-0.5, -0.6, -0.8],
            inner_angle: 20.,
            outer_angle: 35.,
        });
    }
    if point_smoke {
        editor.selected = None;
        editor.scene.lighting.intensity = 0.;
        editor.scene.lighting.ambient = 0.;
        editor.scene.lighting.shadows = false;
        editor.scene.point_lights.push(gana_core::PointLight {
            position: [2., 3., 3.],
            color: [1., 0.1, 0.05],
            intensity: 20.,
            radius: 10.,
        });
    }
    if environment_smoke {
        editor.selected = None;
        editor.scene.lighting.intensity = 0.;
        editor.scene.lighting.ambient = 1.;
        editor.scene.lighting.shadows = false;
    }
    if pbr_smoke {
        editor.scene = Scene::default();
        editor.selected = None;
        editor.scene.lighting.shadows = false;
        let asset =
            gana_assets::import_gltf(std::path::Path::new("examples/assets/smooth-sphere.gltf"))?;
        editor.import_asset(asset);
        editor.selected = None;
        editor.scene.objects[0].material = Some(gana_core::Material {
            base_color: [0.7, 0.25, 0.08, 1.],
            roughness: 0.12,
            metallic: 0.,
            ..gana_core::Material::default()
        });
    }
    if lighting_smoke {
        editor.selected = None;
        editor.scene.lighting.direction = [0., 1., 0.];
        editor.scene.lighting.intensity = 2.;
        editor.scene.lighting.ambient = 0.1;
    }
    if asset_smoke {
        let asset = gana_assets::import_gltf(std::path::Path::new("examples/assets/pyramid.gltf"))?;
        editor.import_asset(asset);
    }
    if obj_smoke {
        editor.scene = Scene::default();
        editor.selected = None;
        let asset = gana_assets::import_obj(std::path::Path::new("examples/assets/courtyard.obj"))?;
        editor.import_asset(asset);
        let position = V3(5., 4., 7.);
        let direction = (V3(1.5, 0., 1.5) - position).unit();
        editor.camera.position = position;
        editor.camera.yaw = direction.0.atan2(direction.2);
        editor.camera.pitch = direction.1.asin();
    }
    if render_snapshot_smoke {
        editor.add_cube();
        editor.start_play();
        if editor.play.is_none() {
            return Err("Could not start render snapshot smoke session".into());
        }
        editor.camera.position = V3(3., 2., 6.);
        let direction = (V3(0., 0., 0.) - editor.camera.position).unit();
        editor.camera.yaw = direction.0.atan2(direction.2);
        editor.camera.pitch = direction.1.asin();
    }
    if decal_smoke || view_decal_smoke || decal_alpha_smoke {
        let mesh = gana_core::Mesh::new(
            vec![[-2., 0., -2.], [2., 0., -2.], [2., 0., 2.], [-2., 0., 2.]],
            vec![[0, 2, 1], [0, 3, 2]],
        )?;
        editor.import_asset(gana_core::MeshAsset::new("Smoke plane".into(), mesh)?);
        let index = editor.selected.ok_or("No smoke plane")?;
        editor.scene.objects[index].transform.position = [4., 1., 0.];
        if decal_alpha_smoke {
            editor.scene.lighting.shadows = false;
            editor.scene.post_processing.bloom = false;
            editor.decal_texture = Some(gana_core::Texture::new(1, 1, vec![255, 0, 0, 0])?);
            editor.bake_top_decal();
            let transparent = editor
                .scene
                .objects
                .last()
                .and_then(|o| o.mesh)
                .ok_or("No decal")?;
            let mesh = editor
                .scene
                .asset(transparent)
                .ok_or("No decal mesh")?
                .mesh
                .clone();
            let uv = mesh.texcoords().to_vec();
            let opaque = (*mesh).clone().with_textures(
                uv,
                vec![gana_core::Texture::new(1, 1, vec![255, 0, 0, 255])?],
                vec![Some(0)],
            )?;
            editor
                .scene
                .add_asset(gana_core::MeshAsset::new("Opaque decal".into(), opaque)?)?;
            editor.selected = Some(index);
        }
        if decal_smoke {
            editor.bake_top_decal();
        }
        if editor.scene.objects.len() < 2 {
            return Err("Could not bake smoke decal".into());
        }
        let position = V3(7., 5., 5.);
        let direction = (V3(4., 1., 0.) - position).unit();
        editor.camera.position = position;
        editor.camera.yaw = direction.0.atan2(direction.2);
        editor.camera.pitch = direction.1.asin();
        if view_decal_smoke {
            editor.selected = Some(index);
            editor.bake_view_decal();
            if editor
                .scene
                .objects
                .last()
                .is_none_or(|o| o.parent != Some(editor.scene.objects[index].id))
            {
                return Err("Could not bake view smoke decal".into());
            }
            editor.selected = Some(index);
        }
    }
    if water_alpha_smoke || water_refraction_smoke || water_depth_smoke || water_reflection_smoke {
        editor.add_cube();
        let index = editor.selected.ok_or("Could not select smoke cube")?;
        editor.scene.objects[index].transform.position = [0., 0.1, 0.];
        editor.scene.objects[index].transform.scale = [2., 0.3, 2.];
        editor.add_water();
        editor.selected = None;
        let position = V3(4., 4., 6.);
        let direction = (V3(0., 0.5, 0.) - position).unit();
        editor.camera.position = position;
        editor.camera.yaw = direction.0.atan2(direction.2);
        editor.camera.pitch = direction.1.asin();
    }
    if water_depth_smoke {
        editor.add_cube();
        let index = editor.selected.ok_or("Could not select foreground cube")?;
        editor.scene.objects[index].transform.position = [0., 1.5, 3.];
        editor.scene.objects[index].transform.scale = [3., 2., 1.];
        editor.selected = None;
    }
    if water_reflection_smoke {
        editor.add_cube();
        let index = editor.selected.ok_or("Could not select reflection cube")?;
        editor.scene.objects[index].transform.position = [-1., 2., -2.];
        editor.scene.objects[index].transform.scale = [2., 3., 2.];
        editor.scene.objects[index].material = Some(gana_core::Material {
            base_color: [0.9, 0.15, 0.05, 1.],
            ..Default::default()
        });
        editor.selected = None;
    }
    if water_play_smoke {
        editor.add_water();
        editor.play = Some(gana_runtime::PlaySession::new(&editor.scene, [0., 1., 0.])?);
        let position = V3(10., 9., 12.);
        let direction = (V3(0., 0.5, 0.) - position).unit();
        editor.camera.position = position;
        editor.camera.yaw = direction.0.atan2(direction.2);
        editor.camera.pitch = direction.1.asin();
    }
    if water_wave_smoke {
        editor.add_water();
        editor.toggle_water_preview();
        if editor.water_preview.is_none() {
            return Err("Could not start water preview".into());
        }
        let position = V3(10., 9., 12.);
        let direction = (V3(0., 0.5, 0.) - position).unit();
        editor.camera.position = position;
        editor.camera.yaw = direction.0.atan2(direction.2);
        editor.camera.pitch = direction.1.asin();
    }
    if water_inspector_smoke {
        editor.add_water();
        editor.show_water_inspector();
    }
    if particle_inspector_smoke {
        editor.add_cube();
        editor.toggle_particle_emitter();
        editor.show_particle_inspector();
    }
    if particle_preview_smoke || particle_sprite_smoke {
        editor.add_cube();
        editor.toggle_particle_emitter();
        editor.scene.particle_emitters[0].settings.size = [2., 2.];
        editor.scene.particle_emitters[0].settings.color_start = [1., 0.1, 0.1, 1.];
        editor.burst_particle_preview();
        if editor.particle_preview.is_none() || editor.particle_instances.is_empty() {
            return Err("Could not start particle preview".into());
        }
        let position = V3(3., 2., 6.);
        let direction = (V3(0., 0., 0.) - position).unit();
        editor.camera.position = position;
        editor.camera.yaw = direction.0.atan2(direction.2);
        editor.camera.pitch = direction.1.asin();
    }
    if particle_smoke {
        editor.start_play();
        if editor.play.is_none() {
            return Err("Could not start particle smoke session".into());
        }
        editor.camera.position = V3(0., 1., 6.);
        let direction = (V3(0., 1., 0.) - editor.camera.position).unit();
        editor.camera.yaw = direction.0.atan2(direction.2);
        editor.camera.pitch = direction.1.asin();
        editor
            .particle_instances
            .push(gana_runtime::ParticleInstance {
                sprite: gana_core::ParticleSprite::Square,
                sprite_texture_id: None,
                position: [0., 1., 2.],
                size: 1.5,
                color: [1., 0.1, 0.1, 0.8],
            });
        editor.particle_batches.push(gana_runtime::ParticleBatch {
            object: 0,
            bounds: [[-1., 0., 1.], [1., 2., 3.]],
            range: 0..1,
        });
        editor
            .particle_instances
            .push(gana_runtime::ParticleInstance {
                sprite: gana_core::ParticleSprite::Square,
                sprite_texture_id: None,
                position: [10000., 0., 0.],
                size: 1.,
                color: [1.; 4],
            });
        editor.particle_batches.push(gana_runtime::ParticleBatch {
            object: 1,
            bounds: [[9999., -1., -1.], [10001., 1., 1.]],
            range: 1..2,
        });
    }
    if audio_zone_smoke {
        editor.edit_audio_zone(None);
        editor.scene.audio_zones[0].inner_radius = 1.0;
        editor.scene.audio_zones[0].outer_radius = 2.5;
        let position = V3(5., 4., 7.);
        let direction = (V3(0., 0.5, 0.) - position).unit();
        editor.camera.position = position;
        editor.camera.yaw = direction.0.atan2(direction.2);
        editor.camera.pitch = direction.1.asin();
    }
    if obj_surface_smoke {
        editor.scene = Scene::default();
        editor.selected = None;
        let asset =
            gana_assets::import_obj(std::path::Path::new("examples/assets/obj-surface.obj"))?;
        editor.import_asset(asset);
        editor.scene.lighting.shadows = false;
        editor.scene.lighting.direction = [0.7, 0.2, 1.];
        let position = V3(2., 1., 5.);
        let direction = (V3(0., 0., 0.) - position).unit();
        editor.camera.position = position;
        editor.camera.yaw = direction.0.atan2(direction.2);
        editor.camera.pitch = direction.1.asin();
    }
    if texture_smoke || mip_smoke {
        let asset =
            gana_assets::import_gltf(std::path::Path::new("examples/assets/textured-quad.gltf"))?;
        editor.import_asset(asset);
        if mip_smoke {
            let asset = &editor.scene.assets[0];
            let old_id = asset.id;
            let pixels: Vec<_> = (0..256 * 256)
                .flat_map(|i| {
                    if (i / 256 + i % 256) % 2 == 0 {
                        [255, 255, 255, 255]
                    } else {
                        [0, 0, 0, 255]
                    }
                })
                .collect();
            let mesh = (*asset.mesh).clone().with_textures(
                asset.mesh.texcoords().to_vec(),
                vec![gana_core::Texture::new(256, 256, pixels)?],
                vec![Some(0)],
            )?;
            let asset = gana_core::MeshAsset::new("Mip test".into(), mesh)?;
            for object in &mut editor.scene.objects {
                if object.mesh == Some(old_id) {
                    object.mesh = Some(asset.id);
                }
            }
            editor.scene.assets[0] = asset;
        }
    }
    if normal_smoke {
        let asset =
            gana_assets::import_gltf(std::path::Path::new("examples/assets/normal-quad.gltf"))?;
        editor.import_asset(asset);
    }
    if metallic_roughness_smoke {
        editor.scene = gana_core::Scene::default();
        editor.selected = None;
        let asset = gana_assets::import_gltf(std::path::Path::new(
            "examples/assets/metallic-roughness-quad.gltf",
        ))?;
        editor.import_asset(asset);
    }
    if instance_smoke {
        let asset =
            gana_assets::import_gltf(std::path::Path::new("examples/assets/normal-quad.gltf"))?;
        editor.scene = Scene::default();
        editor.import_asset(asset);
        let template = editor.scene.objects[0].clone();
        editor.scene.objects.clear();
        for i in 0..9 {
            let mut object = template.clone();
            object.id = i + 1;
            object.transform.position = [(i % 3) as f32 * 2.5 - 2.5, 3. + (i / 3) as f32 * 2.5, 0.];
            object.transform.rotation = [0., i as f32 * 12., 0.];
            object.transform.scale = [1., 0.8, 1.3];
            if cube_instance_smoke {
                object.mesh = None;
            }
            if material_instance_smoke || cube_instance_smoke {
                object.material = Some(gana_core::Material {
                    base_color: if i % 2 == 0 {
                        [0.8, 0.2, 0.1, 1.]
                    } else {
                        [0.1, 0.3, 0.8, 1.]
                    },
                    ..Default::default()
                });
            }
            editor.scene.objects.push(object);
        }
        if shadow_buffer_smoke {
            use gana_core::{SceneObject, Transform};
            editor.scene.objects.push(SceneObject {
                id: 100,
                parent: None,
                mesh: None,
                material: None,
                name: "Ground".into(),
                transform: Transform {
                    position: [0., -0.5, 0.],
                    scale: [12., 0.5, 12.],
                    ..Transform::default()
                },
            });
        }
        if player_instancing_smoke {
            editor.stop_play();
            editor.player_mode = true;
            editor.dock.visible = false;
            editor.selected = None;
            editor.start_play();
            if editor.play.is_none() {
                return Err(editor.status.clone());
            }
        }
        editor.selected = None;
        editor.camera = Default::default();
        editor.camera.position = V3(7., 9., 9.);
        if unshadowed_instance_smoke {
            editor.scene.lighting.shadows = false;
        }
    }
    if buffer_bench || instance_bench {
        use gana_core::{Mesh, MeshAsset, SceneObject, Transform};
        editor.scene = Scene::default();
        editor.selected = None;
        editor.scene.lighting.shadows = shadow_buffer_bench || cascade_bench || uniform_bench;
        let side = if instance_bench { 8u32 } else { 24u32 };
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        for z in 0..=side {
            for x in 0..=side {
                vertices.push([
                    x as f32 / side as f32 * 1.6 - 0.8,
                    0.,
                    z as f32 / side as f32 * 1.6 - 0.8,
                ]);
            }
        }
        for z in 0..side {
            for x in 0..side {
                let a = z * (side + 1) + x;
                triangles.extend([
                    [a, a + side + 1, a + 1],
                    [a + 1, a + side + 1, a + side + 2],
                ]);
            }
        }
        let mesh = Mesh::new(vertices, triangles)?.with_vertex_normals(vec![
            [0., 1., 0.];
            ((side + 1) * (side + 1))
                as usize
        ])?;
        let asset = editor
            .scene
            .add_asset(MeshAsset::new("Grid".into(), mesh)?)?;
        let width = if instance_bench { 32 } else { 8 };
        for i in 0..width * width {
            editor.scene.objects.push(SceneObject {
                id: i + 1,
                parent: None,
                mesh: Some(asset),
                material: None,
                name: "Grid".into(),
                transform: Transform {
                    position: [
                        (i % width) as f32 * 2. - (width - 1) as f32,
                        0.,
                        (i / width) as f32 * 2. - (width - 1) as f32,
                    ],
                    ..Transform::default()
                },
            });
        }
        if cube_instance_bench {
            for (index, object) in editor.scene.objects.iter_mut().enumerate() {
                object.mesh = None;
                let shade = 0.25 + (index % 4) as f32 * 0.15;
                object.material = Some(gana_core::Material {
                    base_color: [shade, 0.5, 0.8, 1.],
                    ..Default::default()
                });
            }
        }
        let position = if instance_bench {
            V3(40., 65., 75.)
        } else {
            V3(12., 18., 20.)
        };
        let direction = (V3::default() - position).unit();
        editor.camera.position = position;
        editor.camera.yaw = direction.0.atan2(direction.2);
        editor.camera.pitch = direction.1.asin();
    }
    if buffer_smoke {
        editor.scene = Scene::default();
        editor.selected = None;
        let asset = gana_assets::import_gltf(std::path::Path::new(
            "examples/assets/metallic-roughness-quad.gltf",
        ))?;
        editor.import_asset(asset);
        editor.selected = None;
    }
    if smooth_smoke {
        let asset =
            gana_assets::import_gltf(std::path::Path::new("examples/assets/smooth-sphere.gltf"))?;
        editor.import_asset(asset);
    }
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide("GanaEditorWindow");
        let class = WndClass {
            style: 0x2b,
            proc: Some(wnd_proc),
            cls_extra: 0,
            wnd_extra: 0,
            instance,
            icon: 0,
            cursor: LoadCursorW(0, 32512usize as *const u16),
            background: 0,
            menu_name: ptr::null(),
            class_name: class_name.as_ptr(),
        };
        if RegisterClassW(&class) == 0 {
            return Err("Could not register editor window".into());
        }
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            wide(if editor.player_mode {
                "Gana Player"
            } else {
                "gana - Untitled"
            })
            .as_ptr(),
            0x00cf0000,
            i32::MIN,
            i32::MIN,
            1200,
            780,
            0,
            0,
            instance,
            ptr::null_mut(),
        );
        if hwnd == 0 {
            return Err("Could not create editor window".into());
        }
        if !player_mode {
            SetWindowPos(hwnd, 0, 0, 0, 0, 0, 0x0037);
            let dark: u32 = 1;
            let border: u32 = 0x00101010;
            let rounded: u32 = 2;
            DwmSetWindowAttribute(hwnd, 20, (&dark as *const u32).cast(), 4);
            DwmSetWindowAttribute(hwnd, 34, (&border as *const u32).cast(), 4);
            DwmSetWindowAttribute(hwnd, 33, (&rounded as *const u32).cast(), 4);
        }
        let (dc, rc, font) = match init_gl(hwnd) {
            Ok(v) => v,
            Err(e) => {
                DestroyWindow(hwnd);
                return Err(e);
            }
        };
        let smoke = layout_smoke
            || sky_smoke
            || contact_smoke
            || occlusion_smoke
            || viewport_profile
            || instance_bench
            || instance_smoke
            || buffer_bench
            || buffer_smoke
            || dock_smoke
            || detached_smoke
            || float_smoke
            || split_smoke
            || inspector_smoke
            || scene_smoke
            || hidden_smoke
            || asset_smoke
            || obj_smoke
            || audio_zone_smoke
            || decal_alpha_smoke
            || decal_smoke
            || view_decal_smoke
            || water_wave_smoke
            || water_alpha_smoke
            || water_refraction_smoke
            || water_depth_smoke
            || water_reflection_smoke
            || water_play_smoke
            || particle_sprite_smoke
            || particle_preview_smoke
            || particle_smoke
            || particle_inspector_smoke
            || water_inspector_smoke
            || render_snapshot_smoke
            || obj_surface_smoke
            || texture_smoke
            || mip_smoke
            || normal_smoke
            || metallic_roughness_smoke
            || project_smoke
            || smooth_smoke
            || spot_smoke
            || terrain_smoke
            || terrain_lod_smoke
            || vegetation_smoke
            || hlod_smoke
            || play_smoke
            || graph_smoke
            || point_smoke
            || environment_smoke
            || pbr_smoke
            || lighting_smoke
            || cascade_smoke
            || shadow_smoke
            || shadow_bench
            || character_smoke
            || world_preview_smoke
            || world_terrain_smoke
            || navigation_smoke
            || player_smoke
            || ui_preview_smoke
            || std::env::args().any(|a| {
                a == "--smoke-test"
                    || a == "--adaptive-resolution-smoke-test"
                    || a == "--invalid-hierarchy-smoke-test"
                    || a == "--scene-camera-smoke-test"
                    || a == "--cinematic-smoke-test"
                    || a == "--runtime-tone-map-smoke-test"
            });
        WINDOW.with(|s| {
            *s.borrow_mut() = Some(Window {
                main_hwnd: hwnd,
                mouse_look: player_mode.then(|| mouse_look::MouseLook::new(hwnd)),
                ui_capture: false,
                pending_surrogate: None,
                native_panel: None,
                detached_smoke,
                editor,
                dc,
                rc,
                font,
                tick: Instant::now(),
                hover: tooltip::Hover::default(),
                dock_drag: None,
                dock_resize: None,
                bottom_resize: None,
                scene_resize: None,
                outline_drag: None,
                inspector_drag: None,
                float_drag: None,
                workspace_drag: None,
                value_drag: None,
                terrain_stroke: None,
                smoke,
                painted: false,
                normal_smoke: normal_smoke || smooth_smoke || metallic_roughness_smoke,
                metallic_roughness_smoke,
                lighting_smoke,
                pbr_smoke,
                environment_smoke,
                point_smoke,
                spot_smoke,
                terrain_smoke,
                play_smoke,
                graph_smoke,
                local_light_bench,
                shadow_smoke,
                cascade_smoke,
                cascade_bench,
                uniform_bench,
                uniform_smoke,
                shadow_buffer_smoke,
                shadow_buffer_bench,
                shadow_bench,
                buffer_smoke,
                buffer_bench,
                instance_smoke,
                instance_bench,
                smoke_error: None,
                prefab_checked: Instant::now(),
                prefab_files: HashMap::new(),
            })
        });
        PostMessageW(hwnd, PANEL_SYNC, 0, 0);
        ShowWindow(hwnd, 1);
        if player_mode {
            SetTimer(hwnd, 3, 16, 0);
        }
        UpdateWindow(hwnd);
        // A hidden launch suppresses the initial WM_PAINT. Smoke tests still
        // need one frame, even when STARTUPINFO requests SW_HIDE.
        if smoke && WINDOW.with(|s| s.borrow().as_ref().is_some_and(|win| !win.painted)) {
            PostMessageW(hwnd, PAINT, 0, 0);
        }
        let mut msg = Msg::default();
        loop {
            let result = GetMessageW(&mut msg, 0, 0, 0);
            if result <= 0 {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let error = WINDOW.with(|s| {
            if let Some(mut win) = s.borrow_mut().take() {
                detached::close(&mut win);
                wglMakeCurrent(win.dc, win.rc);
                if let Some(path) = &layout_path {
                    let layout = win.editor.workspace_dock.unwrap_or(win.editor.dock);
                    if let Err(error) = dock::save_layout(path, layout) {
                        eprintln!("Could not save editor layout: {error}");
                    }
                }
                render::shutdown();
                glDeleteLists(win.font, 96);
                wglMakeCurrent(0, 0);
                wglDeleteContext(win.rc);
                ReleaseDC(hwnd, win.dc);
                return win.smoke_error;
            }
            None
        });
        if let Some(root) = preview_root {
            let _ = std::fs::remove_dir_all(root);
        }
        error.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod prefab_watch_tests {
    use super::*;
    use gana_core::prefab::Prefab;
    use std::time::Duration;

    #[test]
    fn automatic_reimport_waits_for_opt_in_and_applies_watched_source() {
        let dir = std::env::temp_dir().join(format!("gana-auto-reimport-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("model.gltf");
        let source = include_str!("../../../examples/assets/pyramid.gltf");
        std::fs::write(&path, source).unwrap();
        let catalog = gana_assets::scan_asset_folder(&dir).unwrap();
        let mut editor = Editor::default();
        editor.scene = Scene::default();
        let mesh = editor
            .scene
            .add_asset(gana_assets::import_model(&path).unwrap())
            .unwrap();
        editor
            .scene
            .register_source(mesh, path.to_str().unwrap().into())
            .unwrap();
        editor.project_registry.focus(&catalog, 0).unwrap();
        editor.project_registry.index(&dir).unwrap();
        editor
            .project_registry
            .start_watch_with_interval(&dir, Duration::from_millis(50))
            .unwrap();
        editor.project_catalog = Some(catalog);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match editor.project_registry.poll_watch() {
                crate::project_registry::WatchUpdate::Ready => break,
                crate::project_registry::WatchUpdate::Unchanged => {}
                _ => panic!("Unexpected watch state"),
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let changed = source.replace("\"mesh\": 0", "\"mesh\": 0, \"scale\": [2, 2, 2]");
        assert_ne!(source, changed);
        std::fs::write(&path, changed).unwrap();
        while !editor.project_registry.has_pending_changes() {
            editor.project_registry.poll_watch();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!prepare_automatic_scene_reimport(&mut editor));
        editor.automatic_scene_reimport = true;
        assert!(prepare_automatic_scene_reimport(&mut editor));
        assert!(editor.scene_reimport_automatic);
        let results = loop {
            if let Some(batch) = editor.scene_reimport.as_ref().unwrap().poll().unwrap() {
                assert!(batch.last);
                break batch.results;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        };
        let (next, summary) = crate::scene_reimport::apply(&editor.scene, &[], results);
        assert_eq!(summary.applied, 1);
        assert_ne!(next.asset_sources[0].mesh, mesh);
        editor.scene_reimport = None;
        editor.project_registry.stop_watch();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn file_changes_sync_linked_instances_and_keep_overrides() {
        let dir = std::env::temp_dir().join(format!("gana-prefab-watch-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("cube.gana-prefab");
        let mut source = Editor::default();
        let root = source.scene.objects[0].id;
        let prefab = Prefab::from_scene(&source.scene, root).unwrap();
        prefab.save(&path).unwrap();
        let mut editor = Editor::default();
        editor.place_prefab(&prefab, path.to_str().unwrap().into());
        let index = editor.selected.unwrap();
        let mut files = HashMap::new();
        let mut checked = Instant::now() - Duration::from_secs(3);
        poll_prefabs(&mut editor, &mut files, &mut checked);
        editor.scene.objects[index].transform.position[0] = 8.;
        source.scene.objects[0].name = "Updated source cube".into();
        Prefab::from_scene(&source.scene, root)
            .unwrap()
            .save(&path)
            .unwrap();
        checked = Instant::now() - Duration::from_secs(3);
        poll_prefabs(&mut editor, &mut files, &mut checked);
        assert_eq!(editor.scene.objects[index].name, "Updated source cube");
        assert_eq!(editor.scene.objects[index].transform.position[0], 8.);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
