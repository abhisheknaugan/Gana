use crate::{
    editor::{Editor, Field, Mode, PaletteLayout, BOTTOM, COMMANDS, TOP},
    instancing,
    light_selection::{self, LightSelection},
    math::{Frustum, V3},
    mesh_buffer,
    native::*,
    normal_preview, shadows,
    texture_upload::{self, MipWorker, UploadBudget},
    tooltip, visibility,
};
use gana_core::{Material, SceneLighting, TextureUsage};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, HashSet},
};

const TEXTURE_2D: u32 = 0x0de1;
struct GpuTexture {
    id: u32,
    source: gana_core::Texture,
    pending_update: bool,
    levels: Vec<gana_core::Texture>,
    base: usize,
    last_used: u64,
    last_upload: u64,
    bytes: usize,
    blocked: bool,
}
thread_local! {
    static SOFT_PARTICLE_TEXTURE: Cell<u32> = const { Cell::new(0) };
    static PARTICLE_VIEW: RefCell<crate::particle_view::ParticleView> = RefCell::new(Default::default());
    static TEXTURES: RefCell<HashMap<(u64, TextureUsage), GpuTexture>> = RefCell::new(HashMap::new());
    static ANISOTROPY: RefCell<gana_runtime::GlAnisotropy> = RefCell::new(Default::default());
    static TERRAIN_TEXTURES: RefCell<HashMap<u64, Vec<gana_core::Texture>>> = RefCell::new(HashMap::new());
    static TERRAIN_EDIT_TEXTURES: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
    static TEXTURE_REUSES: Cell<usize> = const { Cell::new(0) };
    static TEXTURE_TRANSFERS: Cell<usize> = const { Cell::new(0) };
    static TEXTURE_BASE_UPDATES: Cell<usize> = const { Cell::new(0) };
    static TEXTURE_LOCAL_MIPS: Cell<usize> = const { Cell::new(0) };
    static UPLOAD: RefCell<UploadBudget> = RefCell::new(UploadBudget::new(8 * 1024 * 1024));
    static MIPS: RefCell<Option<Result<MipWorker, String>>> = const { RefCell::new(None) };
    static LOD_HISTORY: RefCell<gana_runtime::MeshLodSelector> = RefCell::new(Default::default());
    static TERRAIN: RefCell<crate::terrain_viewport::TerrainViewport> = RefCell::new(Default::default());
    static VEGETATION: RefCell<crate::vegetation_preview::VegetationPreview> = RefCell::new(Default::default());
    static VEGETATION_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
    static VEGETATION_INSTANCES: Cell<usize> = const { Cell::new(0) };
    static VEGETATION_SHADOW_INSTANCES: Cell<usize> = const { Cell::new(0) };
    static VEGETATION_SHADOWS_DISABLED: Cell<bool> = const { Cell::new(false) };
    static VEGETATION_CUTOUTS_DISABLED: Cell<bool> = const { Cell::new(false) };
    static VEGETATION_DEPTH_CUTOUTS_DISABLED: Cell<bool> = const { Cell::new(false) };
    static TERRAIN_DRAWS: Cell<usize> = const { Cell::new(0) };
    static TERRAIN_SHADOW_DRAWS: Cell<usize> = const { Cell::new(0) };
    static HLOD: RefCell<crate::hlod_preview::HlodPreview> = RefCell::new(Default::default());
    static HLOD_DRAWS: Cell<usize> = const { Cell::new(0) };
    static LIGHT_HISTORY: RefCell<(LightSelection, LightSelection)> = RefCell::new(Default::default());
    static VIRTUAL_PREVIEW: RefCell<crate::virtual_texture_preview::VirtualTexturePreview> = Default::default();
    static VIRTUAL_VIEWPORT: RefCell<crate::virtual_texture_viewport::VirtualTextureViewport> = Default::default();
}

fn material_anisotropy() -> bool {
    ANISOTROPY.with(|state| {
        match unsafe { state.borrow_mut().apply(glTexParameteri, glGetError) } {
            Ok(()) => true,
            Err(error) => {
                eprintln!("Material texture filtering failed: {error}");
                false
            }
        }
    })
}

pub fn vegetation_pending() -> bool {
    VEGETATION.with(|preview| preview.borrow().pending())
}

pub fn vegetation_instances() -> usize {
    VEGETATION_INSTANCES.with(Cell::get)
}

pub fn vegetation_shadow_instances() -> usize {
    VEGETATION_SHADOW_INSTANCES.with(Cell::get)
}

pub fn disable_vegetation_shadows_for_smoke(disabled: bool) {
    VEGETATION_SHADOWS_DISABLED.with(|value| value.set(disabled));
    shadows::invalidate();
}

pub fn disable_vegetation_cutouts_for_smoke(disabled: bool, depth: bool) {
    VEGETATION_CUTOUTS_DISABLED.set(disabled);
    VEGETATION_DEPTH_CUTOUTS_DISABLED.set(depth);
    shadows::invalidate();
}

pub fn particle_view_stats() -> crate::particle_view::ParticleViewStats {
    PARTICLE_VIEW.with(|view| view.borrow().stats())
}

pub fn terrain_draw_count() -> usize {
    TERRAIN_DRAWS.with(Cell::get)
}

pub fn texture_reuses() -> usize {
    TEXTURE_REUSES.get()
}

pub fn texture_transfers() -> usize {
    TEXTURE_TRANSFERS.get()
}

pub fn texture_base_updates() -> usize {
    TEXTURE_BASE_UPDATES.get()
}

pub fn texture_local_mips() -> usize {
    TEXTURE_LOCAL_MIPS.get()
}

/// Validate in-place texture revisions against the CPU mip chain on the GL device.
pub fn texture_update_smoke() -> Result<(), String> {
    for (width, height) in [(16, 8), (13, 7)] {
        for usage in [
            TextureUsage::Color,
            TextureUsage::Data,
            TextureUsage::Normal,
        ] {
            let before =
                gana_core::Texture::new(width, height, vec![127; (width * height * 4) as usize])?;
            let mut pixels = before.pixels().to_vec();
            let offset = ((height / 2 * width + width / 2) * 4) as usize;
            pixels[offset..offset + 4].copy_from_slice(&[32, 180, 240, 255]);
            let after = gana_core::Texture::new(width, height, pixels)?;
            UPLOAD.with(|budget| budget.borrow_mut().begin_frame());
            let id = texture_resource_id(&before, usage).ok_or("Initial texture upload failed")?;
            let old_key = (before.content_id(), usage);
            let new_key = (after.content_id(), usage);
            TEXTURES.with(|cache| {
                let mut cache = cache.borrow_mut();
                let mut gpu = cache.remove(&old_key).expect("uploaded texture");
                gpu.pending_update = true;
                cache.insert(new_key, gpu);
            });
            let result = (|| {
                if texture_resource_id(&after, usage) != Some(id) {
                    return Err("Texture allocation was not reused".into());
                }
                unsafe { glBindTexture(TEXTURE_2D, id) };
                for (level, mip) in after.mipmaps(usage).iter().enumerate() {
                    let mut readback = vec![0u8; mip.pixels().len()];
                    unsafe {
                        glGetTexImage(
                            TEXTURE_2D,
                            level as i32,
                            0x1908,
                            0x1401,
                            readback.as_mut_ptr().cast(),
                        );
                    }
                    if readback != mip.pixels() {
                        return Err(format!(
                            "Texture update mismatch at mip {level} for {usage:?}"
                        ));
                    }
                }
                let mut pixels = after.pixels().to_vec();
                pixels[0..4].copy_from_slice(&[230, 12, 75, 180]);
                let second = gana_core::Texture::new(width, height, pixels)?;
                let second_key = (second.content_id(), usage);
                TEXTURES.with(|cache| {
                    let mut cache = cache.borrow_mut();
                    let mut gpu = cache.remove(&new_key).unwrap();
                    gpu.pending_update = true;
                    cache.insert(second_key, gpu);
                });
                let checked = (|| {
                    if texture_resource_id(&second, usage) != Some(id) {
                        return Err("Second texture revision was not reused".into());
                    }
                    unsafe { glBindTexture(TEXTURE_2D, id) };
                    for (level, mip) in second.mipmaps(usage).iter().enumerate() {
                        let mut readback = vec![0u8; mip.pixels().len()];
                        unsafe {
                            glGetTexImage(
                                TEXTURE_2D,
                                level as i32,
                                0x1908,
                                0x1401,
                                readback.as_mut_ptr().cast(),
                            );
                        }
                        if readback != mip.pixels() {
                            return Err(format!(
                                "Second texture revision mismatch at mip {level} for {usage:?}"
                            ));
                        }
                    }
                    Ok(())
                })();
                TEXTURES.with(|cache| {
                    cache.borrow_mut().remove(&second_key);
                });
                checked?;
                if unsafe { glGetError() } != 0 {
                    return Err("Texture update OpenGL error".into());
                }
                Ok(())
            })();
            TEXTURES.with(|cache| {
                cache.borrow_mut().remove(&new_key);
            });
            unsafe { glDeleteTextures(1, &id) };
            result?;
        }
    }
    // A newly edited large texture must be visible before its mip job completes.
    let before = gana_core::Texture::new(128, 65, vec![80; 128 * 65 * 4])?;
    let mut pixels = before.pixels().to_vec();
    pixels[4 * 129..4 * 129 + 4].copy_from_slice(&[20, 80, 160, 255]);
    let after = gana_core::Texture::new(128, 65, pixels)?;
    TERRAIN_EDIT_TEXTURES.with(|ids| {
        ids.borrow_mut().insert(before.content_id());
    });
    UPLOAD.with(|budget| budget.borrow_mut().begin_frame());
    let id =
        texture_resource_id(&before, TextureUsage::Data).ok_or("Live texture allocation failed")?;
    let old_key = (before.content_id(), TextureUsage::Data);
    let new_key = (after.content_id(), TextureUsage::Data);
    TEXTURES.with(|cache| {
        let mut cache = cache.borrow_mut();
        let gpu = cache.remove(&old_key).unwrap();
        cache.insert(new_key, gpu);
    });
    let result = (|| {
        if texture_resource_id(&after, TextureUsage::Data) != Some(id) {
            return Err("Live texture allocation was not reused".into());
        }
        let mut readback = vec![0; after.pixels().len()];
        unsafe {
            glBindTexture(TEXTURE_2D, id);
            glGetTexImage(TEXTURE_2D, 0, 0x1908, 0x1401, readback.as_mut_ptr().cast());
        }
        if readback != after.pixels() || unsafe { glGetError() } != 0 {
            return Err("Live texture base readback failed".into());
        }
        Ok(())
    })();
    TEXTURES.with(|cache| cache.borrow_mut().remove(&new_key));
    TERRAIN_EDIT_TEXTURES.with(|ids| ids.borrow_mut().remove(&before.content_id()));
    MIPS.with(|worker| {
        if let Some(Ok(worker)) = worker.borrow_mut().as_mut() {
            worker.retain(&HashSet::new());
        }
    });
    unsafe { glDeleteTextures(1, &id) };
    result
}

pub fn terrain_shadow_draw_count() -> usize {
    TERRAIN_SHADOW_DRAWS.with(Cell::get)
}

pub fn hlod_draw_count() -> usize {
    HLOD_DRAWS.with(Cell::get)
}

fn prepare_mips(
    texture: &gana_core::Texture,
    usage: TextureUsage,
) -> Option<Vec<gana_core::Texture>> {
    if texture.width() <= 64 && texture.height() <= 64 {
        return Some(texture.mipmaps(usage));
    }
    MIPS.with(|worker| {
        let mut worker = worker.borrow_mut();
        match worker.get_or_insert_with(MipWorker::new) {
            Ok(worker) => worker.request(texture, usage),
            Err(_) => Some(texture.mipmaps(usage)),
        }
    })
}

fn forget_mips(key: (u64, TextureUsage)) {
    MIPS.with(|worker| {
        if let Some(Ok(worker)) = worker.borrow_mut().as_mut() {
            worker.forget(key);
        }
    });
}

const GPU_TEXTURE_BUDGET: usize = 256 * 1024 * 1024;

fn reserve_gpu_textures(
    cache: &mut HashMap<(u64, TextureUsage), GpuTexture>,
    bytes: usize,
    frame: u64,
) -> bool {
    let entries = cache
        .iter()
        .map(|(&key, gpu)| (key, gpu.bytes, gpu.last_used));
    let Some(evictions) = texture_upload::eviction_plan(entries, bytes, GPU_TEXTURE_BUDGET, frame)
    else {
        return false;
    };
    for key in evictions {
        if let Some(gpu) = cache.remove(&key) {
            unsafe {
                glDeleteTextures(1, &gpu.id);
            }
        }
    }
    true
}

fn texture_id(
    asset: &gana_core::MeshAsset,
    slot: Option<usize>,
    usage: TextureUsage,
) -> Option<u32> {
    let texture = slot.and_then(|i| asset.mesh.textures().get(i))?;
    texture_resource_id(texture, usage)
}

fn virtual_texture_id(
    mesh: u64,
    slot: Option<u32>,
    channel: gana_core::MaterialTextureChannel,
) -> Option<u32> {
    if VIRTUAL_VIEWPORT.with(|view| view.borrow().has(mesh, slot, channel)) {
        return None;
    }
    let (texture, pending) =
        VIRTUAL_PREVIEW.with(|preview| preview.borrow_mut().request(mesh, slot, channel));
    if pending {
        UPLOAD.with(|budget| budget.borrow_mut().deferred = true);
    }
    texture.and_then(|texture| texture_resource_id(&texture, channel.usage()))
}

fn material_texture_id(
    mesh: u64,
    slot: Option<u32>,
    channel: gana_core::MaterialTextureChannel,
    fallback: impl FnOnce() -> Option<u32>,
) -> Option<u32> {
    if VIRTUAL_VIEWPORT.with(|view| view.borrow().has(mesh, slot, channel)) {
        None
    } else {
        virtual_texture_id(mesh, slot, channel).or_else(fallback)
    }
}

fn bind_virtual_maps(mesh: u64, slot: Option<u32>, instanced: bool, depth: bool) -> bool {
    let maps = VIRTUAL_VIEWPORT.with(|view| view.borrow_mut().bind(mesh, slot, depth));
    if maps.is_empty() {
        return false;
    }
    normal_preview::set_virtual_maps(instanced, depth, &maps);
    maps.iter()
        .any(|(channel, _, _)| *channel == gana_core::MaterialTextureChannel::BaseColor)
}

/// Verify the editor preview's file, worker and GPU upload path on a live GL context.
pub unsafe fn virtual_texture_smoke() -> Result<(), String> {
    #[link(name = "opengl32")]
    unsafe extern "system" {
        fn glGetTexImage(
            target: u32,
            level: i32,
            format: u32,
            kind: u32,
            pixels: *mut std::ffi::c_void,
        );
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("gana-preview-smoke-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).map_err(|e| e.to_string())?;
    let result = (|| {
        let image = gana_core::Texture::new(2, 2, [30, 60, 90, 255].repeat(4))?;
        let input = root.join("source.png");
        std::fs::write(&input, gana_assets::encode_png_texture(&image))
            .map_err(|e| e.to_string())?;
        gana_assets::build_virtual_texture(&input, &root.join("product"), 32, TextureUsage::Color)?;
        let mesh =
            gana_core::Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])?
                .with_materials(vec![Material::default()], vec![0])?;
        let mut scene = gana_core::Scene::default();
        let id = scene.add_asset(gana_core::MeshAsset::new("Preview".into(), mesh)?)?;
        scene.set_virtual_texture_binding(gana_core::VirtualTextureBinding {
            mesh: id,
            material: 0,
            channel: gana_core::MaterialTextureChannel::BaseColor,
            manifest: "product/pages.gvt".into(),
        })?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut previous = 0;
        unsafe {
            glGetIntegerv(0x8069, &mut previous);
        }
        let texture = loop {
            VIRTUAL_PREVIEW.with(|preview| {
                preview
                    .borrow_mut()
                    .begin_frame(&scene, std::slice::from_ref(&root))
            });
            UPLOAD.with(|budget| budget.borrow_mut().begin_frame());
            if let Some(texture) =
                virtual_texture_id(id, Some(0), gana_core::MaterialTextureChannel::BaseColor)
            {
                break texture;
            }
            if let Some(error) = VIRTUAL_PREVIEW.with(|preview| preview.borrow().warning()) {
                return Err(error);
            }
            if std::time::Instant::now() >= deadline {
                return Err("Virtual texture preview timed out".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        let mut pixels = [0u8; 16];
        unsafe {
            glBindTexture(TEXTURE_2D, texture);
            glGetTexImage(TEXTURE_2D, 0, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
            glBindTexture(TEXTURE_2D, previous as u32);
        }
        let error = unsafe { glGetError() };
        if error != 0 || pixels != [30, 60, 90, 255].repeat(4).as_slice() {
            return Err(format!(
                "Virtual preview GPU readback failed with GL {error}: {pixels:?}"
            ));
        }
        unsafe { virtual_texture_viewport_smoke(&root)? };
        Ok(())
    })();
    VIRTUAL_PREVIEW.with(|preview| *preview.borrow_mut() = Default::default());
    VIRTUAL_VIEWPORT.with(|view| *view.borrow_mut() = Default::default());
    let _ = std::fs::remove_dir_all(root);
    result
}

/// Exercise the editor's real streamed material shader and GPU page uploads.
unsafe fn virtual_texture_viewport_smoke(root: &std::path::Path) -> Result<(), String> {
    use gana_core::{MaterialTextureChannel, VirtualTextureBinding};
    let image = gana_core::Texture::new(64, 64, [16, 40, 220, 255].repeat(64 * 64))?;
    let input = root.join("stream.png");
    std::fs::write(&input, gana_assets::encode_png_texture(&image)).map_err(|e| e.to_string())?;
    gana_assets::build_virtual_texture(&input, &root.join("stream"), 32, TextureUsage::Color)?;
    let mesh = gana_core::Mesh::new(
        vec![[-0.9, -0.9, 0.], [0.9, -0.9, 0.], [0., 0.9, 0.]],
        vec![[0, 1, 2]],
    )?
    .with_materials(vec![Material::default()], vec![0])?;
    let mut scene = gana_core::Scene::default();
    let id = scene.add_asset(gana_core::MeshAsset::new("Stream".into(), mesh)?)?;
    scene.set_virtual_texture_binding(VirtualTextureBinding {
        mesh: id,
        material: 0,
        channel: MaterialTextureChannel::BaseColor,
        manifest: "stream/pages.gvt".into(),
    })?;
    let batches = [gana_runtime::RenderBatch {
        mesh: id,
        material: None,
        mirrored: false,
        instances: vec![gana_runtime::RenderInstance {
            object: 1,
            world: gana_core::Affine::from_transform(&Default::default()),
        }],
    }];
    let matrix = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
    let mut view = crate::virtual_texture_viewport::VirtualTextureViewport::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        view.frame(&scene, vec![root.to_owned()], &batches, matrix, [256, 256]);
        if let Some(error) = view.warning() {
            return Err(error.into());
        }
        if view.uploaded_pages() > 0 {
            break;
        }
        if std::time::Instant::now() >= deadline {
            return Err("Editor virtual page upload timed out".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let mut viewport = [0; 4];
    let mut enabled = [0; 4];
    let caps = [DEPTH_TEST, SCISSOR, 0x0be2, 0x0b44];
    unsafe {
        glGetIntegerv(0x0ba2, viewport.as_mut_ptr());
        for (i, cap) in caps.into_iter().enumerate() {
            enabled[i] = glIsEnabled(cap);
            glDisable(cap);
        }
        glMatrixMode(PROJECTION);
        glPushMatrix();
        glLoadIdentity();
        glMatrixMode(MODELVIEW);
        glPushMatrix();
        glLoadIdentity();
    }
    let result = (|| {
        if !normal_preview::enable(
            Default::default(),
            Material::default(),
            SceneLighting::default(),
            None,
            false,
        ) {
            return Err("Editor virtual material shader unavailable".into());
        }
        let maps = view.bind(id, Some(0), false);
        if maps.is_empty() {
            return Err("Editor virtual material binding failed".into());
        }
        normal_preview::set_virtual_maps(false, false, &maps);
        let mut pixel = [0u8; 4];
        unsafe {
            glBegin(0x0004);
            glNormal3f(0., 0., 1.);
            glTexCoord2f(0.25, 0.25);
            glVertex3f(-0.9, -0.9, 0.);
            glVertex3f(0.9, -0.9, 0.);
            glVertex3f(0., 0.9, 0.);
            glEnd();
            glReadPixels(
                viewport[0] + viewport[2] / 2,
                viewport[1] + viewport[3] / 2,
                1,
                1,
                0x1908,
                0x1401,
                pixel.as_mut_ptr().cast(),
            );
        }
        let error = unsafe { glGetError() };
        if error != 0 || pixel[2] <= pixel[0].saturating_add(8) || pixel[2] <= pixel[1] {
            return Err(format!("Editor streamed pixel {pixel:?}, GL {error}"));
        }
        normal_preview::disable();
        if !normal_preview::enable_depth_single() {
            return Err("Editor virtual depth shader unavailable".into());
        }
        let maps = view.bind(id, Some(0), true);
        normal_preview::set_virtual_maps(false, true, &maps);
        if maps.is_empty() || unsafe { glGetError() } != 0 {
            return Err("Editor virtual depth binding failed".into());
        }
        normal_preview::disable();
        if !normal_preview::enable_mode(
            Default::default(),
            Material::default(),
            SceneLighting::default(),
            None,
            false,
            true,
        ) {
            return Err("Editor instanced virtual material shader unavailable".into());
        }
        let maps = view.bind(id, Some(0), false);
        normal_preview::set_virtual_maps(true, false, &maps);
        normal_preview::disable();
        if !normal_preview::enable_depth_instances() {
            return Err("Editor instanced virtual depth shader unavailable".into());
        }
        let maps = view.bind(id, Some(0), true);
        normal_preview::set_virtual_maps(true, true, &maps);
        if maps.is_empty() || unsafe { glGetError() } != 0 {
            return Err("Editor instanced virtual depth binding failed".into());
        }
        println!("Editor virtual texture streaming and pixel readback verified");
        Ok(())
    })();
    normal_preview::disable();
    unsafe {
        glMatrixMode(MODELVIEW);
        glPopMatrix();
        glMatrixMode(PROJECTION);
        glPopMatrix();
        glMatrixMode(MODELVIEW);
        for (i, cap) in caps.into_iter().enumerate() {
            if enabled[i] != 0 {
                glEnable(cap);
            } else {
                glDisable(cap);
            }
        }
    }
    result
}

fn update_local_terrain_mips(
    gpu: &mut GpuTexture,
    texture: &gana_core::Texture,
    usage: TextureUsage,
    budget: &mut UploadBudget,
) -> bool {
    // Keep small power-of-two terrain bakes coherent throughout a stroke.
    // Other textures retain the asynchronous preparation path.
    if gpu.base != 0
        || !texture.width().is_power_of_two()
        || !texture.height().is_power_of_two()
        || (gpu.source.width(), gpu.source.height()) != (texture.width(), texture.height())
        || u64::from(texture.width()) * u64::from(texture.height()) > 256 * 256
    {
        return false;
    }
    let initialize = gpu
        .levels
        .first()
        .is_none_or(|m| m.content_id() != gpu.source.content_id());
    let previous = if initialize {
        gpu.source.mipmaps(usage)
    } else {
        gpu.levels.clone()
    };
    let changed = texture_upload::changed_rect(&gpu.source, texture);
    let (levels, rectangles) = if let Some(rect) = changed {
        let Some(result) = texture_upload::update_mips(&previous, texture, usage, rect) else {
            return false;
        };
        result
    } else {
        (previous, Vec::new())
    };
    let full = |mip: &gana_core::Texture| texture_upload::TextureRect {
        x: 0,
        y: 0,
        width: mip.width(),
        height: mip.height(),
    };
    let uploads: Vec<_> = levels
        .iter()
        .enumerate()
        .filter_map(|(level, mip)| {
            let rect = if initialize && level > 0 {
                Some(full(mip))
            } else {
                rectangles.get(level).copied()
            }?;
            Some((level, rect))
        })
        .collect();
    let bytes = uploads
        .iter()
        .map(|(_, r)| r.width as usize * r.height as usize * 4)
        .sum();
    if !budget.reserve(bytes) {
        return false;
    }
    unsafe {
        glBindTexture(TEXTURE_2D, gpu.id);
        for (level, rect) in uploads {
            let pixels = texture_upload::rect_pixels(&levels[level], rect);
            glTexSubImage2D(
                TEXTURE_2D,
                level as i32,
                rect.x as i32,
                rect.y as i32,
                rect.width as i32,
                rect.height as i32,
                0x1908,
                0x1401,
                pixels.as_ptr().cast(),
            );
        }
        glTexParameteri(TEXTURE_2D, 0x813d, (levels.len() - 1) as i32);
    }
    gpu.source = texture.clone();
    gpu.levels = levels;
    gpu.pending_update = false;
    gpu.last_upload = budget.frame;
    forget_mips((texture.content_id(), usage));
    TEXTURE_LOCAL_MIPS.set(TEXTURE_LOCAL_MIPS.get() + 1);
    TEXTURE_REUSES.set(TEXTURE_REUSES.get() + 1);
    true
}

pub(crate) fn texture_resource_id(
    texture: &gana_core::Texture,
    usage: TextureUsage,
) -> Option<u32> {
    UPLOAD.with(|budget| {
        let mut budget = budget.borrow_mut();
        TEXTURES.with(|cache| {
            let mut cache = cache.borrow_mut();
            let key = (texture.content_id(), usage);
            if let Some(gpu) = cache.get_mut(&key) {
                gpu.last_used = budget.frame;
                gpu.blocked = false;
                if gpu.pending_update {
                    if update_local_terrain_mips(gpu, texture, usage, &mut budget) {
                        return Some(gpu.id);
                    }
                    // Publish the new base level immediately during painting.
                    // Restrict sampling to it until the matching mips are ready.
                    if gpu.base == 0 {
                        if let Some(r) = texture_upload::changed_rect(&gpu.source, texture) {
                            let bytes = r.width as usize * r.height as usize * 4;
                            if budget.fits_frame(bytes) {
                                if !budget.reserve(bytes) {
                                    return Some(gpu.id);
                                }
                                let pixels = texture_upload::rect_pixels(texture, r);
                                unsafe {
                                    glBindTexture(TEXTURE_2D, gpu.id);
                                    glTexParameteri(TEXTURE_2D, 0x813d, 0);
                                    glTexSubImage2D(
                                        TEXTURE_2D,
                                        0,
                                        r.x as i32,
                                        r.y as i32,
                                        r.width as i32,
                                        r.height as i32,
                                        0x1908,
                                        0x1401,
                                        pixels.as_ptr().cast(),
                                    );
                                }
                                gpu.source = texture.clone();
                                gpu.levels.clear();
                                TEXTURE_BASE_UPDATES.set(TEXTURE_BASE_UPDATES.get() + 1);
                            }
                        }
                    }
                    let Some(levels) = prepare_mips(texture, usage) else {
                        budget.deferred = true;
                        // The updated base remains visible while mips are prepared.
                        return Some(gpu.id);
                    };
                    let base = gpu.base;
                    let first_level =
                        if base == 0 && gpu.source.content_id() != texture.content_id() {
                            0
                        } else {
                            base.max(1)
                        };
                    let bytes = levels
                        .iter()
                        .skip(first_level)
                        .map(|level| level.pixels().len())
                        .sum();
                    if !budget.reserve(bytes) {
                        return Some(gpu.id);
                    }
                    unsafe {
                        glBindTexture(TEXTURE_2D, gpu.id);
                        for (level, mip) in levels.iter().enumerate().skip(first_level) {
                            glTexSubImage2D(
                                TEXTURE_2D,
                                level as i32,
                                0,
                                0,
                                mip.width() as i32,
                                mip.height() as i32,
                                0x1908,
                                0x1401,
                                mip.pixels().as_ptr().cast(),
                            );
                        }
                        glTexParameteri(TEXTURE_2D, 0x813d, (levels.len() - 1) as i32);
                    }
                    gpu.source = texture.clone();
                    gpu.pending_update = false;
                    gpu.last_upload = budget.frame;
                    gpu.levels = if base == 0 { Vec::new() } else { levels };
                    forget_mips(key);
                    TEXTURE_REUSES.set(TEXTURE_REUSES.get() + 1);
                    return Some(gpu.id);
                }
                if gpu.base == 0 || gpu.last_upload == budget.frame {
                    return Some(gpu.id);
                }
                let next = gpu.base - 1;
                let bytes = gpu.levels[next].pixels().len();
                let id = gpu.id;
                if !budget.reserve(bytes) {
                    return Some(id);
                }
                if !reserve_gpu_textures(&mut cache, bytes, budget.frame) {
                    cache.get_mut(&key).unwrap().blocked = true;
                    return Some(id);
                }
                let gpu = cache.get_mut(&key).unwrap();
                unsafe {
                    glBindTexture(TEXTURE_2D, gpu.id);
                    upload_mip(next, &gpu.levels[next], usage);
                    glTexParameteri(TEXTURE_2D, 0x813c, next as i32);
                }
                gpu.base = next;
                gpu.bytes += bytes;
                gpu.last_upload = budget.frame;
                if next == 0 {
                    gpu.levels.clear();
                }
                return Some(id);
            }
            if budget.fits_frame(texture.pixels().len())
                && TERRAIN_EDIT_TEXTURES.with(|ids| ids.borrow().contains(&key.0))
            {
                // Allocate the complete chain, then publish the edited base now.
                // Mips are filled by the normal background preparation path.
                let dimensions = texture_upload::mip_dimensions(texture.width(), texture.height());
                let bytes: usize = dimensions
                    .iter()
                    .map(|&(w, h)| w as usize * h as usize * 4)
                    .sum();
                let base_bytes = texture.pixels().len();
                if !budget.reserve(base_bytes)
                    || !reserve_gpu_textures(&mut cache, bytes, budget.frame)
                {
                    return None;
                }
                let mut id = 0;
                unsafe {
                    glGenTextures(1, &mut id);
                    glBindTexture(TEXTURE_2D, id);
                    glTexParameteri(TEXTURE_2D, 0x2801, 0x2703);
                    glTexParameteri(TEXTURE_2D, 0x2800, 0x2601);
                    glTexParameteri(TEXTURE_2D, 0x813c, 0);
                    glTexParameteri(TEXTURE_2D, 0x813d, 0);
                    for (level, &(w, h)) in dimensions.iter().enumerate() {
                        glTexImage2D(
                            TEXTURE_2D,
                            level as i32,
                            texture_internal_format(usage),
                            w as i32,
                            h as i32,
                            0,
                            0x1908,
                            0x1401,
                            std::ptr::null(),
                        );
                    }
                    glTexSubImage2D(
                        TEXTURE_2D,
                        0,
                        0,
                        0,
                        texture.width() as i32,
                        texture.height() as i32,
                        0x1908,
                        0x1401,
                        texture.pixels().as_ptr().cast(),
                    );
                }
                if !material_anisotropy() {
                    unsafe {
                        glDeleteTextures(1, &id);
                    }
                    return None;
                }
                cache.insert(
                    key,
                    GpuTexture {
                        id,
                        source: texture.clone(),
                        pending_update: true,
                        levels: Vec::new(),
                        base: 0,
                        last_used: budget.frame,
                        last_upload: budget.frame,
                        bytes,
                        blocked: false,
                    },
                );
                budget.deferred = true;
                TEXTURE_BASE_UPDATES.set(TEXTURE_BASE_UPDATES.get() + 1);
                return Some(id);
            }
            let Some(levels) = prepare_mips(texture, usage) else {
                budget.deferred = true;
                return None;
            };
            let dimensions: Vec<_> = levels.iter().map(|m| (m.width(), m.height())).collect();
            let base = texture_upload::first_resident_level(&dimensions);
            let bytes = levels[base..].iter().map(|m| m.pixels().len()).sum();
            if !budget.reserve(bytes) || !reserve_gpu_textures(&mut cache, bytes, budget.frame) {
                return None;
            }
            let mut id = 0;
            unsafe {
                glGenTextures(1, &mut id);
                glBindTexture(TEXTURE_2D, id);
                glTexParameteri(TEXTURE_2D, 0x2801, 0x2703);
                glTexParameteri(TEXTURE_2D, 0x2800, 0x2601);
                glTexParameteri(TEXTURE_2D, 0x813c, base as i32);
                glTexParameteri(TEXTURE_2D, 0x813d, (levels.len() - 1) as i32);
                for (level, mip) in levels.iter().enumerate().skip(base) {
                    upload_mip(level, mip, usage);
                }
            }
            if !material_anisotropy() {
                unsafe {
                    glDeleteTextures(1, &id);
                }
                return None;
            }
            cache.insert(
                key,
                GpuTexture {
                    id,
                    source: texture.clone(),
                    pending_update: false,
                    levels: if base == 0 { Vec::new() } else { levels },
                    base,
                    last_used: budget.frame,
                    last_upload: budget.frame,
                    bytes,
                    blocked: false,
                },
            );
            forget_mips(key);
            Some(id)
        })
    })
}

fn texture_internal_format(usage: TextureUsage) -> i32 {
    if usage == TextureUsage::Color {
        0x8c43
    } else {
        0x8058
    }
}

unsafe fn upload_mip(level: usize, mip: &gana_core::Texture, usage: TextureUsage) {
    glTexImage2D(
        TEXTURE_2D,
        level as i32,
        texture_internal_format(usage),
        mip.width() as i32,
        mip.height() as i32,
        0,
        0x1908,
        0x1401,
        mip.pixels().as_ptr().cast(),
    );
}

pub fn pending_texture_uploads() -> bool {
    UPLOAD.with(|budget| {
        let budget = budget.borrow();
        budget.deferred
            || TEXTURES.with(|cache| {
                cache
                    .borrow()
                    .values()
                    .any(|gpu| gpu.last_used == budget.frame && gpu.base > 0 && !gpu.blocked)
            })
    })
}

fn bind_texture(id: Option<u32>) {
    unsafe {
        if let Some(id) = id {
            glEnable(TEXTURE_2D);
            glBindTexture(TEXTURE_2D, id);
        } else {
            glDisable(TEXTURE_2D);
        }
    }
}

fn soft_particle_texture() -> u32 {
    SOFT_PARTICLE_TEXTURE.with(|texture| {
        if texture.get() != 0 {
            return texture.get();
        }
        let pixels = crate::particle_view::soft_sprite_pixels();
        let mut id = 0;
        unsafe {
            glGenTextures(1, &mut id);
            if id == 0 {
                return 0;
            }
            glBindTexture(TEXTURE_2D, id);
            glTexParameteri(TEXTURE_2D, 0x2801, 0x2601);
            glTexParameteri(TEXTURE_2D, 0x2800, 0x2601);
            glTexParameteri(TEXTURE_2D, 0x2802, 0x812f);
            glTexParameteri(TEXTURE_2D, 0x2803, 0x812f);
            glTexImage2D(
                TEXTURE_2D,
                0,
                0x8058,
                64,
                64,
                0,
                0x1908,
                0x1401,
                pixels.as_ptr().cast(),
            );
        }
        texture.set(id);
        id
    })
}

pub fn shutdown() {
    crate::water_refraction::clear();
    SOFT_PARTICLE_TEXTURE.with(|texture| {
        let id = texture.replace(0);
        if id != 0 {
            unsafe {
                glDeleteTextures(1, &id);
            }
        }
    });
    crate::gpu_timing::shutdown();
    crate::bloom::shutdown();
    crate::ui_text::clear();
    drop(MIPS.with(|worker| worker.borrow_mut().take()));
    instancing::shutdown();
    mesh_buffer::shutdown();
    crate::reflection_preview::shutdown();
    normal_preview::shutdown();
    crate::sky::shutdown();
    shadows::shutdown();
    LOD_HISTORY.with(|history| history.borrow_mut().clear());
    TERRAIN.with(|terrain| terrain.borrow_mut().clear());
    VEGETATION.with(|preview| *preview.borrow_mut() = Default::default());
    VEGETATION_ERROR.with(|error| *error.borrow_mut() = None);
    HLOD.with(|hlod| hlod.borrow_mut().clear());
    LIGHT_HISTORY.with(|history| *history.borrow_mut() = Default::default());
    VIRTUAL_PREVIEW.with(|preview| *preview.borrow_mut() = Default::default());
    TEXTURES.with(|cache| {
        for (_, gpu) in cache.borrow_mut().drain() {
            unsafe {
                glDeleteTextures(1, &gpu.id);
            }
        }
    });
    ANISOTROPY.with(|state| *state.borrow_mut() = Default::default());
    TERRAIN_TEXTURES.with(|versions| versions.borrow_mut().clear());
    TERRAIN_EDIT_TEXTURES.with(|ids| ids.borrow_mut().clear());
}

const COLOR: u32 = 0x4000;
const DEPTH: u32 = 0x0100;
const DEPTH_TEST: u32 = 0x0b71;
const SCISSOR: u32 = 0x0c11;
const PROJECTION: u32 = 0x1701;
const MODELVIEW: u32 = 0x1700;
const LINES: u32 = 1;
const QUADS: u32 = 7;

fn color(c: f32) {
    let c = if crate::bloom::linear_output() {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    } else {
        c
    };
    unsafe {
        glColor3f(c, c, c);
    }
}
// A lightweight directional preview until the production PBR renderer is available.
fn surface(material: Material, shade: f32) {
    let diffuse = shade * (1. - 0.5 * material.metallic);
    let highlight = shade.powi(4) * (1. - material.roughness) * (0.15 + 0.35 * material.metallic);
    let rgb: [f32; 3] = std::array::from_fn(|i| {
        (material.base_color[i] * diffuse + highlight + material.emissive[i])
            .clamp(0., 1.)
            .sqrt()
    });
    unsafe {
        glColor4f(rgb[0], rgb[1], rgb[2], material.base_color[3]);
    }
}
fn line(x: f32, y: f32, a: f32, b: f32, c: f32) {
    color(c);
    unsafe {
        glBegin(LINES);
        glVertex3f(x, y, 0.);
        glVertex3f(a, b, 0.);
        glEnd();
    }
}

fn transform_arrow(start: [f32; 2], end: [f32; 2], rgb: [f32; 3]) {
    let vertices = crate::gizmo_paint::arrow(start, end);
    unsafe {
        let blend = glIsEnabled(0x0be2) != 0;
        glEnable(0x0be2);
        glBlendFunc(0x0302, 0x0303);
        glBegin(0x0004);
        for vertex in vertices {
            glColor4f(rgb[0], rgb[1], rgb[2], vertex.alpha);
            glVertex3f(vertex.position[0], vertex.position[1], 0.);
        }
        glEnd();
        glColor4f(1., 1., 1., 1.);
        if !blend {
            glDisable(0x0be2);
        }
    }
}

fn disclosure(x: f32, y: f32, collapsed: bool) {
    if collapsed {
        line(x + 1., y + 1., x + 4., y + 4., 0.66);
        line(x + 4., y + 4., x + 1., y + 7., 0.66);
    } else {
        line(x, y + 2., x + 3.5, y + 5., 0.66);
        line(x + 3.5, y + 5., x + 7., y + 2., 0.66);
    }
}
fn rect(x: f32, y: f32, w: f32, h: f32, c: f32) {
    color(c);
    unsafe {
        glBegin(QUADS);
        for (a, b) in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)] {
            glVertex3f(a, b, 0.);
        }
        glEnd();
    }
}
fn rgb_rect(x: f32, y: f32, w: f32, h: f32, rgb: [f32; 3]) {
    unsafe {
        glColor3f(rgb[0], rgb[1], rgb[2]);
        glBegin(QUADS);
        for (a, b) in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)] {
            glVertex3f(a, b, 0.);
        }
        glEnd();
    }
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, radius: f32, rgb: [f32; 3]) {
    rounded_rect_alpha(x, y, w, h, radius, rgb, 1.);
}

fn rounded_rect_alpha(x: f32, y: f32, w: f32, h: f32, radius: f32, rgb: [f32; 3], alpha: f32) {
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.5);
    let corners = [
        (x + w - r, y + r, -std::f32::consts::FRAC_PI_2),
        (x + w - r, y + h - r, 0.),
        (x + r, y + h - r, std::f32::consts::FRAC_PI_2),
        (x + r, y + r, std::f32::consts::PI),
    ];
    let perimeter = || {
        corners.into_iter().flat_map(|(cx, cy, start)| {
            (0..=8).map(move |step| {
                let a = start + step as f32 * std::f32::consts::FRAC_PI_2 / 8.;
                (cx, cy, a.cos(), a.sin())
            })
        })
    };
    unsafe {
        let blend = glIsEnabled(0x0be2) != 0;
        glEnable(0x0be2);
        glBlendFunc(0x0302, 0x0303);
        glColor4f(rgb[0], rgb[1], rgb[2], alpha);
        glBegin(0x0006);
        glVertex3f(x + w * 0.5, y + h * 0.5, 0.);
        for (cx, cy, dx, dy) in perimeter().chain(perimeter().take(1)) {
            glVertex3f(cx + r * dx, cy + r * dy, 0.);
        }
        glEnd();
        glBegin(0x0008);
        for (cx, cy, dx, dy) in perimeter().chain(perimeter().take(1)) {
            glColor4f(rgb[0], rgb[1], rgb[2], alpha);
            glVertex3f(cx + r * dx, cy + r * dy, 0.);
            glColor4f(rgb[0], rgb[1], rgb[2], 0.);
            glVertex3f(cx + (r + 0.8) * dx, cy + (r + 0.8) * dy, 0.);
        }
        glEnd();
        glColor4f(1., 1., 1., 1.);
        if !blend {
            glDisable(0x0be2);
        }
    }
}

fn floating_surface(x: f32, y: f32, w: f32, h: f32) {
    rounded_rect(x, y, w, h, 8., [0.17, 0.18, 0.19]);
    rounded_rect(x + 1., y + 1., w - 2., h - 2., 7., [0.095, 0.10, 0.11]);
}
fn graph_wire(a: [f32; 2], b: [f32; 2], rgb: [f32; 3]) {
    let reach = ((b[0] - a[0]).abs() * 0.5).max(40.);
    let point = |t: f32| {
        let u = 1. - t;
        [
            u.powi(3) * a[0]
                + 3. * u * u * t * (a[0] + reach)
                + 3. * u * t * t * (b[0] - reach)
                + t.powi(3) * b[0],
            u.powi(3) * a[1] + 3. * u * u * t * a[1] + 3. * u * t * t * b[1] + t.powi(3) * b[1],
        ]
    };
    unsafe {
        let blend = glIsEnabled(0x0be2) != 0;
        glEnable(0x0be2);
        glBlendFunc(0x0302, 0x0303);
        for side in [-1., 1.] {
            glBegin(0x0008);
            for i in 0..=32 {
                let t = i as f32 / 32.;
                let p = point(t);
                let q = point((t + 0.001).min(1.));
                let prev = point((t - 0.001).max(0.));
                let (dx, dy) = (q[0] - prev[0], q[1] - prev[1]);
                let len = (dx * dx + dy * dy).sqrt().max(0.0001);
                glColor4f(rgb[0], rgb[1], rgb[2], 1.);
                glVertex3f(p[0], p[1], 0.);
                glColor4f(rgb[0], rgb[1], rgb[2], 0.);
                glVertex3f(p[0] - side * dy / len * 2., p[1] + side * dx / len * 2., 0.);
            }
            glEnd();
        }
        glColor4f(1., 1., 1., 1.);
        if !blend {
            glDisable(0x0be2);
        }
    }
}

fn toolbar_icon(index: usize, x: f32, y: f32) {
    crate::toolbar_icons::draw(index, x, y);
}

fn scene_folder_icon(x: f32, y: f32) {
    rounded_rect(x + 1., y + 3., 7., 5., 2., [0.46, 0.48, 0.51]);
    rounded_rect(x + 1., y + 6., 14., 8., 2., [0.56, 0.58, 0.61]);
}

fn scene_item_icon(x: f32, y: f32, terrain: bool) {
    rounded_rect(x, y, 15., 15., 4., [0.15, 0.18, 0.20]);
    unsafe {
        if terrain {
            glColor3f(0.39, 0.68, 0.57);
            glBegin(0x0004);
            for (dx, dy) in [
                (2., 12.),
                (6., 5.),
                (10., 12.),
                (7., 12.),
                (11., 7.),
                (14., 12.),
            ] {
                glVertex3f(x + dx, y + dy, 0.);
            }
            glEnd();
        } else {
            for (color, points) in [
                (
                    [0.55, 0.70, 0.80],
                    [(7.5, 2.), (13., 5.), (7.5, 8.), (2., 5.)],
                ),
                (
                    [0.34, 0.49, 0.60],
                    [(2., 5.), (7.5, 8.), (7.5, 14.), (2., 11.)],
                ),
                (
                    [0.42, 0.59, 0.70],
                    [(7.5, 8.), (13., 5.), (13., 11.), (7.5, 14.)],
                ),
            ] {
                glColor3f(color[0], color[1], color[2]);
                glBegin(QUADS);
                for (dx, dy) in points {
                    glVertex3f(x + dx, y + dy, 0.);
                }
                glEnd();
            }
        }
    }
}

fn border(x: f32, y: f32, w: f32, h: f32, c: f32) {
    line(x, y, x + w, y, c);
    line(x + w, y, x + w, y + h, c);
    line(x + w, y + h, x, y + h, c);
    line(x, y + h, x, y, c);
}
fn label(base: u32, x: f32, y: f32, s: &str, c: f32) {
    label_rgba(base, x, y, s, [c, c, c, 1.]);
}
fn section_label(x: f32, y: f32, text: &str) {
    unsafe {
        let blending = glIsEnabled(0x0be2) != 0;
        glEnable(0x0be2);
        glBlendFunc(0x0302, 0x0303);
        crate::ui_text::draw_weight(text, x, y, 21., [0.93, 0.93, 0.93, 1.], true);
        if !blending {
            glDisable(0x0be2);
        }
    }
}

fn draw_details(e: &Editor, geometry: crate::dock::Geometry, x: f32, h: i32, base: u32) {
    use crate::details::{self, Row};
    let width = geometry.panel_width as f32;
    section_label(x + 12., 272., "Details");
    let search = e
        .edit
        .as_ref()
        .filter(|edit| edit.field == Field::DetailsSearch)
        .map_or(e.details.query.as_str(), |edit| edit.text.as_str());
    rounded_rect(x + 12., 298., width - 24., 26., 4., [0.15, 0.16, 0.17]);
    label(
        base,
        x + 19.,
        301.,
        if search.is_empty() {
            "Search properties"
        } else {
            search
        },
        if search.is_empty() { 0.60 } else { 0.95 },
    );
    let offset = geometry.inspector_offset
        + if geometry.floating.is_none() {
            crate::editor::PANEL_SHIFT
        } else {
            0
        };
    let bottom = geometry
        .floating
        .map_or(h - BOTTOM - geometry.bottom_height, |r| r.y + r.height);
    let top = (details::CONTENT_Y + offset).max(0);
    let ix = geometry.inspector_x.unwrap_or(x as i32);
    unsafe {
        glScissor(
            ix,
            (h - bottom).max(0),
            geometry.panel_width,
            (bottom - top).max(0),
        );
    }
    if e.selected.is_none()
        && e.outline_selected.is_none()
        && !e.details.asset_mode
        && !e.details.project_mode
        && !e.asset_view
        && search.is_empty()
    {
        let center = x + width * 0.5;
        let local_top = details::CONTENT_Y as f32;
        collection_icon("Scene & objects", center - 14., local_top + 15.);
        label_rgba(
            base,
            center - 43.,
            local_top + 50.,
            "Nothing selected",
            [0.85, 0.88, 0.91, 1.],
        );
        label(
            base,
            x + 20.,
            local_top + 73.,
            "Select an object in the scene",
            0.62,
        );
        label(
            base,
            x + 20.,
            local_top + 90.,
            "to view its properties.",
            0.62,
        );
        unsafe {
            if let Some(r) = geometry.floating {
                glScissor(r.x, h - r.y - r.height, r.width, r.height);
            } else {
                glScissor(
                    ix,
                    BOTTOM + geometry.bottom_height,
                    geometry.panel_width,
                    (h - TOP - BOTTOM - geometry.bottom_height).max(0),
                );
            }
        }
        return;
    }
    let rows = details::rows(e);
    let visible = ((bottom - top).max(0) / details::ROW_HEIGHT) as usize;
    let scroll = e
        .details
        .scroll
        .min(rows.len().saturating_sub(visible.max(1)));
    for (n, row) in rows.iter().skip(scroll).take(visible).enumerate() {
        let y = (details::CONTENT_Y + n as i32 * details::ROW_HEIGHT) as f32;
        match row {
            Row::Section(_, title, collapsed) => {
                rounded_rect(x + 8., y + 1., width - 16., 24., 4., [0.12, 0.13, 0.14]);
                disclosure(x + 15., y + 8., *collapsed);
                section_label(x + 30., y + 2., title);
            }
            Row::Property(name, value, field) => {
                label(base, x + 16., y + 2., name, 0.75);
                let editing = e.edit.as_ref().filter(|edit| edit.field == *field);
                rounded_rect(
                    x + width * 0.53,
                    y + 2.,
                    width * 0.47 - 12.,
                    22.,
                    4.,
                    if editing.is_some() {
                        [0.19, 0.27, 0.32]
                    } else {
                        [0.14, 0.15, 0.16]
                    },
                );
                if matches!(field, Field::Material(3..=5)) {
                    if let Ok(amount) = value.parse::<f32>() {
                        let fill = (width * 0.47 - 12.) * amount.clamp(0., 1.);
                        if fill >= 5. {
                            rounded_rect(
                                x + width * 0.53,
                                y + 2.,
                                fill,
                                22.,
                                4.,
                                [0.20, 0.24, 0.27],
                            );
                        }
                    }
                }
                let value = editing.map_or(value.as_str(), |edit| edit.text.as_str());
                let clipped: String = value
                    .chars()
                    .take(((width * 0.47 - 24.) / 7.).max(1.) as usize)
                    .collect();
                label(base, x + width * 0.53 + 5., y + 2., &clipped, 0.95);
            }
            Row::Action(title, crate::details::Action::ChooseColor) => {
                label(base, x + 16., y + 2., title, 0.84);
                if let Some(o) = e.selected.and_then(|i| e.scene.objects.get(i)) {
                    let c = e.object_material(o).base_color;
                    rounded_rect(
                        x + width * 0.53,
                        y + 3.,
                        (width * 0.47 - 12.).max(12.),
                        19.,
                        4.,
                        [c[0], c[1], c[2]],
                    );
                }
            }
            Row::Action(title, _) => label(base, x + 16., y + 2., title, 0.88),
            Row::Info(title) => label(base, x + 22., y + 2., title, 0.60),
            Row::ReadOnly(name, value) => {
                label(base, x + 16., y + 2., name, 0.75);
                let clipped: String = value
                    .chars()
                    .take(((width * 0.47 - 16.) / 7.).max(1.) as usize)
                    .collect();
                label(base, x + width * 0.53 + 5., y + 2., &clipped, 0.65);
            }
        }
    }
    unsafe {
        if let Some(r) = geometry.floating {
            glScissor(r.x, h - r.y - r.height, r.width, r.height);
        } else {
            glScissor(
                ix,
                BOTTOM + geometry.bottom_height,
                geometry.panel_width,
                (h - TOP - BOTTOM - geometry.bottom_height).max(0),
            );
        }
    }
}
fn label_rgba(base: u32, x: f32, y: f32, s: &str, color: [f32; 4]) {
    let display = s.replace(" -- ", " ");
    let s = display.as_str();
    unsafe {
        let blending = glIsEnabled(0x0be2) != 0;
        glEnable(0x0be2);
        glBlendFunc(0x0302, 0x0303);
        let drawn = crate::ui_text::draw(s, x, y, 21., color);
        if !blending {
            glDisable(0x0be2);
        }
        if drawn {
            return;
        }
    }
    if base == 0 {
        return;
    }
    let bytes: Vec<u8> = s
        .chars()
        .map(|c| {
            if (' '..='~').contains(&c) {
                c as u8
            } else {
                b'?'
            }
        })
        .collect();
    unsafe {
        glColor4f(color[0], color[1], color[2], color[3]);
        glRasterPos2f(x, y + 15.);
        glListBase(base.wrapping_sub(32));
        glCallLists(bytes.len() as i32, 0x1401, bytes.as_ptr().cast());
    }
}

fn scene_ui(e: &Editor, x: i32, bottom: i32, width: i32, height: i32, base: u32) {
    let (ui, selected) = if let Some(play) = &e.play {
        (play.ui(), None)
    } else if e.ui.active {
        (e.ui.preview(), Some(e.ui.selected))
    } else {
        (None, None)
    };
    let Some(ui) = ui else { return };
    if width <= 0 || height <= 0 || ui.draws().is_empty() {
        return;
    }
    unsafe {
        glViewport(x, bottom, width, height);
        glDisable(DEPTH_TEST);
        glMatrixMode(PROJECTION);
        glLoadIdentity();
        glOrtho(0., width as f64, height as f64, 0., -1., 1.);
        glMatrixMode(MODELVIEW);
        glLoadIdentity();
        glEnable(SCISSOR);
        glEnable(0x0be2); // blending
        glBlendFunc(0x0302, 0x0303);
    }
    for draw in ui.draws() {
        let clip = draw.clip;
        let left = clip.x.floor().clamp(0., width as f32) as i32;
        let top = clip.y.floor().clamp(0., height as f32) as i32;
        let right = (clip.x + clip.width).ceil().clamp(0., width as f32) as i32;
        let low = (clip.y + clip.height).ceil().clamp(0., height as f32) as i32;
        if right <= left || low <= top {
            continue;
        }
        let r = draw.rect;
        unsafe {
            glScissor(x + left, bottom + height - low, right - left, low - top);
            glColor4f(draw.color[0], draw.color[1], draw.color[2], draw.color[3]);
        }
        match &draw.content {
            gana_runtime::UiContent::Panel | gana_runtime::UiContent::Button(_) => {
                unsafe {
                    glBegin(QUADS);
                    for (a, b) in [
                        (r.x, r.y),
                        (r.x + r.width, r.y),
                        (r.x + r.width, r.y + r.height),
                        (r.x, r.y + r.height),
                    ] {
                        glVertex3f(a, b, 0.);
                    }
                    glEnd();
                }
                if let gana_runtime::UiContent::Button(text) = &draw.content {
                    if draw.focused {
                        border(r.x, r.y, r.width, r.height, 1.);
                    }
                    if !crate::ui_text::draw(text, r.x + 8., r.y, r.height, [1.; 4]) {
                        label(base, r.x + 8., r.y + (r.height - 16.) * 0.5, text, 1.);
                    }
                }
            }
            gana_runtime::UiContent::Label(text) => {
                if !crate::ui_text::draw(text, r.x, r.y, r.height, draw.color) {
                    label_rgba(base, r.x, r.y + (r.height - 16.) * 0.5, text, draw.color);
                }
            }
            gana_runtime::UiContent::Image(id) => {
                let texture = e.scene.assets.iter().find_map(|asset| {
                    let slot = asset
                        .mesh
                        .textures()
                        .iter()
                        .position(|t| t.content_id() == *id)?;
                    // UI is drawn directly to the display in encoded color space.
                    texture_id(asset, Some(slot), TextureUsage::Data)
                });
                if let Some(texture) = texture {
                    unsafe {
                        glEnable(TEXTURE_2D);
                        glBindTexture(TEXTURE_2D, texture);
                        glColor4f(1., 1., 1., draw.color[3]);
                        glBegin(QUADS);
                        for (u, v) in [(0., 0.), (1., 0.), (1., 1.), (0., 1.)] {
                            glTexCoord2f(u, v);
                            glVertex3f(r.x + u * r.width, r.y + v * r.height, 0.);
                        }
                        glEnd();
                        glDisable(TEXTURE_2D);
                    }
                } else {
                    label(base, r.x + 4., r.y + 4., "Missing image", 1.);
                }
            }
        }
    }
    if let Some(draw) = selected.and_then(|id| ui.draws().iter().find(|d| d.id == id)) {
        let r = draw.rect;
        unsafe {
            glDisable(SCISSOR);
        }
        border(r.x, r.y, r.width, r.height, 1.);
    }
    unsafe {
        glDisable(SCISSOR);
        glDisable(0x0be2);
    }
}
fn vertex(p: [f32; 3]) {
    unsafe {
        glVertex3f(p[0], p[1], p[2]);
    }
}
const P: [[f32; 3]; 8] = [
    [-0.5, -0.5, -0.5],
    [0.5, -0.5, -0.5],
    [0.5, 0.5, -0.5],
    [-0.5, 0.5, -0.5],
    [-0.5, -0.5, 0.5],
    [0.5, -0.5, 0.5],
    [0.5, 0.5, 0.5],
    [-0.5, 0.5, 0.5],
];
const FACES: [[usize; 4]; 6] = [
    [0, 1, 2, 3],
    [4, 5, 6, 7],
    [0, 4, 7, 3],
    [1, 5, 6, 2],
    [3, 2, 6, 7],
    [0, 1, 5, 4],
];
const EDGES: [[usize; 2]; 12] = [
    [0, 1],
    [1, 2],
    [2, 3],
    [3, 0],
    [4, 5],
    [5, 6],
    [6, 7],
    [7, 4],
    [0, 4],
    [1, 5],
    [2, 6],
    [3, 7],
];

pub(crate) use gana_core::builtin_cube_asset as cube_asset;
/// A material with alpha below one opts the object into sorted blending.
pub(crate) use gana_runtime::is_transparent_object as transparent_object;

fn object_visible(e: &Editor, id: u64) -> bool {
    !e.hidden_objects.contains(&id) && e.play.as_ref().is_none_or(|p| p.object_visible(id))
}

pub fn visibility_key(e: &Editor) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    for object in &e.render_scene().objects {
        object_visible(e, object.id).hash(&mut hash);
    }
    hash.finish()
}

pub fn shadow_geometry(e: &Editor, transforms: &[gana_core::Affine], clip: [f32; 16]) {
    shadow_geometry_tiles(e, transforms, clip, &BTreeMap::new(), None, None);
}

fn depth_mesh(asset: &gana_core::MeshAsset) {
    if let Some((buffers, _)) = mesh_buffer::prepare(asset.id, &asset.mesh) {
        mesh_buffer::draw(
            buffers,
            mesh_buffer::Run {
                slot: None,
                first: 0,
                count: (asset.mesh.triangles().len() * 3) as i32,
            },
        );
    } else {
        unsafe {
            glBegin(0x0004);
        }
        for triangle in asset.mesh.triangles() {
            for &index in triangle {
                vertex(asset.mesh.vertices()[index as usize]);
            }
        }
        unsafe {
            glEnd();
        }
    }
}

pub(crate) fn shadow_depth_material(
    asset: &gana_core::MeshAsset,
    material: Option<Material>,
    slot: Option<u32>,
    instanced: bool,
    vegetation: bool,
) -> bool {
    let surface = gana_runtime::resolve_render_surface(&asset.mesh, slot, material);
    let base = material_texture_id(
        asset.id,
        slot,
        gana_core::MaterialTextureChannel::BaseColor,
        || texture_id(asset, surface.base.map(|i| i as usize), TextureUsage::Color),
    );
    bind_texture(base);
    let enabled = if instanced {
        normal_preview::enable_depth_instances()
    } else {
        normal_preview::enable_depth_single()
    };
    let virtual_base = enabled && bind_virtual_maps(asset.id, slot, instanced, true);
    if enabled {
        normal_preview::set_depth_opacity(instanced, surface.material.base_color[3]);
    }
    if enabled
        && (base.is_some() || virtual_base)
        && surface.material.base_color[3] >= 1.
        && !(vegetation && VEGETATION_DEPTH_CUTOUTS_DISABLED.get())
    {
        normal_preview::set_alpha_cutoff(instanced, true, 0.5);
    }
    enabled
}

pub(crate) fn shadow_depth_mesh(
    asset: &gana_core::MeshAsset,
    material: Option<Material>,
    vegetation: bool,
) {
    if let Some((buffers, runs)) = mesh_buffer::prepare(asset.id, &asset.mesh) {
        for &run in runs.iter() {
            if !shadow_depth_material(asset, material, run.slot, false, vegetation) {
                normal_preview::disable();
                bind_texture(None);
                depth_mesh(asset);
                return;
            }
            mesh_buffer::draw(buffers, run);
        }
    } else {
        let mut current = None;
        for (index, triangle) in asset.mesh.triangles().iter().enumerate() {
            let slot = asset.mesh.triangle_materials().get(index).copied();
            if current != Some(slot) {
                if current.is_some() {
                    unsafe {
                        glEnd();
                    }
                }
                normal_preview::disable();
                if !shadow_depth_material(asset, material, slot, false, vegetation) {
                    normal_preview::disable();
                    bind_texture(None);
                    depth_mesh(asset);
                    return;
                }
                unsafe {
                    glBegin(0x0004);
                }
                current = Some(slot);
            }
            for &v in triangle {
                if let Some(uv) = asset.mesh.texcoords().get(v as usize) {
                    unsafe {
                        glTexCoord2f(uv[0], uv[1]);
                    }
                }
                vertex(asset.mesh.vertices()[v as usize]);
            }
        }
        if current.is_some() {
            unsafe {
                glEnd();
            }
        }
    }
    normal_preview::disable();
    bind_texture(None);
}

fn shadow_geometry_tiles(
    e: &Editor,
    transforms: &[gana_core::Affine],
    clip: [f32; 16],
    terrain: &BTreeMap<usize, Vec<gana_core::MeshAsset>>,
    hlod: Option<&gana_runtime::HlodSelection>,
    vegetation: Option<&VegetationFrame>,
) {
    instancing::begin_shadow_pass();
    let assets: HashMap<_, _> = e.render_scene().assets.iter().map(|a| (a.id, a)).collect();
    let groups =
        instancing::material_groups(e.render_scene().objects.iter().enumerate().filter_map(
            |(i, o)| {
                if terrain.contains_key(&i)
                    || !object_visible(e, o.id)
                    || hlod.is_some_and(|h| h.hidden.contains(&o.id))
                {
                    return None;
                }
                let asset = match o.mesh {
                    Some(id) => *assets.get(&id)?,
                    None => cube_asset(),
                };
                if !shadows::shadow_caster(o) {
                    return None;
                }
                shadows::intersects(clip, asset.mesh.bounds(), transforms[i])
                    .then_some((i, asset, o.material))
            },
        ));
    let mut drawn = vec![false; transforms.len()];
    for (asset, indices) in groups {
        for (number, chunk) in indices.chunks(instancing::MAX_INSTANCES).enumerate() {
            if chunk.len() < 2 {
                continue;
            }
            let Some((buffers, runs)) = mesh_buffer::prepare(asset.id, &asset.mesh) else {
                continue;
            };
            let worlds: Vec<_> = chunk.iter().map(|&i| transforms[i]).collect();
            let material = e.render_scene().objects[chunk[0]].material;
            let material_key = material.map(|m| m.all_factors().map(f32::to_bits));
            let Some(instances) =
                instancing::upload((asset.id, material_key, number, true), &worlds)
            else {
                continue;
            };
            let mut complete = true;
            for &run in runs.iter() {
                if !shadow_depth_material(asset, material, run.slot, true, false) {
                    complete = false;
                    break;
                }
                instancing::draw_shadow(buffers, instances, run, chunk.len());
            }
            normal_preview::disable();
            bind_texture(None);
            if !complete {
                continue;
            }
            for &i in chunk {
                drawn[i] = true;
            }
        }
    }
    for (i, (object, transform)) in e.render_scene().objects.iter().zip(transforms).enumerate() {
        if drawn[i]
            || !object_visible(e, object.id)
            || hlod.is_some_and(|h| h.hidden.contains(&object.id))
        {
            continue;
        }
        if let Some(tiles) = terrain.get(&i) {
            unsafe {
                glPushMatrix();
                glMultMatrixf(transform.matrix().as_ptr());
            }
            for tile in tiles {
                if shadows::intersects(clip, tile.mesh.bounds(), *transform) {
                    shadow_depth_mesh(tile, object.material, false);
                    TERRAIN_SHADOW_DRAWS.with(|count| count.set(count.get() + 1));
                }
            }
            unsafe {
                glPopMatrix();
            }
            continue;
        }
        let asset = object.mesh.and_then(|id| assets.get(&id).copied());
        if !shadows::shadow_caster(object) {
            continue;
        }
        let bounds = asset.map_or([[-0.5; 3], [0.5; 3]], |a| a.mesh.bounds());
        if !shadows::intersects(clip, bounds, *transform) {
            continue;
        }
        unsafe {
            glPushMatrix();
            glMultMatrixf(transform.matrix().as_ptr());
        }
        if let Some(asset) = asset {
            shadow_depth_mesh(asset, object.material, false);
        } else {
            unsafe {
                glBegin(QUADS);
            }
            for face in FACES {
                for index in face {
                    vertex(P[index]);
                }
            }
            unsafe {
                glEnd();
            }
        }
        unsafe {
            glPopMatrix();
        }
    }
    if let Some(hlod) = hlod {
        for proxy in &hlod.proxies {
            let Some(asset) = assets.get(&proxy.mesh) else {
                continue;
            };
            if !shadows::intersects(clip, asset.mesh.bounds(), proxy.transform) {
                continue;
            }
            unsafe {
                glPushMatrix();
                glMultMatrixf(proxy.transform.matrix().as_ptr());
            }
            shadow_depth_mesh(asset, None, false);
            unsafe {
                glPopMatrix();
            }
        }
    }
    if let Some(frame) = vegetation.filter(|_| !VEGETATION_SHADOWS_DISABLED.with(Cell::get)) {
        for &index in &frame.shadow_batches {
            let batch = &frame.batches[index];
            let Some(asset) = e.render_scene().asset(batch.mesh) else {
                continue;
            };
            let worlds: Vec<_> = batch
                .instances
                .iter()
                .filter(|instance| shadows::intersects(clip, asset.mesh.bounds(), instance.world))
                .map(|instance| instance.world)
                .collect();
            if worlds.is_empty() {
                continue;
            }
            VEGETATION_SHADOW_INSTANCES.with(|count| count.set(count.get() + worlds.len()));
            if let Some((buffers, runs)) = mesh_buffer::prepare(asset.id, &asset.mesh) {
                if let Some(instances) =
                    instancing::upload((asset.id, None, usize::MAX - index, true), &worlds)
                {
                    if normal_preview::enable_depth_instances() {
                        normal_preview::disable();
                        for &run in runs.iter() {
                            if shadow_depth_material(asset, batch.material, run.slot, true, true) {
                                instancing::draw_shadow(buffers, instances, run, worlds.len());
                            }
                        }
                        normal_preview::disable();
                        bind_texture(None);
                        continue;
                    }
                }
            }
            for world in worlds {
                unsafe {
                    glPushMatrix();
                    glMultMatrixf(world.matrix().as_ptr());
                }
                shadow_depth_mesh(asset, batch.material, true);
                unsafe {
                    glPopMatrix();
                }
            }
        }
    }
    normal_preview::disable();
    bind_texture(None);
}

fn bind_mesh_material(
    material_override: Option<Material>,
    asset: &gana_core::MeshAsset,
    slot: Option<u32>,
    light: SceneLighting,
    shadow: Option<shadows::Binding>,
    instanced: bool,
    cutout: bool,
) -> (Material, bool) {
    let surface = gana_runtime::resolve_render_surface(&asset.mesh, slot, material_override);
    use gana_core::MaterialTextureChannel as Channel;
    let base_id = material_texture_id(asset.id, slot, Channel::BaseColor, || {
        texture_id(asset, surface.base.map(|i| i as usize), TextureUsage::Color)
    });
    let normal_id = material_texture_id(asset.id, slot, Channel::Normal, || {
        surface
            .normal
            .and_then(|n| texture_id(asset, Some(n.texture as usize), TextureUsage::Normal))
    });
    let metallic_roughness_id =
        material_texture_id(asset.id, slot, Channel::MetallicRoughness, || {
            surface
                .metallic_roughness
                .and_then(|i| texture_id(asset, Some(i as usize), TextureUsage::Data))
        });
    let emissive_id = material_texture_id(asset.id, slot, Channel::Emissive, || {
        surface
            .extra
            .emissive
            .and_then(|i| texture_id(asset, Some(i as usize), TextureUsage::Color))
    });
    let occlusion_id = material_texture_id(asset.id, slot, Channel::Occlusion, || {
        surface
            .extra
            .occlusion
            .and_then(|o| texture_id(asset, Some(o.texture as usize), TextureUsage::Data))
    });
    bind_texture(base_id);
    let shader = normal_preview::enable_mode(
        normal_preview::PreviewTextures {
            normal: surface.normal,
            normal_id,
            metallic_roughness_id,
            emissive_id,
            occlusion_id,
            occlusion_strength: surface.extra.occlusion.map_or(1., |o| o.strength),
            has_base: base_id.is_some(),
        },
        surface.material,
        light,
        shadow,
        false,
        instanced,
    );
    let virtual_maps = shader && bind_virtual_maps(asset.id, slot, instanced, false);
    if shader
        && cutout
        && (base_id.is_some() || virtual_maps)
        && surface.material.base_color[3] >= 1.
        && !VEGETATION_CUTOUTS_DISABLED.get()
    {
        normal_preview::set_alpha_cutoff(instanced, false, 0.5);
    }
    (surface.material, shader)
}

fn water_render_material(override_material: Option<Material>, mut material: Material) -> Material {
    if let Some(override_material) = override_material {
        return override_material;
    }
    material.base_color[3] = 0.65;
    material
}

fn draw_water_preview(
    mesh: &gana_core::Mesh,
    material: Material,
    light: SceneLighting,
    shadow: Option<shadows::Binding>,
    refraction: Option<crate::water_refraction::Capture>,
) {
    let shader = normal_preview::enable(
        normal_preview::PreviewTextures::default(),
        material,
        light,
        shadow,
        false,
    );
    if shader {
        normal_preview::set_water_surface(refraction);
    }
    unsafe {
        glBegin(0x0004);
    }
    if !shader {
        surface(material, 1.);
    }
    for triangle in mesh.triangles() {
        for &index in triangle {
            let index = index as usize;
            let n = mesh.vertex_normals()[index];
            unsafe {
                glNormal3f(n[0], n[1], n[2]);
            }
            vertex(mesh.vertices()[index]);
        }
    }
    unsafe {
        glEnd();
    }
    normal_preview::disable();
}

fn draw_mesh(
    material_override: Option<Material>,
    asset: &gana_core::MeshAsset,
    light: SceneLighting,
    shadow: Option<shadows::Binding>,
) {
    draw_mesh_mode(material_override, asset, light, shadow, false);
}

fn draw_mesh_mode(
    material_override: Option<Material>,
    asset: &gana_core::MeshAsset,
    light: SceneLighting,
    shadow: Option<shadows::Binding>,
    cutout: bool,
) {
    if let Some((name, runs)) = mesh_buffer::prepare(asset.id, &asset.mesh) {
        for &run in runs.iter() {
            let (material, shader) = bind_mesh_material(
                material_override,
                asset,
                run.slot,
                light,
                shadow,
                false,
                cutout,
            );
            if shader {
                mesh_buffer::draw(name, run);
            } else {
                unsafe {
                    glBegin(0x0004);
                }
                for index in (run.first as usize / 3)..((run.first + run.count) as usize / 3) {
                    surface(material, asset.mesh.shades()[index]);
                    for &v in &asset.mesh.triangles()[index] {
                        if let Some(uv) = asset.mesh.texcoords().get(v as usize) {
                            unsafe {
                                glTexCoord2f(uv[0], uv[1]);
                            }
                        }
                        vertex(asset.mesh.vertices()[v as usize]);
                    }
                }
                unsafe {
                    glEnd();
                }
            }
            normal_preview::disable();
        }
    } else {
        // The compatibility path remains available if buffer allocation fails.
        let mut current = None;
        let mut shader = false;
        let mut material = Material::default();
        for (index, tri) in asset.mesh.triangles().iter().enumerate() {
            let slot = asset.mesh.triangle_materials().get(index).copied();
            if current != Some(slot) {
                if current.is_some() {
                    unsafe {
                        glEnd();
                    }
                }
                normal_preview::disable();
                (material, shader) = bind_mesh_material(
                    material_override,
                    asset,
                    slot,
                    light,
                    shadow,
                    false,
                    cutout,
                );
                unsafe {
                    glBegin(0x0004);
                }
                current = Some(slot);
            }
            if !shader {
                surface(material, asset.mesh.shades()[index]);
            }
            for &v in tri {
                let v = v as usize;
                if shader {
                    let n = asset
                        .mesh
                        .vertex_normals()
                        .get(v)
                        .copied()
                        .filter(|n| *n != [0.; 3])
                        .unwrap_or_else(|| asset.mesh.face_normals()[index]);
                    unsafe {
                        glNormal3f(n[0], n[1], n[2]);
                    }
                }
                if let Some(uv) = asset.mesh.texcoords().get(v) {
                    unsafe {
                        glTexCoord2f(uv[0], uv[1]);
                    }
                }
                vertex(asset.mesh.vertices()[v]);
            }
        }
        if current.is_some() {
            unsafe {
                glEnd();
            }
        }
        normal_preview::disable();
    }
}

fn draw_instances(
    e: &Editor,
    transforms: &[gana_core::Affine],
    asset: &gana_core::MeshAsset,
    indices: &[usize],
    chunk: usize,
    light: SceneLighting,
    shadow: Option<shadows::Binding>,
) -> bool {
    let Some((buffers, runs)) = mesh_buffer::prepare(asset.id, &asset.mesh) else {
        return false;
    };
    let worlds: Vec<_> = indices.iter().map(|&i| transforms[i]).collect();
    let material = e.render_scene().objects[indices[0]]
        .material
        .map(|m| m.all_factors().map(f32::to_bits));
    let Some(instances) = instancing::upload((asset.id, material, chunk, false), &worlds) else {
        return false;
    };
    for &run in runs.iter() {
        let (_, shader) = bind_mesh_material(
            e.render_scene().objects[indices[0]].material,
            asset,
            run.slot,
            light,
            shadow,
            true,
            false,
        );
        if !shader {
            normal_preview::disable();
            bind_texture(None);
            return false;
        }
        instancing::draw(buffers, instances, run, indices.len());
    }
    normal_preview::disable();
    bind_texture(None);
    true
}

struct VegetationFrame {
    batches: Vec<gana_runtime::RenderBatch>,
    frustum: gana_runtime::ViewFrustum,
    shadow_batches: Vec<usize>,
    shadow_bounds: Vec<([[f32; 3]; 2], gana_core::Affine)>,
}

fn prepare_vegetation(
    e: &Editor,
    transforms: &[gana_core::Affine],
    frustum: Option<gana_runtime::ViewFrustum>,
) -> Option<VegetationFrame> {
    let frustum = frustum?;
    let scene = e.render_scene();
    let batches = VEGETATION.with(|preview| {
        preview.borrow_mut().update(
            scene,
            transforms,
            e.camera.position.array(),
            if scene.lighting.shadows {
                None
            } else {
                Some(&frustum)
            },
        )
    });
    match batches {
        Ok(batches) => {
            VEGETATION_ERROR.with(|error| *error.borrow_mut() = None);
            let mut shadow_batches = Vec::new();
            let mut shadow_bounds = Vec::new();
            if scene.lighting.shadows {
                for (index, batch) in batches.iter().enumerate() {
                    let Some(asset) = scene.asset(batch.mesh) else {
                        continue;
                    };
                    let object = gana_core::SceneObject {
                        id: 0,
                        parent: None,
                        mesh: Some(batch.mesh),
                        material: batch.material,
                        name: String::new(),
                        transform: Default::default(),
                    };
                    if transparent_object(&object, Some(asset)) {
                        continue;
                    }
                    shadow_batches.push(index);
                    shadow_bounds.extend(
                        batch
                            .instances
                            .iter()
                            .map(|i| (asset.mesh.bounds(), i.world)),
                    );
                }
            }
            Some(VegetationFrame {
                batches,
                frustum,
                shadow_batches,
                shadow_bounds,
            })
        }
        Err(message) => {
            VEGETATION_ERROR
                .with(|error| *error.borrow_mut() = Some(format!("Vegetation preview: {message}")));
            None
        }
    }
}

fn draw_vegetation(
    e: &Editor,
    frame: Option<&VegetationFrame>,
    light: SceneLighting,
    shadow: Option<shadows::Binding>,
) {
    let Some(frame) = frame else { return };
    let scene = e.render_scene();
    for (index, batch) in frame.batches.iter().enumerate() {
        let Some(asset) = scene.asset(batch.mesh) else {
            continue;
        };
        let worlds: Vec<_> = batch
            .instances
            .iter()
            .filter(|instance| {
                frame
                    .frustum
                    .intersects_bounds(asset.mesh.bounds(), instance.world)
            })
            .map(|instance| instance.world)
            .collect();
        if worlds.is_empty() {
            continue;
        }
        let visible_count = worlds.len();
        let mut submitted = false;
        if let Some((buffers, runs)) = mesh_buffer::prepare(asset.id, &asset.mesh) {
            let material = batch.material.map(|m| m.all_factors().map(f32::to_bits));
            if let Some(instances) =
                instancing::upload((asset.id, material, usize::MAX - index, false), &worlds)
            {
                for &run in runs.iter() {
                    let (_, shader) = bind_mesh_material(
                        batch.material,
                        asset,
                        run.slot,
                        light,
                        shadow,
                        true,
                        true,
                    );
                    if !shader {
                        break;
                    }
                    instancing::draw(buffers, instances, run, worlds.len());
                    submitted = true;
                }
                normal_preview::disable();
                bind_texture(None);
            }
        }
        if !submitted {
            for world in worlds {
                unsafe {
                    glPushMatrix();
                    glMultMatrixf(world.matrix().as_ptr());
                }
                draw_mesh_mode(batch.material, asset, light, shadow, true);
                unsafe {
                    glPopMatrix();
                }
            }
        }
        VEGETATION_INSTANCES.with(|count| count.set(count.get() + visible_count));
    }
}

// Camera-oriented, translation-independent gradient matching the PBR environment.
fn cloud_noise(x: f32, y: f32) -> f32 {
    let hash = |a: f32, b: f32| ((a * 127.1 + b * 311.7).sin() * 43_758.547).fract().abs();
    let (ix, iy) = (x.floor(), y.floor());
    let smooth = |v: f32| v * v * (3. - 2. * v);
    let (u, v) = (smooth(x - ix), smooth(y - iy));
    let a = hash(ix, iy) * (1. - u) + hash(ix + 1., iy) * u;
    let b = hash(ix, iy + 1.) * (1. - u) + hash(ix + 1., iy + 1.) * u;
    a * (1. - v) + b * v
}

fn sky_background(camera: crate::math::Camera, width: i32, height: i32, light: SceneLighting) {
    if crate::sky::draw(camera, width, height, light, crate::bloom::linear_output()) {
        return;
    }
    let (right, up, forward) = camera.basis();
    let t = (45.0_f32.to_radians() * 0.5).tan();
    let aspect = width as f32 / height.max(1) as f32;
    let env = light.environment;
    let hdr = crate::bloom::linear_output();
    let exposure = light.exposure.exp2();
    unsafe {
        glDisable(DEPTH_TEST);
        glDepthMask(0);
        glMatrixMode(PROJECTION);
        glPushMatrix();
        glLoadIdentity();
        glMatrixMode(MODELVIEW);
        glPushMatrix();
        glLoadIdentity();
        for row in 0..40 {
            glBegin(0x0005);
            for col in 0..=64 {
                for r in [row, row + 1] {
                    let x = col as f32 / 32. - 1.;
                    let y = r as f32 / 20. - 1.;
                    let direction = (forward + right * (x * t * aspect) + up * (y * t)).unit();
                    let blend = (direction.1 * 0.5 + 0.5).clamp(0., 1.);
                    let clouds = if direction.1 > 0.025 {
                        let scale = 1. / direction.1.max(0.08);
                        let (cx, cy) = (direction.0 * scale * 1.8, direction.2 * scale * 1.8);
                        let noise =
                            cloud_noise(cx, cy) * 0.7 + cloud_noise(cx * 2.1 + 9., cy * 2.1) * 0.3;
                        ((noise - 0.55) * 3.5).clamp(0., 0.7)
                            * ((direction.1 - 0.025) * 12.).clamp(0., 1.)
                    } else {
                        0.
                    };
                    let rgb: [f32; 3] = std::array::from_fn(|i| {
                        let sky = env.ground[i] * (1. - blend) + env.sky[i] * blend;
                        let c = ((sky * (1. - clouds)
                            + env.sky[i].max(env.ground[i]) * clouds * 1.5)
                            * exposure)
                            .min(1.);
                        if hdr {
                            c
                        } else if c <= 0.0031308 {
                            12.92 * c
                        } else {
                            1.055 * c.powf(1. / 2.4) - 0.055
                        }
                    });
                    glColor3f(rgb[0], rgb[1], rgb[2]);
                    glVertex3f(x, y, 0.);
                }
            }
            glEnd();
        }
        let sun = V3::from(light.direction).unit();
        if let Some((sx, sy)) =
            camera.project(camera.position + sun * 100., width as f32, height as f32)
        {
            let cx = sx / width as f32 * 2. - 1.;
            let cy = 1. - sy / height as f32 * 2.;
            let radius = 0.018 / t;
            glColor3f(1., 0.93, 0.75);
            glBegin(0x0006);
            glVertex3f(cx, cy, 0.);
            for i in 0..=32 {
                let a = i as f32 * std::f32::consts::TAU / 32.;
                glVertex3f(cx + a.cos() * radius / aspect, cy + a.sin() * radius, 0.);
            }
            glEnd();
        }
        glPopMatrix();
        glMatrixMode(PROJECTION);
        glPopMatrix();
        glMatrixMode(MODELVIEW);
        glDepthMask(1);
        glEnable(DEPTH_TEST);
    }
}

fn world(
    e: &Editor,
    transforms: &[gana_core::Affine],
    visible: &[(usize, Option<&gana_core::MeshAsset>)],
    terrain: &BTreeMap<usize, Vec<gana_core::MeshAsset>>,
    hlod: Option<&gana_runtime::HlodSelection>,
    frustum: &Frustum,
    vegetation: Option<&VegetationFrame>,
) {
    VEGETATION_INSTANCES.with(|count| count.set(0));
    PARTICLE_VIEW.with(|view| view.borrow_mut().clear());
    HLOD_DRAWS.with(|count| count.set(0));
    TERRAIN_DRAWS.with(|count| count.set(0));
    let (right, up, forward) = e.camera.basis();
    normal_preview::set_view_up([right.1, up.1, -forward.1], e.camera.position.1);
    normal_preview::set_surface_wetness(e.preview_weather().map_or(0., |weather| weather.wetness));
    LIGHT_HISTORY.with(|history| {
        let mut history = history.borrow_mut();
        history.0 = light_selection::select(
            e.render_scene().point_lights.iter().copied(),
            e.camera,
            frustum,
            history.0,
            e.point_light_index,
        );
        history.1 = light_selection::select(
            e.render_scene().spot_lights.iter().map(|light| light.point),
            e.camera,
            frustum,
            history.1,
            e.spot_light_index,
        );
        let mut points = [gana_core::PointLight::default(); light_selection::PREVIEW_LIGHTS];
        let mut spots = [gana_core::SpotLight::default(); light_selection::PREVIEW_LIGHTS];
        for (slot, &index) in points.iter_mut().zip(history.0.indices()) {
            *slot = e.render_scene().point_lights[index];
        }
        for (slot, &index) in spots.iter_mut().zip(history.1.indices()) {
            *slot = e.render_scene().spot_lights[index];
        }
        normal_preview::set_point_lights(
            &points[..history.0.indices().len()],
            e.camera.view_matrix(),
        );
        normal_preview::set_spot_lights(
            &spots[..history.1.indices().len()],
            e.camera.view_matrix(),
        );
    });
    let direction = V3::from(e.render_scene().lighting.direction).unit();
    let light = SceneLighting {
        direction: [
            right.dot(direction),
            up.dot(direction),
            -forward.dot(direction),
        ],
        ..e.preview_lighting()
    };
    let shadow = if e.render_scene().lighting.shadows {
        shadows::binding(e.camera)
    } else {
        None
    };
    if !e.player_mode && e.play.is_none() {
        if let Some(camera) = e.scene.scene_camera {
            let camera = crate::math::Camera {
                position: V3::from(camera.position),
                yaw: camera.yaw,
                pitch: camera.pitch,
                roll: 0.,
                vertical_fov: 45.,
            };
            unsafe {
                glBegin(LINES);
            }
            color(0.8);
            for [a, b] in camera.frustum_lines() {
                vertex(a.array());
                vertex(b.array());
            }
            unsafe {
                glEnd();
            }
        }
    }
    if !e.player_mode && e.grid_visible {
        unsafe {
            glBegin(LINES);
        }
        for i in -50..=50 {
            let c = if i == 0 {
                0.40
            } else if i % 5 == 0 {
                0.23
            } else {
                0.13
            };
            color(c);
            let n = i as f32;
            vertex([n, 0., -50.]);
            vertex([n, 0., 50.]);
            vertex([-50., 0., n]);
            vertex([50., 0., n]);
        }
        unsafe {
            glEnd();
        }
    }
    // Draw over the grid before scene objects so shadows remain visible on its lines.
    if !e.player_mode
        && shadow.is_some()
        && e.render_scene().lighting.direction[1] > 0.001
        && light.intensity > 0.
    {
        let shader = normal_preview::enable(
            normal_preview::PreviewTextures::default(),
            Material::default(),
            light,
            shadow,
            true,
        );
        if shader {
            unsafe {
                glEnable(0x0be2);
                glBlendFunc(0x0302, 0x0303);
                glDisable(DEPTH_TEST);
                glDepthMask(0);
                glBegin(QUADS);
                glNormal3f(0., 1., 0.);
            }
            for p in [
                [-50., 0., -50.],
                [-50., 0., 50.],
                [50., 0., 50.],
                [50., 0., -50.],
            ] {
                vertex(p);
            }
            unsafe {
                glEnd();
                glDepthMask(1);
                glEnable(DEPTH_TEST);
                glDisable(0x0be2);
            }
        }
        normal_preview::disable();
    }
    // All water instances share the same local wave field for this frame.
    let play_water_mesh = e.play.as_ref().and_then(|play| {
        visible
            .iter()
            .any(|&(i, _)| e.render_scene().objects[i].mesh == Some(gana_core::water_mesh_id()))
            .then(|| gana_core::water_wave_mesh(play.water_waves(), play.water_seconds(), 24).ok())
            .flatten()
    });
    // Keep the selection outline and transparent objects on the individual path.
    let groups = instancing::material_groups(visible.iter().filter_map(|&(i, asset)| {
        if terrain.contains_key(&i)
            || play_water_mesh.is_some()
                && e.render_scene().objects[i].mesh == Some(gana_core::water_mesh_id())
            || e.water_preview
                .as_ref()
                .is_some_and(|p| p.object == e.render_scene().objects[i].id)
            || transparent_object(&e.render_scene().objects[i], asset)
            || e.play.is_none() && !e.player_mode && e.selected == Some(i)
        {
            return None;
        }
        let object = &e.render_scene().objects[i];
        let asset = if object.mesh.is_none() {
            Some(cube_asset())
        } else {
            asset
        };
        asset.map(|a| (i, a, object.material))
    }));
    let mut drawn = vec![false; transforms.len()];
    for (asset, indices) in groups {
        for (number, chunk) in indices.chunks(instancing::MAX_INSTANCES).enumerate() {
            if chunk.len() >= 2
                && draw_instances(e, transforms, asset, chunk, number, light, shadow)
            {
                for &i in chunk {
                    drawn[i] = true;
                }
            }
        }
    }
    // Transparent objects must follow opaque depth writes and blend back to front.
    let (mut opaque, mut transparent): (Vec<_>, Vec<_>) = visible
        .iter()
        .copied()
        .partition(|&(i, asset)| !transparent_object(&e.render_scene().objects[i], asset));
    let depth = |(i, asset): &(usize, Option<&gana_core::MeshAsset>)| {
        gana_runtime::transparent_sort_depth(
            transforms[*i],
            asset.map(|a| a.mesh.bounds()),
            e.camera.position.array(),
            forward.array(),
        )
    };
    transparent.sort_by(|a, b| depth(b).total_cmp(&depth(a)));
    let opaque_count = opaque.len();
    let object_count = opaque.len() + transparent.len();
    let needs_refraction = transparent
        .iter()
        .any(|(i, _)| e.render_scene().objects[*i].mesh == Some(gana_core::water_mesh_id()));
    opaque.extend(transparent);
    let mut refraction = None;
    for (order, (i, asset)) in opaque.into_iter().enumerate() {
        if order == opaque_count {
            draw_vegetation(e, vegetation, light, shadow);
        }
        if order == opaque_count && needs_refraction {
            refraction = crate::water_refraction::capture(e.render_scene().post_processing);
        }
        if drawn[i] {
            continue;
        }
        let blended = transparent_object(&e.render_scene().objects[i], asset);
        if blended {
            unsafe {
                glEnable(0x0be2);
                glBlendFunc(0x0302, 0x0303);
                glDepthMask(0);
            }
        }
        let transform = &transforms[i];
        unsafe {
            glPushMatrix();
            glMultMatrixf(transform.matrix().as_ptr());
        }
        if let Some(preview) = e.water_preview.as_ref().filter(|p| {
            e.play.is_none() && !e.player_mode && p.object == e.render_scene().objects[i].id
        }) {
            let material = water_render_material(
                e.render_scene().objects[i].material,
                preview.mesh.materials()[0],
            );
            draw_water_preview(&preview.mesh, material, light, shadow, refraction);
        } else if let Some(mesh) = play_water_mesh
            .as_ref()
            .filter(|_| e.render_scene().objects[i].mesh == Some(gana_core::water_mesh_id()))
        {
            let material =
                water_render_material(e.render_scene().objects[i].material, mesh.materials()[0]);
            draw_water_preview(mesh, material, light, shadow, refraction);
        } else if e.render_scene().objects[i].mesh == Some(gana_core::water_mesh_id()) {
            if let Some(asset) = asset {
                let material = water_render_material(
                    e.render_scene().objects[i].material,
                    asset.mesh.materials()[0],
                );
                draw_water_preview(&asset.mesh, material, light, shadow, refraction);
            }
        } else if let Some(tiles) = terrain.get(&i) {
            for tile in tiles {
                if frustum.intersects(tile.mesh.bounds(), *transform) {
                    draw_mesh(e.render_scene().objects[i].material, tile, light, shadow);
                    TERRAIN_DRAWS.with(|count| count.set(count.get() + 1));
                }
            }
        } else if let Some(asset) = asset {
            draw_mesh(e.render_scene().objects[i].material, asset, light, shadow);
        } else {
            unsafe {
                glDisable(TEXTURE_2D);
            }
            let material = e.render_scene().objects[i].material.unwrap_or_default();
            let shader = normal_preview::enable(
                normal_preview::PreviewTextures::default(),
                material,
                light,
                shadow,
                false,
            );
            unsafe {
                glBegin(QUADS);
            }
            let normals = [
                [0., 0., -1.],
                [0., 0., 1.],
                [-1., 0., 0.],
                [1., 0., 0.],
                [0., 1., 0.],
                [0., -1., 0.],
            ];
            for ((face, c), n) in FACES
                .iter()
                .zip([0.48, 0.62, 0.40, 0.52, 0.78, 0.32])
                .zip(normals)
            {
                if shader {
                    unsafe {
                        glNormal3f(n[0], n[1], n[2]);
                    }
                } else {
                    surface(material, c);
                }
                for &v in face {
                    vertex(P[v]);
                }
            }
            unsafe {
                glEnd();
            }
        }
        unsafe {
            glDisable(TEXTURE_2D);
        }
        normal_preview::disable();
        if blended {
            unsafe {
                glDepthMask(1);
                glDisable(0x0be2);
            }
        }
        if e.play.is_none()
            && !e.player_mode
            && e.selected == Some(i)
            && asset.is_none_or(|a| e.scene.terrain(a.id).is_none())
        {
            unsafe {
                glPushMatrix();
            }
            if let Some(asset) = asset {
                let [min, max] = asset.mesh.bounds();
                unsafe {
                    glTranslatef(
                        (min[0] + max[0]) * 0.5,
                        (min[1] + max[1]) * 0.5,
                        (min[2] + max[2]) * 0.5,
                    );
                    glScalef(max[0] - min[0], max[1] - min[1], max[2] - min[2]);
                }
            }
            unsafe {
                glScalef(1.008, 1.008, 1.008);
                glDepthMask(0);
                glEnable(0x0be2);
                glBlendFunc(0x0302, 0x0303);
                glEnable(0x0b20);
                glLineWidth(1.);
                glColor4f(0.46, 0.73, 0.88, 0.72);
                glBegin(LINES);
            }
            for edge in EDGES {
                vertex(P[edge[0]]);
                vertex(P[edge[1]]);
            }
            unsafe {
                glEnd();
                glLineWidth(1.);
                glDisable(0x0b20);
                glDisable(0x0be2);
                glDepthMask(1);
                glPopMatrix();
            }
        }
        unsafe {
            glPopMatrix();
        }
    }
    if opaque_count == object_count {
        draw_vegetation(e, vegetation, light, shadow);
    }
    if let Some(hlod) = hlod {
        for proxy in &hlod.proxies {
            let Some(asset) = e.render_scene().asset(proxy.mesh) else {
                continue;
            };
            if !frustum.intersects(asset.mesh.bounds(), proxy.transform) {
                continue;
            }
            unsafe {
                glPushMatrix();
                glMultMatrixf(proxy.transform.matrix().as_ptr());
            }
            draw_mesh(None, asset, light, shadow);
            HLOD_DRAWS.with(|count| count.set(count.get() + 1));
            normal_preview::disable();
            unsafe {
                glPopMatrix();
            }
        }
    }
    if (e.play.is_some() || e.particle_preview.is_some()) && !e.particle_instances.is_empty() {
        // Camera-facing alpha quads, sorted across emitters.
        PARTICLE_VIEW.with(|view| {
            let mut view = view.borrow_mut();
            view.prepare(
                &e.particle_instances,
                &e.particle_batches,
                frustum,
                e.camera.position,
                forward,
            );
            if view.instances().is_empty() {
                return;
            }
            unsafe {
                glDisable(TEXTURE_2D);
                glEnable(0x0be2);
                glBlendFunc(0x0302, 0x0303);
                glDepthMask(0);
            }
            let textures: HashMap<_, _> = e
                .scene
                .particle_emitters
                .iter()
                .filter_map(|emitter| emitter.settings.sprite_texture.as_ref())
                .map(|texture| (texture.content_id(), texture))
                .collect();
            let mut bound = (gana_core::ParticleSprite::Square, None);
            unsafe {
                glBegin(QUADS);
            }
            for particle in view.instances() {
                let key = (particle.sprite, particle.sprite_texture_id);
                if key != bound {
                    unsafe {
                        glEnd();
                    }
                    bound = key;
                    if let Some(texture_id) = particle.sprite_texture_id {
                        let id = textures
                            .get(&texture_id)
                            .and_then(|texture| texture_resource_id(texture, TextureUsage::Color));
                        bind_texture(id);
                    } else if bound.0 == gana_core::ParticleSprite::Soft {
                        let soft_texture = soft_particle_texture();
                        unsafe {
                            if soft_texture != 0 {
                                glEnable(TEXTURE_2D);
                                glBindTexture(TEXTURE_2D, soft_texture);
                            }
                        }
                    } else {
                        unsafe {
                            glDisable(TEXTURE_2D);
                        }
                    }
                    unsafe {
                        glBegin(QUADS);
                    }
                }
                let center = V3::from(particle.position);
                let r = right * (particle.size * 0.5);
                let u = up * (particle.size * 0.5);
                unsafe {
                    glColor4f(
                        particle.color[0],
                        particle.color[1],
                        particle.color[2],
                        particle.color[3],
                    );
                }
                for (corner, uv) in [
                    (center - r - u, [0., 1.]),
                    (center + r - u, [1., 1.]),
                    (center + r + u, [1., 0.]),
                    (center - r + u, [0., 0.]),
                ] {
                    unsafe {
                        glTexCoord2f(uv[0], uv[1]);
                    }
                    vertex(corner.array());
                }
            }
            unsafe {
                glEnd();
                glDisable(TEXTURE_2D);
                glBindTexture(TEXTURE_2D, 0);
                glDepthMask(1);
                glDisable(0x0be2);
            }
        });
    }
    if e.play.is_none() && !e.player_mode && e.decal_projector_visible {
        if let Ok(projector) = e.view_decal_projector() {
            let corner = |bits: usize| {
                projector.point(std::array::from_fn(|i| {
                    e.view_decal_size[i] * if bits & (1 << i) == 0 { -0.5 } else { 0.5 }
                }))
            };
            unsafe {
                glDisable(0x0b71);
                glBegin(LINES);
            }
            color(0.9);
            for bits in 0..8 {
                for axis in 0..3 {
                    if bits & (1 << axis) == 0 {
                        vertex(corner(bits));
                        vertex(corner(bits | (1 << axis)));
                    }
                }
            }
            unsafe {
                glEnd();
                glEnable(0x0b71);
            }
        }
    }
    if e.play.is_none() && !e.player_mode {
        if let Some(index) = e.selected_zone_index() {
            let zone = e.render_scene().audio_zones[index];
            if let Some(world) = e.selected.and_then(|i| transforms.get(i)) {
                let center = V3::from(world.point([0.; 3]));
                unsafe {
                    glBegin(LINES);
                }
                for (radius, shade) in [(zone.inner_radius, 0.85), (zone.outer_radius, 0.5)] {
                    color(shade);
                    for plane in 0..3 {
                        let circle = |step: usize| {
                            let (s, c) = (step as f32 * std::f32::consts::TAU / 48.).sin_cos();
                            let mut offset = [0.; 3];
                            offset[(plane + 1) % 3] = c * radius;
                            offset[(plane + 2) % 3] = s * radius;
                            (center + V3::from(offset)).array()
                        };
                        for step in 0..48 {
                            vertex(circle(step));
                            vertex(circle(step + 1));
                        }
                    }
                }
                unsafe {
                    glEnd();
                }
            }
        }
    }
    if e.physics_debug || (e.selected.is_some() && e.play.is_none()) {
        let selected = e
            .selected
            .and_then(|i| e.render_scene().objects.get(i))
            .map(|o| o.id);
        let indices: HashMap<_, _> = e
            .scene
            .objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o.id, i))
            .collect();
        for collider in &e.render_scene().box_colliders {
            if !e.physics_debug && selected != Some(collider.object) {
                continue;
            }
            if let Some(world) = indices
                .get(&collider.object)
                .and_then(|i| transforms.get(*i))
            {
                unsafe {
                    glPushMatrix();
                    glMultMatrixf(world.matrix().as_ptr());
                    glBegin(LINES);
                }
                color(if collider.trigger { 0.5 } else { 0.9 });
                let corner = |bits: usize| {
                    std::array::from_fn(|i| {
                        if bits & (1 << i) == 0 {
                            -collider.half_extents[i]
                        } else {
                            collider.half_extents[i]
                        }
                    })
                };
                for bits in 0..8 {
                    for axis in 0..3 {
                        if bits & (1 << axis) == 0 {
                            vertex(corner(bits));
                            vertex(corner(bits | (1 << axis)));
                        }
                    }
                }
                unsafe {
                    glEnd();
                    glPopMatrix();
                }
            }
        }
    }
    if let Some(play) = &e.play {
        if matches!(
            e.play_rig.mode,
            gana_runtime::CameraMode::ThirdPerson | gana_runtime::CameraMode::Scene
        ) {
            let [x, y, z] = play.render_position();
            unsafe {
                glBegin(LINES);
            }
            color(0.9);
            for level in [0.25, 1.35] {
                for i in 0..16 {
                    let point = |n: usize| {
                        let a = n as f32 * std::f32::consts::TAU / 16.;
                        [x + 0.25 * a.cos(), y + level, z + 0.25 * a.sin()]
                    };
                    vertex(point(i));
                    vertex(point(i + 1));
                }
            }
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.;
                let (dx, dz) = (0.25 * a.cos(), 0.25 * a.sin());
                vertex([x, y, z]);
                vertex([x + dx, y + 0.25, z + dz]);
                vertex([x + dx, y + 0.25, z + dz]);
                vertex([x + dx, y + 1.35, z + dz]);
                vertex([x + dx, y + 1.35, z + dz]);
                vertex([x, y + 1.6, z]);
            }
            unsafe {
                glEnd();
            }
        }
    }
    if let (Some(path), Some(index)) = (&e.terrain_path, e.selected) {
        if e.render_scene()
            .objects
            .get(index)
            .is_some_and(|o| o.id == path.object)
        {
            if let Some(world) = transforms.get(index) {
                unsafe {
                    glPushMatrix();
                    glMultMatrixf(world.matrix().as_ptr());
                    glBegin(LINES);
                }
                color(1.);
                for pair in path.points.windows(2) {
                    for p in pair {
                        vertex([p[0], p[1] + 0.05, p[2]]);
                    }
                }
                for p in &path.points {
                    vertex([p[0] - 0.2, p[1] + 0.05, p[2]]);
                    vertex([p[0] + 0.2, p[1] + 0.05, p[2]]);
                    vertex([p[0], p[1] + 0.05, p[2] - 0.2]);
                    vertex([p[0], p[1] + 0.05, p[2] + 0.2]);
                }
                unsafe {
                    glEnd();
                    glPopMatrix();
                }
            }
        }
    }
    if let (Some(brush), Some(hit), Some(index)) = (e.terrain_brush, e.terrain_hover, e.selected) {
        if let (Some(world), Some(field)) = (
            transforms.get(index),
            e.render_scene()
                .objects
                .get(index)
                .and_then(|o| o.mesh)
                .and_then(|id| e.render_scene().terrain(id)),
        ) {
            unsafe {
                glPushMatrix();
                glMultMatrixf(world.matrix().as_ptr());
                glBegin(LINES);
            }
            color(1.);
            for i in 0..64 {
                let point = |step: usize| {
                    let a = step as f32 * std::f32::consts::TAU / 64.;
                    let x = hit[0] + a.cos() * brush.radius;
                    let z = hit[2] + a.sin() * brush.radius;
                    field.sample(x, z).map(|y| [x, y + 0.03, z])
                };
                if let (Some(a), Some(b)) = (point(i), point(i + 1)) {
                    vertex(a);
                    vertex(b);
                }
            }
            unsafe {
                glEnd();
                glPopMatrix();
            }
        }
    }
    if e.lighting_view {
        // Show every light center so another light can be selected in the viewport.
        unsafe {
            glBegin(LINES);
        }
        color(0.65);
        for (index, light) in e.render_scene().point_lights.iter().enumerate() {
            if e.point_light_index == Some(index) {
                continue;
            }
            let center = V3::from(light.position);
            if !frustum.intersects_sphere(center, 0.5) {
                continue;
            }
            let size = ((center - e.camera.position).length() * 0.012).clamp(0.08, 0.5);
            for axis in 0..3 {
                let mut offset = [0.; 3];
                offset[axis] = size;
                vertex((center - V3::from(offset)).array());
                vertex((center + V3::from(offset)).array());
            }
        }
        for (index, light) in e.render_scene().spot_lights.iter().enumerate() {
            if e.spot_light_index == Some(index) {
                continue;
            }
            let center = V3::from(light.point.position);
            if !frustum.intersects_sphere(center, 0.5) {
                continue;
            }
            let size = ((center - e.camera.position).length() * 0.012).clamp(0.08, 0.5);
            for axis in 0..3 {
                let mut offset = [0.; 3];
                offset[axis] = size;
                vertex((center - V3::from(offset)).array());
                vertex((center + V3::from(offset)).array());
            }
        }
        unsafe {
            glEnd();
        }
        if let Some(light) = e
            .spot_light_index
            .and_then(|i| e.render_scene().spot_lights.get(i))
        {
            let center = V3::from(light.point.position);
            let direction = V3::from(light.direction).unit();
            let reference = if direction.1.abs() < 0.9 {
                V3(0., 1., 0.)
            } else {
                V3(1., 0., 0.)
            };
            let right = direction.cross(reference).unit();
            let up = direction.cross(right).unit();
            let (s, c) = light.outer_angle.to_radians().sin_cos();
            let end = center + direction * (light.point.radius * c);
            let radius = light.point.radius * s;
            let ring = |step: usize| {
                let (a, b) = (step as f32 * std::f32::consts::TAU / 48.).sin_cos();
                (end + (right * b + up * a) * radius).array()
            };
            unsafe {
                glBegin(LINES);
            }
            color(0.7);
            for step in 0..48 {
                vertex(ring(step));
                vertex(ring(step + 1));
                if step % 12 == 0 {
                    vertex(center.array());
                    vertex(ring(step));
                }
            }
            unsafe {
                glEnd();
            }
        }
        if let Some(light) = e
            .point_light_index
            .and_then(|i| e.render_scene().point_lights.get(i))
        {
            let center = V3::from(light.position);
            unsafe {
                glBegin(LINES);
            }
            color(0.4);
            for plane in 0..3 {
                let circle = |step: usize| {
                    let angle = step as f32 * std::f32::consts::TAU / 48.;
                    let (s, c) = angle.sin_cos();
                    let mut offset = [0.; 3];
                    offset[(plane + 1) % 3] = c * light.radius;
                    offset[(plane + 2) % 3] = s * light.radius;
                    (center + V3::from(offset)).array()
                };
                for step in 0..48 {
                    vertex(circle(step));
                    vertex(circle(step + 1));
                }
            }
            color(0.95);
            for axis in 0..3 {
                let mut offset = [0.; 3];
                offset[axis] = (light.radius * 0.04).clamp(0.08, 0.5);
                vertex((center - V3::from(offset)).array());
                vertex((center + V3::from(offset)).array());
            }
            unsafe {
                glEnd();
            }
        }
    }
}

fn draw_navigation(e: &Editor, transforms: &[gana_core::Affine]) {
    if e.play.is_some() {
        return;
    }
    let Some(preview) = &e.navigation_preview else {
        return;
    };
    let Some(index) = e
        .scene
        .objects
        .iter()
        .position(|object| object.id == preview.object && object.mesh == Some(preview.mesh))
    else {
        return;
    };
    let Some(transform) = transforms.get(index) else {
        return;
    };
    unsafe {
        glPushMatrix();
        glMultMatrixf(transform.matrix().as_ptr());
        glDisable(TEXTURE_2D);
        glBegin(LINES);
    }
    color(0.85);
    let vertices = preview.navigation.vertices();
    for polygon in preview.navigation.polygons() {
        for i in 0..polygon.len() {
            for &index in &[polygon[i], polygon[(i + 1) % polygon.len()]] {
                let mut p = vertices[index as usize];
                p[1] += 0.03;
                vertex(p);
            }
        }
    }
    unsafe {
        glEnd();
        glPopMatrix();
    }
}
fn graph_canvas(e: &Editor, x: f32, y: f32, width: f32, height: f32, base: u32) {
    use crate::graph_editor::{ports, title, Port, HEIGHT, WIDTH};
    use gana_runtime::NodeKind;
    let graph = &e.graph;
    rgb_rect(x, y, width, height, [0.045, 0.05, 0.06]);
    unsafe {
        glColor3f(0.14, 0.15, 0.17);
        glBegin(0x0000);
        let ox = (-graph.pan[0]).rem_euclid(24.);
        let oy = (-graph.pan[1]).rem_euclid(24.);
        let mut py = oy;
        while py < height {
            let mut px = ox;
            while px < width {
                glVertex3f(x + px, y + py, 0.);
                px += 24.;
            }
            py += 24.;
        }
        glEnd();
    }
    let point = |id: u32, offset: [f32; 2]| {
        graph.positions.get(&id).map(|p| {
            [
                x + p[0] - graph.pan[0] + offset[0],
                y + p[1] - graph.pan[1] + offset[1],
            ]
        })
    };
    let port_point = |id: u32, port: Port| {
        let kind = graph.graph.nodes.iter().find(|n| n.id == id)?.kind;
        let offset = ports(kind).into_iter().find(|(p, _)| *p == port)?.1;
        point(id, offset)
    };
    for link in &graph.graph.exec {
        if let (Some(a), Some(b)) = (
            port_point(link.from, Port::ExecOut(link.port)),
            port_point(link.to, Port::ExecIn),
        ) {
            graph_wire(a, b, [0.78, 0.70, 0.54]);
        }
    }
    for link in &graph.graph.data {
        if let (Some(a), Some(b)) = (
            port_point(link.from, Port::DataOut),
            port_point(link.to, Port::DataIn(link.input)),
        ) {
            graph_wire(a, b, [0.36, 0.65, 0.85]);
        }
    }
    for node in &graph.graph.nodes {
        let Some([nx, ny]) = point(node.id, [0.; 2]) else {
            continue;
        };
        let accent = match node.kind {
            NodeKind::Start
            | NodeKind::Tick
            | NodeKind::Interact
            | NodeKind::InteractObject(_)
            | NodeKind::UiClick(_)
            | NodeKind::CinematicMarker
            | NodeKind::NamedCinematicMarker(_)
            | NodeKind::EveryTicks(_)
            | NodeKind::AfterTicks(_) => [0.76, 0.34, 0.31],
            NodeKind::Branch | NodeKind::Greater | NodeKind::Not | NodeKind::And | NodeKind::Or => {
                [0.57, 0.43, 0.78]
            }
            kind if kind.output().is_some() => [0.28, 0.55, 0.78],
            _ => [0.24, 0.60, 0.51],
        };
        let selected = graph.selected == Some(node.id) || graph.trace.contains(&node.id);
        let edge = if selected { accent } else { [0.22, 0.24, 0.28] };
        rounded_rect(nx, ny, WIDTH, HEIGHT, 7., edge);
        rounded_rect(
            nx + 1.5,
            ny + 1.5,
            WIDTH - 3.,
            HEIGHT - 3.,
            6.,
            [
                0.095 + accent[0] * 0.025,
                0.105 + accent[1] * 0.025,
                0.12 + accent[2] * 0.025,
            ],
        );
        rounded_rect(
            nx + 2.,
            ny + 2.,
            WIDTH - 4.,
            23.,
            5.,
            [accent[0] * 0.78, accent[1] * 0.78, accent[2] * 0.78],
        );
        let name: String = title(node.kind).chars().take(21).collect();
        label(base, nx + 8., ny + 5., &name, 0.95);
        for (port, at) in ports(node.kind) {
            let px = nx + at[0];
            let py = ny + at[1];
            let text = match port {
                Port::ExecIn => "In".into(),
                Port::ExecOut(gana_runtime::ExecPort::Next) => "Next".into(),
                Port::ExecOut(gana_runtime::ExecPort::True) => "True".into(),
                Port::ExecOut(gana_runtime::ExecPort::False) => "False".into(),
                Port::DataIn(i) => format!("Input {}", i + 1),
                Port::DataOut => "Value".into(),
            };
            let port_color = if graph.pending == Some((node.id, port)) {
                [1., 1., 1.]
            } else if matches!(port, Port::ExecIn | Port::ExecOut(_)) {
                [0.80, 0.72, 0.57]
            } else {
                [0.37, 0.67, 0.87]
            };
            rounded_rect(px - 4., py - 4., 8., 8., 4., port_color);
            label(
                base,
                if at[0] == 0. { px + 9. } else { px - 48. },
                py - 7.,
                &text,
                0.8,
            );
        }
    }
    if e.workspace != crate::editor_chrome::Workspace::Scripting {
        label(
            base,
            x + 14.,
            y + 10.,
            "Graph editor  /  Ctrl+P to add nodes  /  Drag headers  /  Click ports to connect",
            0.8,
        );
    }
}

fn retain_resources(e: &Editor, terrain: &BTreeMap<usize, Vec<gana_core::MeshAsset>>) {
    let assets = || {
        e.render_scene()
            .assets
            .iter()
            .chain(terrain.values().flatten())
    };
    let active_textures: HashSet<_> = assets()
        .flat_map(|asset| {
            asset
                .mesh
                .textures()
                .iter()
                .map(|texture| texture.content_id())
        })
        .chain(VIRTUAL_PREVIEW.with(|preview| preview.borrow().texture_ids().collect::<Vec<_>>()))
        .collect();
    TERRAIN_EDIT_TEXTURES.with(|ids| ids.borrow_mut().retain(|id| active_textures.contains(id)));
    MIPS.with(|worker| {
        if let Some(Ok(worker)) = worker.borrow_mut().as_mut() {
            worker.retain(&active_textures);
        }
    });
    TEXTURES.with(|cache| {
        let mut cache = cache.borrow_mut();
        TERRAIN_TEXTURES.with(|versions| {
            let mut versions = versions.borrow_mut();
            let scene = e.render_scene();
            let terrain_ids: HashSet<_> = scene.terrains.iter().map(|t| t.mesh).collect();
            let terrain_assets: HashMap<_, _> = scene
                .assets
                .iter()
                .filter(|a| terrain_ids.contains(&a.id))
                .map(|a| (a.id, a))
                .collect();
            let mut next = HashMap::new();
            for object in &scene.objects {
                let Some(mesh) = object.mesh else { continue };
                let Some(asset) = terrain_assets.get(&mesh) else {
                    continue;
                };
                let textures = asset.mesh.textures();
                if let Some(previous) = versions.get(&object.id) {
                    for (old, new) in previous.iter().zip(textures) {
                        let old_id = old.content_id();
                        let new_id = new.content_id();
                        if old_id != new_id {
                            TERRAIN_EDIT_TEXTURES.with(|ids| {
                                ids.borrow_mut().insert(new_id);
                            });
                        }
                        if old_id == new_id
                            || active_textures.contains(&old_id)
                            || (old.width(), old.height()) != (new.width(), new.height())
                        {
                            continue;
                        }
                        for usage in [
                            TextureUsage::Color,
                            TextureUsage::Data,
                            TextureUsage::Normal,
                        ] {
                            let old_key = (old_id, usage);
                            let new_key = (new_id, usage);
                            if !cache.contains_key(&new_key) {
                                if let Some(mut gpu) = cache.remove(&old_key) {
                                    gpu.pending_update = true;
                                    cache.insert(new_key, gpu);
                                    TEXTURE_TRANSFERS.set(TEXTURE_TRANSFERS.get() + 1);
                                }
                            }
                        }
                    }
                }
                next.insert(object.id, textures.to_vec());
            }
            *versions = next;
        });
        cache.retain(|(id, _), gpu| {
            if active_textures.contains(id) {
                true
            } else {
                unsafe {
                    glDeleteTextures(1, &gpu.id);
                }
                false
            }
        })
    });
    let cube = e
        .render_scene()
        .objects
        .iter()
        .any(|object| object.mesh.is_none())
        .then(|| cube_asset().id);
    let extra: Vec<_> = terrain
        .values()
        .flatten()
        .map(|asset| asset.id)
        .chain(cube)
        .collect();
    mesh_buffer::retain(e.render_scene(), extra.iter().copied());
    let ids: HashSet<_> = e
        .render_scene()
        .assets
        .iter()
        .map(|asset| asset.id)
        .chain(extra)
        .collect();
    instancing::retain(&ids);
}

thread_local! {
    static VIEWPORT_HISTORY: std::cell::RefCell<crate::viewport_stats::FrameHistory> = Default::default();
    static WORLD_TRANSFORMS: RefCell<gana_core::WorldTransformCache> = Default::default();
    static DIAGNOSTICS_ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static GPU_TIMING_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static ADAPTIVE: RefCell<crate::adaptive_resolution::AdaptivePreview> = Default::default();
}

#[cfg(windows)]
pub fn world_transform_update() -> gana_core::WorldTransformUpdate {
    WORLD_TRANSFORMS.with(|cache| cache.borrow().last_update())
}

#[cfg(windows)]
pub fn adaptive_scale() -> Option<f32> {
    ADAPTIVE.with(|preview| preview.borrow().scale())
}

pub fn draw(e: &Editor, w: i32, h: i32, base: u32) {
    if w < 1 || h < 1 {
        return;
    }
    instancing::begin_frame();
    let timing = (e.viewport_diagnostics && !e.player_mode).then(std::time::Instant::now);
    if DIAGNOSTICS_ACTIVE.replace(timing.is_some()) && timing.is_none() {
        VIEWPORT_HISTORY.with(|history| *history.borrow_mut() = Default::default());
    }
    let adaptive = e.adaptive_resolution && !e.player_mode;
    let gpu_active = timing.is_some() || adaptive;
    if GPU_TIMING_ACTIVE.replace(gpu_active) && !gpu_active {
        crate::gpu_timing::shutdown();
    }
    if gpu_active {
        crate::gpu_timing::begin();
    }
    UPLOAD.with(|budget| budget.borrow_mut().begin_frame());
    if VIRTUAL_PREVIEW.with(|preview| {
        preview
            .borrow_mut()
            .begin_frame(e.render_scene(), &e.virtual_texture_roots())
    }) {
        shadows::invalidate();
    }
    MIPS.with(|worker| {
        if let Some(Ok(worker)) = worker.borrow_mut().as_mut() {
            worker.poll();
        }
    });
    let geometry = e.dock.geometry_in(w, h);
    let vx = geometry.viewport_x;
    let vw = geometry.viewport_width;
    let viewport_bottom = if e.player_mode {
        0
    } else {
        BOTTOM + geometry.bottom_height
    };
    let vh = if e.player_mode {
        h
    } else {
        e.dock.viewport_height(h)
    };
    let probe = crate::reflection_preview::update(
        e.render_scene(),
        &e.hidden_objects,
        [w as u32, h as u32],
    );
    normal_preview::set_reflection_probe(probe, e.camera);
    let mut post = e.render_scene().post_processing;
    if adaptive {
        let sample = crate::gpu_timing::sample().map(|(seq, s)| (seq, s.world_ms + s.post_ms));
        post.render_scale = ADAPTIVE.with(|preview| {
            preview
                .borrow_mut()
                .resolve(post.render_scale, [vw, vh], e.adaptive_target, sample)
        });
    } else {
        ADAPTIVE.with(|preview| preview.borrow_mut().reset());
    }
    unsafe {
        glDisable(SCISSOR);
        glViewport(0, 0, w, h);
        glClearColor(0.025, 0.025, 0.025, 1.);
        glClear(COLOR | DEPTH);
        glViewport(vx, viewport_bottom, vw, vh);
        glEnable(SCISSOR);
        glScissor(vx, viewport_bottom, vw, vh);
        glClearColor(0.045, 0.045, 0.045, 1.);
        glClear(COLOR | DEPTH);
        glDisable(SCISSOR);
        glEnable(DEPTH_TEST);
        glMatrixMode(PROJECTION);
        glLoadIdentity();
        if let Ok(camera) = e.camera.render_camera([vw as u32, vh as u32]) {
            glMultMatrixf(camera.projection_matrix().as_ptr());
        } else {
            let t = f64::from(Frustum::NEAR) * f64::from(e.camera.tangent());
            let aspect = vw as f64 / vh as f64;
            glFrustum(
                -t * aspect,
                t * aspect,
                -t,
                t,
                Frustum::NEAR.into(),
                Frustum::FAR.into(),
            );
        }
        glMatrixMode(MODELVIEW);
        glLoadIdentity();
        glMultMatrixf(e.camera.view_matrix().as_ptr());
    }
    let (resolved, transform_update) = WORLD_TRANSFORMS.with(|cache| {
        let mut cache = cache.borrow_mut();
        let resolved = cache.resolve(e.render_scene());
        (resolved, cache.last_update())
    });
    let transform_error = resolved.as_ref().err().cloned();
    let transforms = resolved.unwrap_or_default();
    let target = if transform_error.is_none() {
        let frustum = Frustum::new(e.camera, vw as f32 / vh as f32);
        let hlod = HLOD.with(|preview| {
            let mut preview = preview.borrow_mut();
            if e.hlod_preview && !e.hlod_groups.is_empty() {
                preview
                    .select(
                        e.render_scene(),
                        &e.hlod_groups,
                        e.camera.position.array(),
                        |id| object_visible(e, id),
                    )
                    .ok()
            } else {
                preview.clear();
                None
            }
        });
        let visible: Vec<_> = LOD_HISTORY.with(|history| {
            let mut history = history.borrow_mut();
            history.begin_frame();
            visibility::candidates(e.render_scene(), &transforms, &frustum)
                .iter()
                .copied()
                .filter_map(|i| {
                    let world = transforms[i];
                    let object = &e.render_scene().objects[i];
                    if !object_visible(e, object.id)
                        || hlod.as_ref().is_some_and(|h| h.hidden.contains(&object.id))
                    {
                        return None;
                    }
                    let asset = history
                        .select(e.render_scene(), object, world, e.camera.position.array())
                        .and_then(|id| e.render_scene().asset(id));
                    let bounds = asset.map_or([[-0.5; 3], [0.5; 3]], |a| a.mesh.bounds());
                    frustum.intersects(bounds, world).then_some((i, asset))
                })
                .collect()
        });
        let mut visible = visible;
        let selected = if e.play.is_none() && !e.player_mode {
            e.selected
        } else {
            None
        };
        let hidden = crate::occlusion::culled(
            e.render_scene(),
            &transforms,
            &visible,
            e.camera,
            vw,
            vh,
            selected,
        );
        if !hidden.is_empty() {
            let hidden: std::collections::HashSet<_> = hidden.into_iter().collect();
            visible.retain(|(i, _)| !hidden.contains(i));
        }
        let mut virtual_batches = Vec::new();
        if !e.render_scene().virtual_texture_bindings.is_empty() {
            let meshes: std::collections::BTreeSet<_> = e
                .render_scene()
                .virtual_texture_bindings
                .iter()
                .map(|b| b.mesh)
                .collect();
            let mut groups = BTreeMap::<u64, Vec<gana_runtime::RenderInstance>>::new();
            for &(index, asset) in &visible {
                if let Some(asset) = asset.filter(|asset| meshes.contains(&asset.id)) {
                    groups
                        .entry(asset.id)
                        .or_default()
                        .push(gana_runtime::RenderInstance {
                            object: e.render_scene().objects[index].id,
                            world: transforms[index],
                        });
                }
            }
            virtual_batches.extend(groups.into_iter().map(|(mesh, instances)| {
                gana_runtime::RenderBatch {
                    mesh,
                    instances,
                    material: None,
                    mirrored: false,
                }
            }));
        }
        if let Ok(camera) = e.camera.render_camera([vw as u32, vh as u32]) {
            if VIRTUAL_VIEWPORT.with(|view| {
                view.borrow_mut().frame(
                    e.render_scene(),
                    e.virtual_texture_roots(),
                    &virtual_batches,
                    camera.view_projection(),
                    [vw as u32, vh as u32],
                )
            }) {
                shadows::invalidate();
            }
        }
        let terrain = TERRAIN.with(|cache| {
            cache.borrow_mut().update(
                e.render_scene(),
                &transforms,
                visible.iter().map(|(index, _)| *index),
                e.camera.position.array(),
                if e.play.is_none() && !e.player_mode && e.terrain_brush.is_some() {
                    e.selected
                } else {
                    None
                },
            )
        });
        TERRAIN_SHADOW_DRAWS.with(|count| count.set(0));
        retain_resources(e, &terrain);
        let vegetation_frustum = e
            .camera
            .render_camera([vw as u32, vh as u32])
            .ok()
            .and_then(|camera| {
                gana_runtime::ViewFrustum::from_view_projection(camera.view_projection()).ok()
            });
        let vegetation = prepare_vegetation(e, &transforms, vegetation_frustum);
        VEGETATION_SHADOW_INSTANCES.with(|count| count.set(0));
        if e.render_scene().lighting.shadows {
            use std::hash::{Hash, Hasher};
            let mut key = std::collections::hash_map::DefaultHasher::new();
            visibility_key(e).hash(&mut key);
            if let Some(frame) = &vegetation {
                for &index in &frame.shadow_batches {
                    let batch = &frame.batches[index];
                    batch.mesh.hash(&mut key);
                    for instance in &batch.instances {
                        for value in instance.world.matrix() {
                            value.to_bits().hash(&mut key);
                        }
                    }
                }
            }
            if let Some(hlod) = &hlod {
                hlod.hidden.hash(&mut key);
                for proxy in &hlod.proxies {
                    proxy.group.hash(&mut key);
                    proxy.mesh.hash(&mut key);
                    for value in proxy.transform.matrix() {
                        value.to_bits().hash(&mut key);
                    }
                }
            }
            for (index, tiles) in &terrain {
                index.hash(&mut key);
                for tile in tiles {
                    tile.id.hash(&mut key);
                }
            }
            shadows::update(
                e.render_scene(),
                &transforms,
                vegetation
                    .as_ref()
                    .map_or(&[], |frame| frame.shadow_bounds.as_slice()),
                e.camera,
                vw as f32 / vh as f32,
                key.finish(),
                |clip| {
                    shadow_geometry_tiles(
                        e,
                        &transforms,
                        clip,
                        &terrain,
                        hlod.as_ref(),
                        vegetation.as_ref(),
                    )
                },
            );
        }
        let (sw, sh) = post.target_size(vw, vh);
        let contact = e.contact_shading && e.play.is_none() && !e.player_mode;
        let hdr = (post.needs_hdr_target() || contact)
            && crate::bloom::begin(sw, sh, post.bloom, contact);
        if !hdr {
            unsafe {
                glViewport(vx, viewport_bottom, vw, vh);
            }
        }
        if e.render_scene().lighting.environment.background {
            sky_background(e.camera, vw, vh, e.preview_lighting());
        }
        world(
            e,
            &transforms,
            &visible,
            &terrain,
            hlod.as_ref(),
            &frustum,
            vegetation.as_ref(),
        );
        if gpu_active {
            crate::gpu_timing::world_end();
        }
        if hdr {
            crate::bloom::finish(vx, viewport_bottom, vw, vh, post, e.contact_settings);
        }
        if gpu_active {
            crate::gpu_timing::end();
        }
        let (width, height) = if hdr { (sw, sh) } else { (vw, vh) };
        let bytes = if hdr {
            crate::viewport_stats::target_bytes(sw, sh, post.bloom)
        } else {
            0
        };
        (
            width,
            height,
            bytes,
            (post.needs_hdr_target() || contact) && !hdr,
            visible.len(),
        )
    } else {
        if gpu_active {
            crate::gpu_timing::world_end();
            crate::gpu_timing::end();
        }
        (vw, vh, 0, false, 0)
    };
    let diagnostics = timing.map(|start| {
        let snapshot =
            VIEWPORT_HISTORY.with(|history| history.borrow_mut().record(start.elapsed()));
        (snapshot, target.0, target.1, target.2, target.3)
    });
    if transform_error.is_none() {
        scene_ui(e, vx, viewport_bottom, vw, vh, base);
    }
    if e.player_mode {
        unsafe {
            glDisable(DEPTH_TEST);
            glViewport(0, 0, w, h);
            glMatrixMode(PROJECTION);
            glLoadIdentity();
            glOrtho(0., w as f64, h as f64, 0., -1., 1.);
            glMatrixMode(MODELVIEW);
            glLoadIdentity();
        }
        if let Some(error) = &transform_error {
            label(
                base,
                14.,
                14.,
                &format!("Scene transforms invalid: {error}"),
                1.,
            );
        }
        let cx = w as f32 * 0.5;
        let cy = h as f32 * 0.5;
        if e.scene.player_hud.crosshair {
            rect(cx - 7., cy - 2., 5., 4., 0.02);
            rect(cx + 2., cy - 2., 5., 4., 0.02);
            rect(cx - 2., cy - 7., 4., 5., 0.02);
            rect(cx - 2., cy + 2., 4., 5., 0.02);
            rect(cx - 6., cy - 1., 4., 2., 1.);
            rect(cx + 2., cy - 1., 4., 2., 1.);
            rect(cx - 1., cy - 6., 2., 4., 1.);
            rect(cx - 1., cy + 2., 2., 4., 1.);
        }
        if e.play
            .as_ref()
            .is_some_and(|p| p.interaction_prompt().unwrap_or(false))
        {
            rect(cx - 55., cy + 22., 110., 28., 0.025);
            border(cx - 55., cy + 22., 110., 28., 0.35);
            label(base, cx - 43., cy + 27., "E  Interact", 1.);
        }
        return;
    }
    draw_navigation(e, &transforms);
    unsafe {
        glDisable(DEPTH_TEST);
        glViewport(0, 0, w, h);
        glMatrixMode(PROJECTION);
        glLoadIdentity();
        glOrtho(0., w as f64, h as f64, 0., -1., 1.);
        glMatrixMode(MODELVIEW);
        glLoadIdentity();
    }
    if let Some(error) = &transform_error {
        label(
            base,
            vx as f32 + 14.,
            TOP as f32 + 34.,
            &format!("Scene transforms invalid: {error}"),
            1.,
        );
    } else if adaptive {
        let label_text = crate::adaptive_resolution::preview_label(
            crate::gpu_timing::status(),
            post.render_scale,
            e.adaptive_target,
            target.3,
        );
        label(base, vx as f32 + 14., TOP as f32 + 25., &label_text, 0.75);
    }
    if let Some(warning) = VIRTUAL_VIEWPORT
        .with(|view| view.borrow().warning().map(str::to_owned))
        .or_else(|| VIRTUAL_PREVIEW.with(|preview| preview.borrow().warning()))
    {
        let warning: String = warning.chars().take(100).collect();
        label(base, vx as f32 + 14., TOP as f32 + 50., &warning, 0.85);
    }
    let x = geometry.panel_x.or(geometry.inspector_x).unwrap_or(0) as f32;
    let bottom = (h - BOTTOM - geometry.bottom_height) as f32;
    rect(0., 0., w as f32, TOP as f32, 0.025);
    if geometry.panel_x.is_some() {
        rgb_rect(
            x,
            TOP as f32,
            geometry.panel_width as f32,
            (h - TOP - BOTTOM - geometry.bottom_height).max(0) as f32,
            [0.085, 0.09, 0.10],
        );
        if let Some(ix) = geometry
            .inspector_x
            .filter(|&ix| ix as f32 != x && geometry.floating.is_none())
        {
            rgb_rect(
                ix as f32,
                TOP as f32,
                geometry.panel_width as f32,
                (h - TOP - BOTTOM - geometry.bottom_height).max(0) as f32,
                [0.085, 0.09, 0.10],
            );
        }
        if vx > 0 {
            line(vx as f32, TOP as f32, vx as f32, bottom, 0.20);
        }
        if vx + vw < w {
            line((vx + vw) as f32, TOP as f32, (vx + vw) as f32, bottom, 0.20);
        }
    }
    rect(0., bottom, w as f32, BOTTOM as f32, 0.025);
    line(0., 51., w as f32, 51., 0.20);
    line(0., bottom, w as f32, bottom, 0.20);
    rgb_rect(0., 0., w as f32, 26., [0.055, 0.06, 0.07]);
    rgb_rect(0., 26., w as f32, 26., [0.085, 0.09, 0.10]);
    rgb_rect(0., 52., w as f32, 47., [0.10, 0.105, 0.115]);
    // The application owns its title bar, including its identity and controls.
    unsafe {
        for (color, points) in [
            (
                [0.50, 0.72, 0.88],
                [(12., 12.), (20., 7.), (28., 12.), (20., 17.)],
            ),
            (
                [0.27, 0.49, 0.67],
                [(12., 12.), (20., 17.), (20., 22.), (12., 17.)],
            ),
            (
                [0.35, 0.59, 0.77],
                [(20., 17.), (28., 12.), (28., 17.), (20., 22.)],
            ),
        ] {
            glColor3f(color[0], color[1], color[2]);
            glBegin(QUADS);
            for (px, py) in points {
                glVertex3f(px, py, 0.);
            }
            glEnd();
        }
    }
    section_label(35., 3., "Gana");
    let scene_name = e
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled scene".into());
    label(
        base,
        100.,
        3.,
        &format!("{}{}", scene_name, if e.dirty { " *" } else { "" }),
        0.70,
    );
    for i in 0..3 {
        let left = w as f32 - (3 - i) as f32 * crate::editor_chrome::BUTTON_WIDTH as f32;
        rgb_rect(left, 0., 42., 25., [0.055, 0.06, 0.07]);
        let cx = left + 21.;
        match i {
            0 => line(cx - 5., 15., cx + 5., 15., 0.8),
            1 => {
                border(cx - 5., 8., 10., 10., 0.8);
                if e.window_maximized {
                    line(cx - 3., 6., cx + 7., 6., 0.8);
                }
            }
            _ => {
                line(cx - 5., 8., cx + 5., 18., 0.8);
                line(cx + 5., 8., cx - 5., 18., 0.8);
            }
        }
    }
    for (i, (name, _)) in crate::editor_chrome::MENUS.iter().enumerate() {
        let left = crate::editor_chrome::menu_x(i);
        if e.open_menu == Some(i) || e.chrome_hover == Some(crate::editor_chrome::Hover::Menu(i)) {
            rgb_rect(
                left as f32,
                27.,
                crate::editor_chrome::MENU_WIDTHS[i] as f32,
                24.,
                [0.14, 0.15, 0.17],
            );
        }
        label(base, left as f32 + 5., 29., name, 0.9);
    }
    if w >= 780 {
        label(base, w as f32 - 118., 64., "Scene editor", 0.56);
    }
    for (index, tool) in tooltip::TOOLS.iter().enumerate() {
        let active = match tool.command {
            Some(crate::editor::Command::Move) => e.terrain_brush.is_none() && e.mode == Mode::Move,
            Some(crate::editor::Command::Rotate) => {
                e.terrain_brush.is_none() && e.mode == Mode::Rotate
            }
            Some(crate::editor::Command::Scale) => {
                e.terrain_brush.is_none() && e.mode == Mode::Scale
            }
            Some(crate::editor::Command::ToggleSnap) => e.snap,
            Some(crate::editor::Command::PlayScene) => e.play.is_some(),
            None if index == tooltip::CONTENT_TOOL => e.dock.bottom_height > 0,
            None => e.palette.is_some(),
            _ => false,
        };
        let label = if e.play.is_some() && tool.command == Some(crate::editor::Command::PlayScene) {
            "Stop"
        } else {
            tool.label
        };
        let x = tool.x as f32;
        let play = tool.command == Some(crate::editor::Command::PlayScene);
        if active || play || e.chrome_hover == Some(crate::editor_chrome::Hover::Tool(index)) {
            rounded_rect(
                x + 1.,
                58.,
                tool.width as f32 - 2.,
                30.,
                5.,
                if play {
                    [0.14, 0.24, 0.19]
                } else if active {
                    [0.17, 0.21, 0.25]
                } else {
                    [0.14, 0.15, 0.16]
                },
            );
        }
        if index < 3 {
            toolbar_icon(index, x + 7., 65.);
        } else if index == tooltip::CONTENT_TOOL {
            self::label(base, x + 10., 64., label, 0.95);
        } else {
            toolbar_icon(index, x + 6., 65.);
            self::label(base, x + 25., 64., label, if play { 0.88 } else { 0.95 });
        }
    }
    if e.play.is_none() {
        workspace_bar(e, vx, vw, base);
    } else {
        rgb_rect(
            vx as f32 + 8.,
            TOP as f32 + 3.,
            340.,
            24.,
            [0.08, 0.09, 0.10],
        );
        label(
            base,
            vx as f32 + 14.,
            TOP as f32 + 5.,
            &if let Some(play) = &e.play {
                if play.paused() {
                    "Play paused  /  P resume  /  Esc stop".into()
                } else {
                    "Play  /  WASD move  /  Space jump  /  V camera  /  P pause  /  Esc stop".into()
                }
            } else {
                format!("Viewport  {}/{} visible", target.4, transforms.len())
            },
            0.65,
        );
    }
    if let Some((snapshot, width, height, bytes, fallback)) = diagnostics {
        let left = vx as f32 + 14.;
        let top = (h - BOTTOM - 147).max(TOP + 30) as f32;
        let panel_width = 310.0_f32.min((vw - 28).max(1) as f32);
        rect(left, top, panel_width, 133., 0.025);
        border(left, top, panel_width, 133., 0.25);
        label(
            base,
            left + 8.,
            top + 5.,
            &format!("Viewport diagnostics  /  {} frames", snapshot.samples),
            0.95,
        );
        label(
            base,
            left + 8.,
            top + 22.,
            &format!(
                "CPU submit  p50 {:.2}  p95 {:.2} ms",
                snapshot.median_ms, snapshot.p95_ms
            ),
            0.8,
        );
        label(
            base,
            left + 8.,
            top + 39.,
            &format!(
                "{}x{}  targets {:.1} MiB{}",
                width,
                height,
                bytes as f64 / 1048576.,
                if adaptive {
                    format!("  auto {} FPS", e.adaptive_target.fps())
                } else {
                    String::new()
                }
            ),
            0.8,
        );
        label(
            base,
            left + 8.,
            top + 56.,
            &match crate::gpu_timing::status() {
                crate::gpu_timing::Status::Ready(sample) => format!(
                    "GPU world {:.2}  post {:.2} ms",
                    sample.world_ms, sample.post_ms
                ),
                crate::gpu_timing::Status::Pending => "GPU timing pending".into(),
                crate::gpu_timing::Status::Unavailable => "GPU timing unavailable".into(),
            },
            0.65,
        );
        let occlusion = crate::occlusion::stats();
        let detail = if e.play.is_some() {
            let particles = particle_view_stats();
            format!(
                "Occlusion {}  /  Particles {}",
                occlusion.culled, particles.visible_instances
            )
        } else if fallback {
            format!("Direct fallback  /  {} culled", occlusion.culled)
        } else {
            format!(
                "Occlusion {}  /  {} sources  /  {} tris",
                occlusion.culled, occlusion.occluders, occlusion.mesh_triangles
            )
        };
        label(base, left + 8., top + 73., &detail, 0.65);
        let instances = instancing::frame_stats();
        label(
            base,
            left + 8.,
            top + 90.,
            &format!(
                "Inst {} ({} shadow) / draws {} ({})",
                instances.instances,
                instances.shadow_instances,
                instances.draws,
                instances.shadow_draws
            ),
            0.65,
        );
    }
    if e.viewport_diagnostics && !e.player_mode {
        let left = vx as f32 + 14.;
        let top = (h - BOTTOM - 147).max(TOP + 30) as f32;
        label(
            base,
            left + 8.,
            top + 107.,
            &crate::viewport_stats::transform_label(transform_update),
            0.65,
        );
    }
    if e.scene.point_lights.len() > light_selection::PREVIEW_LIGHTS
        || e.scene.spot_lights.len() > light_selection::PREVIEW_LIGHTS
    {
        LIGHT_HISTORY.with(|history| {
            let history = history.borrow();
            label(
                base,
                vx as f32 + 14.,
                TOP as f32 + 21.,
                &format!(
                    "Preview lights  {} / {} point   {} / {} spot",
                    history.0.indices().len(),
                    e.scene.point_lights.len(),
                    history.1.indices().len(),
                    e.scene.spot_lights.len()
                ),
                0.65,
            );
        });
    }
    if e.play.is_none() && !e.player_mode {
        if let Some(((cx, cy), ends)) = e
            .selected
            .filter(|_| e.terrain_brush.is_none())
            .and_then(|i| transforms.get(i))
            .and_then(|&world| e.gizmo_at(world, vw as f32, vh as f32))
        {
            let cx = cx + vx as f32;
            for (i, (ex, ey)) in ends.iter().enumerate() {
                let ex = &(ex + vx as f32);
                let c = [0.98, 0.72, 0.48][i];
                let rgb = [[0.92, 0.29, 0.24], [0.30, 0.79, 0.40], [0.29, 0.55, 0.98]][i];
                transform_arrow([cx, cy + TOP as f32], [*ex, *ey + TOP as f32], rgb);
                label(
                    base,
                    *ex + 5.,
                    *ey + TOP as f32 - 10.,
                    ["X", "Y", "Z"][i],
                    c,
                );
            }
            rect(cx - 3., cy + TOP as f32 - 3., 6., 6., 1.);
        }
        if let Some((mx, my)) = e.point_move_handle(vw as f32, vh as f32) {
            let x = mx + vx as f32;
            let y = my + TOP as f32;
            rect(x, y, 56., 22., 0.06);
            border(x, y, 56., 22., 0.8);
            label(base, x + 5., y + 4., "Move", 0.9);
        }
        if let Some((hx, hy)) = e.point_height_handle(vw as f32, vh as f32) {
            let x = hx + vx as f32;
            let y = hy + TOP as f32;
            rect(x, y, 56., 22., 0.06);
            border(x, y, 56., 22., 0.8);
            label(base, x + 5., y + 4., "Height", 0.9);
        }
        if let Some((_, (rx, ry))) = e.point_radius_handle(vw as f32, vh as f32) {
            let rx = rx + vx as f32;
            let ry = ry + TOP as f32;
            rect(rx - 5., ry - 5., 10., 10., 0.15);
            border(rx - 5., ry - 5., 10., 10., 0.95);
            label(base, rx + 8., ry - 8., "Radius", 0.9);
        }
    }
    if e.graph.active {
        unsafe {
            glEnable(SCISSOR);
            glScissor(vx, viewport_bottom, vw, vh);
        }
        graph_canvas(e, vx as f32, TOP as f32, vw as f32, vh as f32, base);
        unsafe {
            glDisable(SCISSOR);
        }
        if e.workspace == crate::editor_chrome::Workspace::Scripting {
            workspace_bar(e, vx, vw, base);
            script_browser(e, vx, vw, h, base);
        }
    }
    if e.workspace == crate::editor_chrome::Workspace::Scene
        && e.play.is_none()
        && !e.player_mode
        && !e.graph.active
        && !e.ui.active
        && vw >= 180
    {
        orientation_widget(e, vx, vw, base);
    }
    if geometry.panel_x.is_some() || geometry.floating.is_some() {
        unsafe {
            glEnable(SCISSOR);
            glScissor(
                x as i32,
                BOTTOM + geometry.bottom_height,
                geometry.panel_width,
                (h - TOP - BOTTOM - geometry.bottom_height).max(0),
            );
        }
        unsafe {
            glPushMatrix();
            glTranslatef(0., crate::editor::PANEL_SHIFT as f32, 0.);
        }
        if e.dock.scene_visible {
            rounded_rect(
                if e.asset_view { x + 82. } else { x + 8. },
                56.,
                if e.asset_view { 66. } else { 54. },
                25.,
                5.,
                [0.15, 0.16, 0.17],
            );
            label(
                base,
                x + 12.,
                58.,
                "Scene",
                if e.asset_view { 0.6 } else { 1. },
            );
            if !e.asset_view {
                label(base, x + geometry.panel_width as f32 - 20., 58., "+", 0.85);
            }
            if e.parenting.is_some() {
                label(base, x + 146., 60., "Pick", 0.8);
            }
            if e.asset_view && e.project_view {
                if let Some(catalog) = &e.project_catalog {
                    for (row, index) in e.asset_indices().skip(e.asset_scroll).take(6).enumerate() {
                        let asset = &catalog.assets[index];
                        let relative = asset.relative_path.to_string_lossy().replace('\\', "/");
                        let focused = e.project_registry.focused() == Some(relative.as_str());
                        if focused {
                            rect(
                                x + 8.,
                                112. + row as f32 * 24.,
                                (geometry.panel_width - 16) as f32,
                                23.,
                                0.18,
                            );
                        }
                        let name: String = asset
                            .relative_path
                            .to_string_lossy()
                            .chars()
                            .take(28)
                            .collect();
                        label(base, x + 16., 115. + row as f32 * 24., &name, 0.94);
                        if focused && e.project_registry.indexed() {
                            label(
                                base,
                                x + geometry.panel_width as f32 - 16.,
                                115. + row as f32 * 24.,
                                "+",
                                0.8,
                            );
                        }
                    }
                    if e.asset_indices().next().is_none() {
                        label(base, x + 16., 115., "No matching models", 0.6);
                    }
                }
            } else if e.asset_view {
                for (row, index) in e.asset_indices().skip(e.asset_scroll).take(6).enumerate() {
                    let asset = &e.scene.assets[index];
                    if e.details.asset == Some(asset.id) {
                        rounded_rect(
                            x + 8.,
                            112. + row as f32 * 24.,
                            (geometry.panel_width - 16) as f32,
                            23.,
                            4.,
                            [0.18, 0.20, 0.22],
                        );
                    }
                    let name: String = asset.name.chars().take(26).collect();
                    label(base, x + 16., 115. + row as f32 * 24., &name, 0.94);
                }
                if e.asset_indices().next().is_none() {
                    label(base, x + 16., 115., "No matching assets", 0.6);
                }
            }
            if e.asset_view {
                let editing = e
                    .edit
                    .as_ref()
                    .filter(|edit| edit.field == Field::AssetSearch);
                rect(x + 12., 88., geometry.panel_width as f32 - 24., 23., 0.06);
                border(
                    x + 12.,
                    88.,
                    geometry.panel_width as f32 - 24.,
                    23.,
                    if editing.is_some() { 0.9 } else { 0.25 },
                );
                let query = editing.map_or(e.asset_query.as_str(), |edit| edit.text.as_str());
                let text: String = if query.is_empty() && editing.is_none() {
                    "Search assets".into()
                } else {
                    query.chars().take(26).collect()
                };
                label(base, x + 17., 91., &text, 0.85);
            }
            let order = if e.asset_view {
                Vec::new()
            } else {
                crate::scene_outline::rows(&e.scene, &e.outline_collapsed)
            };
            for (row, &(item, depth, expandable)) in order
                .iter()
                .skip(e.list_scroll)
                .take(e.dock.scene_rows(geometry, h))
                .enumerate()
            {
                let y = 88. + row as f32 * 24.;
                {
                    if matches!(item, crate::scene_outline::Item::Folder(id) if e.outline_drop == Some(id))
                        || e.outline_selected == Some(item)
                        || matches!(item, crate::scene_outline::Item::Object(idx) if e.selected == Some(idx))
                    {
                        rounded_rect(
                            x + 8.,
                            y,
                            (geometry.panel_width - 16) as f32,
                            23.,
                            4.,
                            [0.15, 0.16, 0.17],
                        );
                    }
                    let indent = depth.min(6) as f32 * 12.;
                    if expandable {
                        disclosure(
                            x + 13. + indent,
                            y + 7.,
                            e.outline_collapsed.contains(&item),
                        );
                    }
                    let icon_x = x + 26. + indent;
                    if let crate::scene_outline::Item::Object(idx) = item {
                        let terrain = e.scene.objects[idx]
                            .mesh
                            .is_some_and(|id| e.scene.terrain(id).is_some());
                        scene_item_icon(icon_x, y + 4., terrain);
                    } else if matches!(
                        item,
                        crate::scene_outline::Item::Folder(_)
                            | crate::scene_outline::Item::Terrain
                            | crate::scene_outline::Item::Lighting
                            | crate::scene_outline::Item::Environment
                    ) {
                        scene_folder_icon(icon_x, y + 3.);
                    } else {
                        rounded_rect(icon_x + 5., y + 8., 6., 6., 3., [0.62, 0.64, 0.67]);
                    }
                    let text = match &e.edit {
                        Some(edit) if matches!(item, crate::scene_outline::Item::Folder(id) if edit.field == crate::editor::Field::SceneFolderName(id)) => {
                            edit.text.clone()
                        }
                        _ => crate::scene_outline::name(&e.scene, item),
                    };
                    let name: String = text
                        .chars()
                        .take(26usize.saturating_sub(depth.min(6) * 2))
                        .collect();
                    label(base, icon_x + 18., y + 1., &name, 0.94);
                }
            }
        }
        unsafe {
            glPopMatrix();
        }
        if geometry.inspector_x.is_some() {
            draw_inspector(e, geometry, x, h, base);
        }
        unsafe {
            glDisable(SCISSOR);
        }
    }
    let status_y = (h - BOTTOM) as f32;
    rounded_rect(12., status_y + 10., 6., 6., 3., [0.38, 0.68, 0.51]);
    VEGETATION_ERROR.with(|error| {
        label(
            base,
            25.,
            status_y + 4.,
            error.borrow().as_deref().unwrap_or(&e.status),
            0.72,
        );
    });
    if w >= 900 {
        label(
            base,
            w as f32 - 232.,
            status_y + 4.,
            "RMB + WASD  Navigate     F  Focus",
            0.55,
        );
    }
    if !matches!(
        e.workspace,
        crate::editor_chrome::Workspace::Scene | crate::editor_chrome::Workspace::Scripting
    ) && e.play.is_none()
    {
        use crate::editor_chrome::sections;
        let panel = crate::editor_chrome::positioned_panel(e, vx, vw, h);
        let section_names = sections(e.workspace);
        let floating = e.workspace_positions[e.workspace as usize].is_some();
        if floating {
            let extra = if section_names.is_empty() { 0. } else { 32. };
            floating_surface(
                panel.x as f32,
                panel.y as f32 - extra,
                panel.width as f32,
                panel.height as f32 + extra,
            );
        } else {
            rgb_rect(
                panel.x as f32,
                panel.y as f32,
                panel.width as f32,
                panel.height as f32,
                [0.095, 0.10, 0.11],
            );
        }
        if !section_names.is_empty() {
            if !floating {
                rgb_rect(
                    panel.x as f32,
                    (panel.y - 32) as f32,
                    panel.width as f32,
                    32.,
                    [0.10, 0.105, 0.115],
                );
            }
            for (i, name) in section_names.iter().enumerate() {
                let left = panel.x as f32 + 8. + i as f32 * 82.;
                if e.workspace_section == i {
                    rounded_rect(
                        left,
                        (panel.y - 29) as f32,
                        80.,
                        26.,
                        4.,
                        [0.15, 0.16, 0.17],
                    );
                }
                label(base, left + 5., (panel.y - 27) as f32, name, 0.9);
            }
        }
        if let Some((message, action)) = crate::editor_chrome::workspace_empty(e) {
            label(
                base,
                panel.x as f32 + 14.,
                panel.y as f32 + 14.,
                message,
                0.8,
            );
            if let Some(action) = action {
                label(base, panel.x as f32 + 14., panel.y as f32 + 48., action, 1.);
            }
        } else if e.workspace == crate::editor_chrome::Workspace::Terrain {
            terrain_workspace(e, panel, base);
        } else if e.workspace == crate::editor_chrome::Workspace::Materials {
            material_workspace(e, panel, base);
        } else {
            let geometry = crate::dock::Geometry {
                bottom_height: 0,
                viewport_x: vx,
                viewport_width: vw,
                panel_x: None,
                panel_width: panel.width,
                inspector_x: Some(panel.x),
                inspector_offset: panel.y - 264,
                floating: Some(panel),
            };
            draw_inspector(e, geometry, panel.x as f32, h, base);
            unsafe {
                glDisable(SCISSOR);
            }
        }
        label(
            base,
            (panel.x + panel.width - 22) as f32,
            (panel.y + 8) as f32,
            "×",
            0.72,
        );
    }
    if !e.player_mode {
        draw_browser(e, w, h, base);
    }
    if let Some(menu) = e.open_menu {
        let left = crate::editor_chrome::popup_x(menu, w) as f32;
        let items = crate::editor_chrome::MENUS[menu].1;
        let height = items.len() as f32 * crate::editor_chrome::ROW_HEIGHT as f32;
        rect(
            left,
            52.,
            crate::editor_chrome::POPUP_WIDTH as f32,
            height,
            0.075,
        );
        for (row, item) in items.iter().enumerate() {
            if e.chrome_hover == Some(crate::editor_chrome::Hover::Item(row))
                || e.menu_selected == Some(row)
            {
                rgb_rect(
                    left + 3.,
                    52. + row as f32 * 27.,
                    crate::editor_chrome::POPUP_WIDTH as f32 - 6.,
                    27.,
                    [0.15, 0.20, 0.24],
                );
            }
            label(base, left + 12., 56. + row as f32 * 27., item.label, 0.92);
        }
    }
    if e.settings.page != crate::editor_chrome::SettingsPage::Closed {
        use crate::editor_chrome::SettingsPage;
        let (left, top, width, height) = crate::editor_chrome::settings_rect(w, h);
        let (x, y) = (left as f32, top as f32);
        rect(x, y, width as f32, height as f32, 0.075);
        let (title, setting, value) = match e.settings.page {
            SettingsPage::Project => (
                "Project settings",
                "New scene environment",
                e.settings.new_scene_environment.label().to_owned(),
            ),
            SettingsPage::Editor => (
                "Editor preferences",
                "Camera speed",
                format!("{:.2}x", e.settings.camera_speed),
            ),
            SettingsPage::Closed => unreachable!(),
        };
        label(base, x + 16., y + 10., title, 1.);
        label(base, x + width as f32 - 24., y + 10., "X", 0.85);
        label(base, x + 16., y + 56., setting, 0.8);
        label(base, x + 20., y + 90., "<", 0.85);
        label(
            base,
            x + 16.,
            y + 128.,
            "Changes are saved automatically",
            0.65,
        );
        label(base, x + 46., y + 90., &value, 0.95);
        label(base, x + 150., y + 90., ">", 0.85);
    }
    if let Some(import) = &e.heightmap_import {
        use crate::heightmap_import::{Import, FIELD_STEP, FIELD_Y, IMPORT_Y, LABELS};
        let r = Import::rect(w, h);
        let (x, y, width) = (r.x as f32, r.y as f32, r.width as f32);
        rounded_rect(x, y, width, r.height as f32, 8., [0.09, 0.10, 0.11]);
        section_label(x + 16., y + 10., "Import heightmap");
        label(
            base,
            x + 16.,
            y + 43.,
            &format!("{} x {} samples", import.dimensions.0, import.dimensions.1),
            0.75,
        );
        for (i, name) in LABELS.iter().enumerate() {
            let top = y + (FIELD_Y + i as i32 * FIELD_STEP) as f32;
            label(base, x + 16., top + 2., name, 0.8);
            rounded_rect(
                x + width * 0.54,
                top,
                width * 0.46 - 16.,
                25.,
                4.,
                [0.15, 0.16, 0.17],
            );
            let editing = e
                .edit
                .as_ref()
                .filter(|v| v.field == Field::HeightmapOption(i));
            label(
                base,
                x + width * 0.54 + 6.,
                top + 2.,
                editing.map_or(import.options[i].as_str(), |v| v.text.as_str()),
                0.9,
            );
        }
        match import.plan() {
            Ok(plan) => {
                label(
                    base,
                    x + 16.,
                    y + 211.,
                    &format!("{} x {} tiles", plan.grid[0], plan.grid[1]),
                    0.85,
                );
                label(
                    base,
                    x + 16.,
                    y + 234.,
                    &format!(
                        "Base data estimate: {:.1} MiB",
                        (plan.sample_bytes + plan.mesh_bytes) as f64 / 1048576.
                    ),
                    0.7,
                );
            }
            Err(error) => label(base, x + 16., y + 211., &error, 0.7),
        }
        if let Some(error) = &import.error {
            label(base, x + 16., y + 257., error, 0.7);
        }
        let top = y + IMPORT_Y as f32;
        rounded_rect(x + 12., top, 110., 28., 4., [0.19, 0.25, 0.28]);
        label(
            base,
            x + 22.,
            top + 3.,
            if import.task.is_some() {
                "Working"
            } else {
                "Import"
            },
            0.9,
        );
        rounded_rect(x + width - 100., top, 88., 28., 4., [0.15, 0.16, 0.17]);
        label(base, x + width - 88., top + 3., "Cancel", 0.85);
    }
    if let Some([hue, saturation, value]) = e.color_picker {
        use crate::editor_chrome::{hsv_to_rgb, picker_rect};
        let (left, top, width, height) = picker_rect(w, h);
        let (x, y) = (left as f32, top as f32);
        rect(x, y, width as f32, height as f32, 0.075);
        border(x, y, width as f32, height as f32, 0.4);
        label(base, x + 14., y + 8., "Material base color", 0.95);
        unsafe {
            for row in 0..16 {
                glBegin(0x0005);
                for col in 0..=24 {
                    for r in [row, row + 1] {
                        let s = col as f32 / 24.;
                        let v = 1. - r as f32 / 16.;
                        let rgb = hsv_to_rgb([hue, s, v]);
                        glColor3f(rgb[0], rgb[1], rgb[2]);
                        glVertex3f(x + 14. + s * 256., y + 38. + r as f32 / 16. * 180., 0.);
                    }
                }
                glEnd();
            }
        }
        for i in 0..120 {
            rgb_rect(
                x + 282.,
                y + 38. + i as f32 * 1.5,
                24.,
                1.6,
                hsv_to_rgb([i as f32 / 120., 1., 1.]),
            );
        }
        border(
            x + 14. + saturation * 256. - 3.,
            y + 38. + (1. - value) * 180. - 3.,
            6.,
            6.,
            1.,
        );
        border(x + 280., y + 38. + hue * 180. - 2., 28., 4., 1.);
        rgb_rect(
            x + 14.,
            y + 232.,
            64.,
            26.,
            hsv_to_rgb([hue, saturation, value]),
        );
        rect(x + 164., y + 270., 82., 28., 0.15);
        rect(x + 254., y + 270., 92., 28., 0.22);
        label(base, x + 176., y + 274., "Cancel", 0.9);
        label(base, x + 274., y + 274., "Apply", 1.);
    }
    if let Some(palette) = &e.palette {
        let mut layout = PaletteLayout::new(vw as f32);
        layout.x += vx as f32;
        let matches = palette.matches();
        let start = PaletteLayout::page(palette.selected);
        let count = matches.len().saturating_sub(start).min(PaletteLayout::ROWS);
        let height = 104. + count.max(1) as f32 * 28.;
        rect(layout.x, layout.y, layout.width, height, 0.035);
        border(layout.x, layout.y, layout.width, height, 0.4);
        label(
            base,
            layout.x + 12.,
            layout.y + 8.,
            "Commands  --  Ctrl+P",
            0.7,
        );
        rect(
            layout.x + 10.,
            layout.y + 34.,
            layout.width - 20.,
            32.,
            0.08,
        );
        border(layout.x + 10., layout.y + 34., layout.width - 20., 32., 0.6);
        let query = if palette.query.is_empty() {
            "Search commands..."
        } else {
            &palette.query
        };
        let query: String = query.chars().take(40).collect();
        label(base, layout.x + 18., layout.y + 40., &query, 0.95);
        if count == 0 {
            label(
                base,
                layout.x + 14.,
                layout.row_y(0) + 3.,
                "No matching commands",
                0.65,
            );
        }
        for (row, command) in matches.iter().skip(start).take(count).enumerate() {
            let y = layout.row_y(row);
            if start + row == palette.selected {
                rect(layout.x + 8., y, layout.width - 16., 27., 0.18);
            }
            if let Some((_, name, shortcut)) = COMMANDS.iter().find(|(c, _, _)| c == command) {
                label(base, layout.x + 16., y + 3., name, 0.95);
                if layout.width >= 360. {
                    label(base, layout.x + layout.width - 108., y + 3., shortcut, 0.65);
                }
            }
        }
        label(
            base,
            layout.x + 12.,
            layout.y + height - 24.,
            "Arrows: select  --  Enter: run  --  Esc: close",
            0.6,
        );
    }
}

fn script_browser(e: &Editor, vx: i32, vw: i32, h: i32, base: u32) {
    use crate::editor_chrome::{script_browser as bounds, SCRIPT_CATEGORIES, SCRIPT_NODES};
    let panel = bounds(vx, vw, h);
    let (x, y, w) = (panel.x as f32, panel.y as f32, panel.width as f32);
    rgb_rect(x, y, w, panel.height as f32, [0.09, 0.095, 0.105]);
    label(base, x + 12., y + 7., "Node library", 1.);
    for (i, name) in SCRIPT_CATEGORIES.iter().enumerate() {
        let left = x + i as f32 * w / 4.;
        if e.workspace_section == i {
            rounded_rect(left + 2., y + 32., w / 4. - 4., 28., 4., [0.15, 0.16, 0.17]);
        }
        label(base, left + 4., y + 37., name, 0.8);
    }
    for (i, (name, _)) in SCRIPT_NODES[e.workspace_section].iter().enumerate() {
        let top = y + 76. + i as f32 * 28.;
        if top + 26. > y + panel.height as f32 {
            break;
        }
        label(base, x + 12., top + 4., name, 0.9);
    }
}

fn orientation_widget(e: &Editor, vx: i32, vw: i32, base: u32) {
    let (center, axes) = crate::editor_chrome::orientation_axes(e.camera, vx, vw);
    let colors = [[0.76, 0.36, 0.34], [0.35, 0.65, 0.45], [0.33, 0.56, 0.79]];
    for (i, point) in axes.iter().enumerate() {
        unsafe {
            glColor3f(colors[i][0], colors[i][1], colors[i][2]);
            glBegin(LINES);
            glVertex3f(center[0], center[1], 0.);
            glVertex3f(point[0], point[1], 0.);
            glEnd();
        }
    }
    rounded_rect(
        center[0] - 3.,
        center[1] - 3.,
        6.,
        6.,
        3.,
        [0.65, 0.67, 0.70],
    );
    for (i, point) in axes.iter().enumerate() {
        rounded_rect(point[0] - 7., point[1] - 7., 14., 14., 7., colors[i]);
        label(
            base,
            point[0] - 4.,
            point[1] - 10.,
            ["X", "Y", "Z"][i],
            0.95,
        );
    }
}

fn terrain_workspace(e: &Editor, panel: crate::dock::FloatRect, base: u32) {
    label(
        base,
        panel.x as f32 + 14.,
        panel.y as f32 + 8.,
        "Terrain tools",
        1.,
    );
    if let Some(brush) = e.terrain_brush {
        label(
            base,
            panel.x as f32 + 14.,
            panel.y as f32 + 28.,
            &format!("Brush radius {:.1}", brush.radius),
            0.75,
        );
    }
    for item in crate::terrain_toolbar::layout(
        panel.x,
        panel.width,
        e.terrain_brush.is_some(),
        e.terrain_paint.is_some(),
    ) {
        let y = item.y + panel.y + 44 - (TOP + 64);
        let active = crate::terrain_toolbar::active(item.command, e);
        rounded_rect(
            item.x as f32,
            y as f32,
            item.width as f32,
            crate::terrain_toolbar::HEIGHT as f32,
            5.,
            if active {
                [0.19, 0.22, 0.24]
            } else {
                [0.14, 0.15, 0.16]
            },
        );
        label(base, item.x as f32 + 7., y as f32 + 4., item.label, 0.92);
    }
}

fn workspace_bar(e: &Editor, vx: i32, vw: i32, base: u32) {
    use crate::editor_chrome::{header_controls, workspace_name, HeaderAction, Workspace};
    rgb_rect(vx as f32, TOP as f32, vw as f32, 36., [0.085, 0.09, 0.10]);
    let title_x = if e.workspace == Workspace::Scene {
        14.
    } else {
        84.
    };
    section_label(
        vx as f32 + title_x,
        TOP as f32 + 6.,
        workspace_name(e.workspace),
    );
    if e.workspace == Workspace::Scene && vw >= 480 {
        label(
            base,
            (vx + vw - 215) as f32,
            TOP as f32 + 8.,
            "Perspective",
            0.62,
        );
    }
    for (action, name, left, width) in header_controls(vw, e.workspace) {
        let x = (vx + left) as f32;
        if (action == HeaderAction::Grid && e.grid_visible) || action == HeaderAction::Scene {
            rounded_rect(
                x,
                TOP as f32 + 5.,
                width as f32,
                26.,
                6.,
                [0.15, 0.19, 0.23],
            );
        }
        label(base, x + 9., TOP as f32 + 8., name, 0.85);
    }
}

fn material_workspace(e: &Editor, panel: crate::dock::FloatRect, base: u32) {
    let (x, y, w) = (panel.x as f32, panel.y as f32, panel.width as f32);
    label(base, x + 14., y + 8., "Material properties", 1.);
    label(base, x + w - 92., y + 8., "Reset", 0.75);
    let Some(material) = e
        .selected
        .and_then(|i| e.scene.objects.get(i))
        .map(|o| e.object_material(o))
    else {
        return;
    };
    label(base, x + 14., y + 40., "Base color", 0.85);
    rounded_rect(
        x + w - 132.,
        y + 42.,
        116.,
        24.,
        5.,
        material.base_color[..3].try_into().unwrap(),
    );
    label(base, x + 14., y + 118., "Surface", 0.7);
    label(base, x + 14., y + 220., "Emission", 0.7);
    let factors = material.all_factors();
    for (index, top, name) in crate::editor_chrome::MATERIAL_FIELDS {
        let top = y + top as f32;
        label(base, x + 14., top + 2., name, 0.85);
        rounded_rect(x + w - 132., top, 116., 26., 5., [0.14, 0.15, 0.16]);
        let value = format!("{:.3}", factors[index]);
        let value = e
            .edit
            .as_ref()
            .filter(|edit| edit.field == Field::Material(index))
            .map_or(value.as_str(), |edit| edit.text.as_str());
        label(base, x + w - 124., top + 2., value, 0.95);
    }
}

fn draw_inspector(e: &Editor, geometry: crate::dock::Geometry, x: f32, h: i32, base: u32) {
    let offset = geometry.inspector_offset;
    let inspector_x = geometry.inspector_x.unwrap_or(x as i32);
    if let Some(r) = geometry.floating {
        unsafe {
            glScissor(r.x, h - r.y - r.height, r.width, r.height);
        }
        if e.workspace == crate::editor_chrome::Workspace::Scene {
            rounded_rect(
                r.x as f32,
                r.y as f32,
                r.width as f32,
                r.height as f32,
                8.,
                [0.095, 0.10, 0.11],
            );
        }
    }
    unsafe {
        if let Some(r) = geometry.floating {
            glScissor(r.x, h - r.y - r.height, r.width, r.height);
        } else {
            glScissor(
                inspector_x,
                BOTTOM + geometry.bottom_height,
                geometry.panel_width,
                (h - TOP - BOTTOM - geometry.bottom_height).max(0),
            );
        }
        glPushMatrix();
        glTranslatef(
            inspector_x as f32 - x,
            (offset
                + if geometry.floating.is_none() {
                    crate::editor::PANEL_SHIFT
                } else {
                    0
                }) as f32,
            0.,
        );
    }
    if crate::details::active(e) {
        draw_details(e, geometry, x, h, base);
        unsafe {
            glPopMatrix();
        }
        return;
    }
    if e.dock.scene_visible && geometry.inspector_offset == 0 && geometry.floating.is_none() {
        line(
            x + 12.,
            262.,
            x + geometry.panel_width as f32 - 12.,
            262.,
            0.20,
        );
    }
    if e.workspace != crate::editor_chrome::Workspace::Scene {
        use crate::editor_chrome::Workspace;
        let title = match e.workspace {
            Workspace::Materials => "Material properties",
            Workspace::Lighting => match e.workspace_section {
                1 => "Environment lighting",
                2 => "Point light",
                3 => "Spot light",
                _ => "Scene lighting",
            },
            Workspace::Audio => "Audio properties",
            Workspace::Effects => match e.workspace_section {
                1 => "Particle effects",
                2 => "Water effects",
                _ => "Post processing",
            },
            Workspace::Scene | Workspace::Scripting | Workspace::Terrain => unreachable!(),
        };
        label(base, x + 12., 272., title, 1.);
        if e.workspace == Workspace::Materials
            || (e.workspace == Workspace::Lighting && e.workspace_section < 2)
            || (e.workspace == Workspace::Effects && e.workspace_section == 0)
        {
            label(
                base,
                x + geometry.panel_width as f32 - 90.,
                272.,
                "Reset",
                0.75,
            );
        }
    } else {
        label(base, x + geometry.panel_width as f32 - 16., 272., "x", 0.65);
        let inspector = if e
            .selected
            .and_then(|i| e.scene.objects.get(i))
            .is_some_and(|o| o.parent.is_some())
        {
            "Inspector -- local"
        } else {
            "Inspector"
        };
        if e.water_view {
            label(base, x + 12., 272., "Water waves", 1.);
            label(base, x + 194., 272., "Back", 0.8);
        } else if e.particle_page.is_some() {
            label(base, x + 12., 272., "Particles", 1.);
            label(base, x + 194., 272., "Back", 0.8);
        } else if e.audio_view {
            label(base, x + 12., 272., "Audio emitter", 1.);
            label(base, x + 194., 272., "Back", 0.8);
        } else if e.lighting_view {
            label(
                base,
                x + 12.,
                272.,
                if e.post_view {
                    "Post processing"
                } else if e.environment_view {
                    "Environment"
                } else if e
                    .spot_light_index
                    .is_some_and(|i| i < e.scene.spot_lights.len())
                {
                    "Spot light"
                } else if e
                    .point_light_index
                    .is_some_and(|i| i < e.scene.point_lights.len())
                {
                    "Point light"
                } else {
                    "Scene light"
                },
                1.,
            );
            label(base, x + 120., 272., "Back", 0.6);
            label(
                base,
                x + 194.,
                272.,
                if e.spot_light_index.is_some()
                    || e.point_light_index
                        .is_some_and(|i| i < e.scene.point_lights.len())
                {
                    "Lights"
                } else {
                    "Reset"
                },
                0.8,
            );
        } else if e.material_view {
            label(base, x + 12., 272., inspector, 0.6);
            label(base, x + 120., 272., "Material", 1.);
            label(base, x + 194., 272., "Reset", 0.8);
        } else {
            label(base, x + 12., 272., "Object", 1.);
        }
    }
    let field = |fx: f32, fy: f32, fw: f32, value: String, id: Field| {
        let editing = e.edit.as_ref().filter(|v| v.field == id);
        rounded_rect(
            fx,
            fy,
            fw,
            26.,
            5.,
            if editing.is_some() {
                [0.25, 0.39, 0.47]
            } else {
                [0.16, 0.17, 0.18]
            },
        );
        rounded_rect(fx + 1., fy + 1., fw - 2., 24., 4., [0.105, 0.115, 0.125]);
        let text = editing.map_or(value.as_str(), |v| v.text.as_str());
        let clipped: String = text.chars().take((fw / 8.) as usize).collect();
        label(base, fx + 5., fy + 5., &clipped, 0.95);
    };
    if e.water_view {
        let button = |bx: f32, by: f32, width: f32, title: &str| {
            rounded_rect(bx, by, width, 26., 5., [0.15, 0.16, 0.17]);
            label(base, bx + 5., by + 5., title, 0.95);
        };
        let width = (geometry.panel_width - 28) as f32 / 2.;
        for (i, title) in ["Add wave", "Remove"].into_iter().enumerate() {
            button(x + 12. + i as f32 * (width + 4.), 310., width, title);
        }
        let count = e.scene.water_waves.waves().len();
        let selected = if count == 0 {
            0
        } else {
            e.water_wave_index % count + 1
        };
        button(
            x + 12.,
            344.,
            (geometry.panel_width - 24) as f32,
            &format!("Next wave  {selected}/{count}"),
        );
        let width = (geometry.panel_width - 32) as f32 / 3.;
        for (i, title) in ["Gentle", "Rough", "Flat"].into_iter().enumerate() {
            button(x + 12. + i as f32 * (width + 4.), 378., width, title);
        }
        for (i, title) in [
            if e.water_preview.is_some() {
                "Stop"
            } else {
                "Preview"
            },
            if e.water_preview.as_ref().is_some_and(|p| p.paused) {
                "Resume"
            } else {
                "Pause"
            },
            "Step",
        ]
        .into_iter()
        .enumerate()
        {
            button(x + 12. + i as f32 * (width + 4.), 412., width, title);
        }
        for (channel, name) in [
            "Amplitude",
            "Wavelength",
            "Speed",
            "Direction (deg)",
            "Phase (rad)",
        ]
        .into_iter()
        .enumerate()
        {
            let y = 450. + channel as f32 * 34.;
            label(base, x + 12., y + 5., name, 0.75);
            if let Some(value) = e.water_wave_value(channel) {
                field(
                    x + 136.,
                    y,
                    (geometry.panel_width - 148) as f32,
                    format!("{value:.3}"),
                    Field::WaterWave(channel),
                );
            }
        }
        label(base, x + 12., 634., "Waves are shared by the scene", 0.65);
    } else if e.lighting_view && e.post_view {
        let post = e.scene.post_processing;
        label(base, x + 12., 331., "Bloom", 0.75);
        rect(
            x + 136.,
            326.,
            (geometry.panel_width - 148) as f32,
            26.,
            0.06,
        );
        border(
            x + 136.,
            326.,
            (geometry.panel_width - 148) as f32,
            26.,
            0.25,
        );
        label(
            base,
            x + 141.,
            331.,
            if post.bloom { "On" } else { "Off" },
            0.95,
        );
        for (index, (name, value)) in [("Threshold", post.threshold), ("Strength", post.strength)]
            .into_iter()
            .enumerate()
        {
            let y = 360. + index as f32 * 34.;
            label(base, x + 12., y + 5., name, 0.75);
            field(
                x + 136.,
                y,
                (geometry.panel_width - 148) as f32,
                format!("{value:.3}"),
                Field::PostProcessing(index),
            );
        }
        label(base, x + 12., 467., "Antialiasing", 0.75);
        for (i, (name, mode)) in [
            ("Off", gana_core::Antialiasing::Off),
            ("FXAA low", gana_core::Antialiasing::FxaaLow),
            ("FXAA high", gana_core::Antialiasing::FxaaHigh),
        ]
        .into_iter()
        .enumerate()
        {
            let left = x + 12. + i as f32 * 78.;
            let active = post.antialiasing == mode;
            rect(left, 476., 72., 26., if active { 0.19 } else { 0.06 });
            border(left, 476., 72., 26., if active { 0.8 } else { 0.25 });
            label(base, left + 4., 481., name, 0.95);
        }
        label(base, x + 12., 521., "Render scale", 0.75);
        field(
            x + 136.,
            516.,
            (geometry.panel_width - 148) as f32,
            format!("{:.3}", post.render_scale),
            Field::PostProcessing(2),
        );
        label(base, x + 12., 563., "Quality preset", 0.75);
        for (i, (name, quality)) in [
            ("Fast", gana_core::RenderQuality::Performance),
            ("Balanced", gana_core::RenderQuality::Balanced),
            ("Quality", gana_core::RenderQuality::Quality),
        ]
        .into_iter()
        .enumerate()
        {
            let left = x + 12. + i as f32 * 78.;
            let active = post.matches_quality(quality);
            rect(left, 572., 72., 26., if active { 0.19 } else { 0.06 });
            border(left, 572., 72., 26., if active { 0.8 } else { 0.25 });
            label(base, left + 4., 577., name, 0.95);
        }
        label(base, x + 12., 615., "Contact preview", 0.75);
        rect(
            x + 136.,
            610.,
            (geometry.panel_width - 148) as f32,
            26.,
            0.06,
        );
        border(
            x + 136.,
            610.,
            (geometry.panel_width - 148) as f32,
            26.,
            0.25,
        );
        label(
            base,
            x + 141.,
            615.,
            if e.contact_shading { "On" } else { "Off" },
            0.95,
        );
        for (index, name) in ["Radius", "Strength"].into_iter().enumerate() {
            let y = 644. + index as f32 * 34.;
            label(base, x + 12., y + 5., name, 0.75);
            field(
                x + 136.,
                y,
                (geometry.panel_width - 148) as f32,
                format!("{:.3}", e.contact_settings[index]),
                Field::Contact(index),
            );
        }
        label(base, x + 12., 724., "Scene light settings", 0.75);
    } else if e.lighting_view && e.environment_view && e.weather_view {
        label(base, x + 12., 300., "Weather key", 0.9);
        for (index, (name, value)) in [
            "Hour",
            "Wind X",
            "Wind Y",
            "Wind Z",
            "Cloud",
            "Rain",
            "Snow",
            "Wetness",
            "Visibility",
        ]
        .into_iter()
        .zip(e.weather_values())
        .enumerate()
        {
            let y = 326. + index as f32 * 34.;
            label(base, x + 12., y + 5., name, 0.75);
            field(
                x + 136.,
                y,
                (geometry.panel_width - 148) as f32,
                format!("{value:.3}"),
                Field::Weather(index),
            );
        }
        for (i, name) in ["Previous", "Next", "Add", "Remove", "Off", "Back"]
            .into_iter()
            .enumerate()
        {
            label(
                base,
                x + 12. + (i % 3) as f32 * 74.,
                636. + (i / 3) as f32 * 28.,
                name,
                0.75,
            );
        }
    } else if e.lighting_view && e.environment_view && e.fog_view {
        label(base, x + 12., 300., "Height fog", 0.9);
        for (index, (name, value)) in [
            "Color R",
            "Color G",
            "Color B",
            "Density",
            "Base height",
            "Falloff",
        ]
        .into_iter()
        .zip(e.scene.lighting.fog.values())
        .enumerate()
        {
            let y = 326. + index as f32 * 34.;
            label(base, x + 12., y + 5., name, 0.75);
            field(
                x + 136.,
                y,
                (geometry.panel_width - 148) as f32,
                format!("{value:.4}"),
                Field::Fog(index),
            );
        }
        label(base, x + 12., 542., "Back to environment", 0.8);
    } else if e.lighting_view && e.environment_view {
        label(base, x + 12., 300., "Linear RGB", 0.65);
        for (index, (name, value)) in [
            "Sky R",
            "Sky G",
            "Sky B",
            "Ground R",
            "Ground G",
            "Ground B",
            "Reflection",
        ]
        .into_iter()
        .zip(e.scene.lighting.environment.values())
        .enumerate()
        {
            let y = 326. + index as f32 * 34.;
            label(base, x + 12., y + 5., name, 0.75);
            field(
                x + 136.,
                y,
                (geometry.panel_width - 148) as f32,
                format!("{value:.3}"),
                Field::Environment(index),
            );
        }
        label(base, x + 12., 555., "Sky background", 0.75);
        rect(
            x + 136.,
            550.,
            (geometry.panel_width - 148) as f32,
            26.,
            0.06,
        );
        border(
            x + 136.,
            550.,
            (geometry.panel_width - 148) as f32,
            26.,
            0.25,
        );
        label(
            base,
            x + 141.,
            555.,
            if e.scene.lighting.environment.background {
                "On"
            } else {
                "Off"
            },
            0.95,
        );
        for (i, name) in ["Daylight", "Sunset", "Night"].into_iter().enumerate() {
            let left = x + 12. + i as f32 * 78.;
            rect(left, 584., 72., 26., 0.06);
            border(left, 584., 72., 26., 0.25);
            label(base, left + 6., 589., name, 0.95);
        }
        label(base, x + 12., 623., "Height fog", 0.9);
        label(base, x + 12., 657., "Cloud coverage", 0.75);
        label(base, x + 12., 690., "Weather timeline", 0.9);
        field(
            x + 136.,
            652.,
            (geometry.panel_width - 148) as f32,
            format!("{:.3}", e.scene.lighting.cloud_coverage),
            Field::Environment(7),
        );
    } else if let Some(i) = e
        .spot_light_index
        .filter(|&i| e.lighting_view && i < e.scene.spot_lights.len())
    {
        label(
            base,
            x + 12.,
            300.,
            &format!("Spot {} of {}", i + 1, e.scene.spot_lights.len()),
            0.65,
        );
        let names = [
            "X",
            "Y",
            "Z",
            "Red",
            "Green",
            "Blue",
            "Intensity",
            "Radius",
            "Direction X",
            "Direction Y",
            "Direction Z",
            "Inner angle",
            "Outer angle",
        ];
        let values = e.scene.spot_lights[i].values();
        let channels = if e.spot_cone_page { 8..13 } else { 0..8 };
        for (row, channel) in channels.enumerate() {
            let y = 326. + row as f32 * 34.;
            label(base, x + 12., y + 5., names[channel], 0.75);
            field(
                x + 136.,
                y,
                (geometry.panel_width - 148) as f32,
                format!("{:.3}", values[channel]),
                Field::SpotLight(channel),
            );
        }
        if e.spot_cone_page {
            rect(x + 12., 510., (geometry.panel_width - 24) as f32, 26., 0.06);
            border(x + 12., 510., (geometry.panel_width - 24) as f32, 26., 0.25);
            label(base, x + 18., 515., "Aim at selection", 0.9);
        }
        label(
            base,
            x + 12.,
            590.,
            if e.spot_cone_page {
                "Show properties"
            } else {
                "Show cone settings"
            },
            0.7,
        );
        for (i, name) in ["Next", "Add", "Remove"].into_iter().enumerate() {
            let left = x + 12. + i as f32 * 78.;
            rect(left, 609., 72., 26., 0.06);
            border(left, 609., 72., 26., 0.25);
            label(base, left + 6., 614., name, 0.95);
        }
    } else if e.lighting_view
        && e.point_light_index
            .is_some_and(|i| i < e.scene.point_lights.len())
    {
        let i = e.point_light_index.unwrap();
        label(
            base,
            x + 12.,
            300.,
            &format!("Light {} of {}", i + 1, e.scene.point_lights.len()),
            0.65,
        );
        for (index, (name, value)) in ["X", "Y", "Z", "Red", "Green", "Blue", "Intensity", "Radius"]
            .into_iter()
            .zip(e.scene.point_lights[i].values())
            .enumerate()
        {
            let y = 326. + index as f32 * 34.;
            label(base, x + 12., y + 5., name, 0.75);
            field(
                x + 136.,
                y,
                (geometry.panel_width - 148) as f32,
                format!("{value:.3}"),
                Field::PointLight(index),
            );
        }
        for (i, name) in ["Next", "Add", "Remove"].into_iter().enumerate() {
            let left = x + 12. + i as f32 * 78.;
            rect(left, 609., 72., 26., 0.06);
            border(left, 609., 72., 26., 0.25);
            label(base, left + 6., 614., name, 0.95);
        }
    } else if e.lighting_view {
        label(base, x + 12., 300., "Direction toward light", 0.65);
        for (index, (name, value)) in ["X", "Y", "Z", "Intensity", "Ambient"]
            .into_iter()
            .zip(e.scene.lighting.values())
            .enumerate()
        {
            let y = 326. + index as f32 * 34.;
            label(base, x + 12., y + 5., name, 0.75);
            field(
                x + 136.,
                y,
                (geometry.panel_width - 148) as f32,
                format!("{value:.3}"),
                Field::Lighting(index),
            );
        }
        label(base, x + 12., 511., "Shadows", 0.75);
        rect(
            x + 136.,
            506.,
            (geometry.panel_width - 148) as f32,
            26.,
            0.06,
        );
        border(
            x + 136.,
            506.,
            (geometry.panel_width - 148) as f32,
            26.,
            if e.scene.lighting.shadows { 0.65 } else { 0.25 },
        );
        label(
            base,
            x + 145.,
            511.,
            if e.scene.lighting.shadows {
                "On"
            } else {
                "Off"
            },
            0.95,
        );
        label(base, x + 12., 548., "Shadow quality", 0.75);
        for (i, (name, quality)) in [
            ("Low", gana_core::ShadowQuality::Low),
            ("Med", gana_core::ShadowQuality::Medium),
            ("High", gana_core::ShadowQuality::High),
        ]
        .into_iter()
        .enumerate()
        {
            let left = x + 136. + i as f32 * 37.;
            let active = e.scene.lighting.shadow_quality == quality;
            rect(left, 543., 36., 26., if active { 0.19 } else { 0.06 });
            border(left, 543., 36., 26., if active { 0.8 } else { 0.25 });
            label(base, left + 4., 548., name, 0.95);
        }
        label(base, x + 12., 582., "Exposure (EV)", 0.75);
        field(
            x + 136.,
            577.,
            (geometry.panel_width - 148) as f32,
            format!("{:.3}", e.scene.lighting.exposure),
            Field::Lighting(5),
        );
        label(base, x + 12., 652., "Spot lights", 0.75);
        rect(
            x + 136.,
            647.,
            (geometry.panel_width - 148) as f32,
            26.,
            0.06,
        );
        border(
            x + 136.,
            647.,
            (geometry.panel_width - 148) as f32,
            26.,
            0.25,
        );
        label(
            base,
            x + 141.,
            652.,
            if e.scene.spot_lights.is_empty() {
                "Add"
            } else {
                "Edit"
            },
            0.95,
        );
        label(base, x + 12., 686., "Environment", 0.75);
        rect(
            x + 136.,
            681.,
            (geometry.panel_width - 148) as f32,
            26.,
            0.06,
        );
        border(
            x + 136.,
            681.,
            (geometry.panel_width - 148) as f32,
            26.,
            0.25,
        );
        label(base, x + 141., 686., "Edit", 0.95);
        label(base, x + 12., 616., "Point lights", 0.75);
        rect(
            x + 136.,
            611.,
            (geometry.panel_width - 148) as f32,
            26.,
            0.06,
        );
        border(
            x + 136.,
            611.,
            (geometry.panel_width - 148) as f32,
            26.,
            0.25,
        );
        label(
            base,
            x + 141.,
            616.,
            if e.scene.point_lights.is_empty() {
                "Add"
            } else {
                "Edit"
            },
            0.95,
        );
    } else if let Some(o) = e.selected.and_then(|i| e.scene.objects.get(i)) {
        if let Some(page) = e.particle_page {
            let button = |bx: f32, by: f32, width: f32, text: &str, active: bool| {
                rounded_rect(
                    bx,
                    by,
                    width,
                    26.,
                    5.,
                    if active {
                        [0.20, 0.21, 0.22]
                    } else {
                        [0.15, 0.16, 0.17]
                    },
                );
                label(base, bx + 5., by + 5., text, 0.95);
            };
            let width = (geometry.panel_width - 32) as f32 / 3.;
            for (i, title) in ["Setup", "Motion", "Color"].into_iter().enumerate() {
                button(
                    x + 12. + i as f32 * (width + 4.),
                    310.,
                    width,
                    title,
                    page == i,
                );
            }
            let emitter = e
                .selected_particle_index()
                .map(|i| &e.scene.particle_emitters[i]);
            button(
                x + 12.,
                344.,
                (geometry.panel_width - 24) as f32,
                if emitter.is_some() {
                    "Remove emitter"
                } else {
                    "Add emitter"
                },
                false,
            );
            if let Some(emitter) = emitter {
                let width = (geometry.panel_width - 32) as f32 / 3.;
                let paused = e
                    .particle_preview
                    .as_ref()
                    .is_some_and(|p| p.object == emitter.object && p.paused);
                for (i, title) in [
                    if emitter.autostart {
                        "Auto: On"
                    } else {
                        "Auto: Off"
                    },
                    if paused { "Resume" } else { "Pause" },
                    "Step",
                ]
                .into_iter()
                .enumerate()
                {
                    button(
                        x + 12. + i as f32 * (width + 4.),
                        378.,
                        width,
                        title,
                        i == 1 && paused,
                    );
                }
                let width = (geometry.panel_width - 32) as f32 / 3.;
                let active = e
                    .particle_preview
                    .as_ref()
                    .is_some_and(|p| p.object == emitter.object);
                for (i, title) in [if active { "Stop" } else { "Preview" }, "Restart", "Burst"]
                    .into_iter()
                    .enumerate()
                {
                    button(
                        x + 12. + i as f32 * (width + 4.),
                        412.,
                        width,
                        title,
                        i == 0 && active,
                    );
                }
                let range = match page {
                    0 => 0..9,
                    1 => 9..17,
                    _ => 17..25,
                };
                for (row, channel) in range.enumerate() {
                    let y = 450. + row as f32 * 28.;
                    label(
                        base,
                        x + 12.,
                        y + 5.,
                        crate::particle_fields::LABELS[channel],
                        0.75,
                    );
                    if let Some(value) = crate::particle_fields::value(emitter, channel) {
                        field(
                            x + 136.,
                            y,
                            (geometry.panel_width - 148) as f32,
                            value,
                            Field::Particle(channel),
                        );
                    }
                }
                if page == 0 {
                    label(
                        base,
                        x + 12.,
                        679.,
                        crate::particle_fields::LABELS[26],
                        0.75,
                    );
                    field(
                        x + 136.,
                        674.,
                        (geometry.panel_width - 148) as f32,
                        crate::particle_fields::value(emitter, 26).unwrap(),
                        Field::Particle(26),
                    );
                }
                if page == 1 {
                    label(
                        base,
                        x + 12.,
                        679.,
                        crate::particle_fields::LABELS[25],
                        0.75,
                    );
                    field(
                        x + 136.,
                        674.,
                        (geometry.panel_width - 148) as f32,
                        crate::particle_fields::value(emitter, 25).unwrap(),
                        Field::Particle(25),
                    );
                }
                if page == 2 {
                    let width = (geometry.panel_width - 32) as f32 / 3.;
                    let shape = if emitter.settings.sprite_texture.is_some() {
                        "Custom"
                    } else {
                        match emitter.settings.sprite {
                            gana_core::ParticleSprite::Square => "Square",
                            gana_core::ParticleSprite::Soft => "Soft",
                        }
                    };
                    for (i, title) in [shape, "Import", "Clear"].into_iter().enumerate() {
                        button(
                            x + 12. + i as f32 * (width + 4.),
                            680.,
                            width,
                            title,
                            i == 2 && emitter.settings.sprite_texture.is_some(),
                        );
                    }
                }
            }
        } else if e.audio_view {
            let emitter = e.selected_audio_index().map(|i| &e.scene.audio_emitters[i]);
            let button = |y: f32, text: &str| {
                rect(x + 12., y, (geometry.panel_width - 24) as f32, 26., 0.06);
                border(x + 12., y, (geometry.panel_width - 24) as f32, 26., 0.25);
                label(base, x + 17., y + 5., text, 0.95);
            };
            button(
                310.,
                if emitter.is_some() {
                    "Replace audio"
                } else {
                    "Attach audio"
                },
            );
            if let Some(emitter) = emitter {
                button(
                    344.,
                    match emitter.start {
                        gana_core::AudioStart::SceneStart => "Start: Scene",
                        gana_core::AudioStart::Interact => "Start: Interaction",
                    },
                );
                button(
                    378.,
                    if emitter.looping {
                        "Loop: On"
                    } else {
                        "Loop: Off"
                    },
                );
                button(
                    412.,
                    if emitter.spatial {
                        "Spatial: On"
                    } else {
                        "Spatial: Off"
                    },
                );
                button(446., &format!("Bus: {:?}", emitter.bus));
                for (index, (name, value)) in [
                    ("Gain", emitter.gain),
                    ("Pitch", emitter.pitch),
                    ("Min distance", emitter.min_distance),
                    ("Max distance", emitter.max_distance),
                ]
                .into_iter()
                .enumerate()
                {
                    let y = 488. + index as f32 * 34.;
                    label(base, x + 12., y + 5., name, 0.75);
                    field(
                        x + 136.,
                        y,
                        (geometry.panel_width - 148) as f32,
                        format!("{value:.3}"),
                        Field::Audio(index),
                    );
                }
                button(632., "Remove audio");
                button(666., "Preview audio");
                button(700., "Stop preview");
                button(734., &format!("Next clip (current {})", emitter.clip));
            } else {
                label(
                    base,
                    x + 12.,
                    350.,
                    "Attach a WAV to configure playback",
                    0.65,
                );
            }
        } else if e.material_view {
            let material = e.object_material(o);
            label(
                base,
                x + 12.,
                300.,
                if o.material.is_some() {
                    "Object override"
                } else {
                    "First source material"
                },
                0.65,
            );
            for (index, (name, value)) in [
                "Red",
                "Green",
                "Blue",
                "Alpha",
                "Roughness",
                "Metallic",
                "Emission R",
                "Emission G",
                "Emission B",
            ]
            .into_iter()
            .zip(material.all_factors())
            .enumerate()
            {
                let y = 326. + index as f32 * 34.;
                label(base, x + 12., y + 5., name, 0.75);
                field(
                    x + 136.,
                    y,
                    (geometry.panel_width - 148) as f32,
                    format!("{value:.3}"),
                    Field::Material(index),
                );
            }
            rgb_rect(
                x + 12.,
                644.,
                52.,
                24.,
                material.base_color[..3].try_into().unwrap(),
            );
            label(base, x + 74., 647., "Choose color", 0.85);
        } else {
            label(base, x + 12., 290., "Name", 0.65);
            field(
                x + 12.,
                310.,
                (geometry.panel_width - 24) as f32,
                o.name.clone(),
                Field::Name,
            );
            for (g, (title, y, values)) in [
                ("Position", 346., o.transform.position),
                ("Rotation", 405., o.transform.rotation),
                ("Scale", 464., o.transform.scale),
            ]
            .into_iter()
            .enumerate()
            {
                label(base, x + 12., y, title, 0.65);
                for (a, v) in values.into_iter().enumerate() {
                    field(
                        x + 12. + a as f32 * ((geometry.panel_width - 36) / 3 + 6) as f32,
                        y + 20.,
                        ((geometry.panel_width - 36) / 3) as f32,
                        format!("{:.2}", v),
                        Field::Value(g, a),
                    );
                }
            }
            if let Some(collider) = e.scene.box_colliders.iter().find(|c| c.object == o.id) {
                let kind = if collider.trigger {
                    "Box collider: trigger"
                } else if collider.body.is_some() {
                    "Box collider: dynamic"
                } else {
                    "Box collider: static"
                };
                label(base, x + 12., 530., kind, 0.75);
                if let Some(body) = collider.body {
                    label(
                        base,
                        x + 12.,
                        552.,
                        &format!("Mass: {:.2}", body.mass),
                        0.65,
                    );
                }
                label(base, x + 12., 576., "Ctrl+P to edit physics", 0.6);
            }
            let zone = e.scene.audio_zones.iter().find(|z| z.object == o.id);
            label(base, x + 12., 615., "Audio zone", 0.75);
            rect(
                x + 136.,
                610.,
                (geometry.panel_width - 148) as f32,
                26.,
                0.06,
            );
            border(
                x + 136.,
                610.,
                (geometry.panel_width - 148) as f32,
                26.,
                0.25,
            );
            label(
                base,
                x + 141.,
                615.,
                if zone.is_some() { "Remove" } else { "Add" },
                0.95,
            );
            if let Some(zone) = zone {
                for (index, (name, value)) in [
                    ("Inner radius", zone.inner_radius),
                    ("Outer radius", zone.outer_radius),
                    ("Wet level", zone.wet),
                    ("Feedback", zone.feedback),
                ]
                .into_iter()
                .enumerate()
                {
                    let y = 638. + index as f32 * 28.;
                    label(base, x + 12., y + 5., name, 0.75);
                    field(
                        x + 136.,
                        y,
                        (geometry.panel_width - 148) as f32,
                        format!("{value:.3}"),
                        Field::AudioZone(index),
                    );
                }
            }
        }
    } else {
        label(base, x + 12., 300., "Select an object", 0.6);
    }
    unsafe {
        glPopMatrix();
    }
}

pub fn draw_detached_inspector(e: &Editor, w: i32, h: i32, base: u32) {
    let (w, h) = (w.max(1), h.max(1));
    unsafe {
        glDisable(SCISSOR);
        glDisable(DEPTH_TEST);
        glViewport(0, 0, w, h);
        glClearColor(0.035, 0.035, 0.035, 1.);
        glClear(COLOR | DEPTH);
        glMatrixMode(PROJECTION);
        glLoadIdentity();
        glOrtho(0., w as f64, h as f64, 0., -1., 1.);
        glMatrixMode(MODELVIEW);
        glLoadIdentity();
        glEnable(SCISSOR);
        glScissor(0, 0, w, h);
    }
    let geometry = crate::details::detached_geometry(w, h);
    draw_inspector(e, geometry, 0., h, base);
    unsafe {
        glDisable(SCISSOR);
    }
}

pub fn draw_tooltip(hover: &tooltip::Hover, w: i32, h: i32, base: u32) {
    let Some(tool) = hover.current() else { return };
    let width = (tool.text.len() as f32 * 9. + 24.).min((w - 8).max(1) as f32);
    let x = (tool.x as f32).min((w as f32 - width - 4.).max(4.));
    if h < 80 {
        return;
    }
    let y = ((tool.y + 36) as f32).min((h - 34) as f32);
    rect(x, y, width, 30., 0.035);
    border(x, y, width, 30., 0.42);
    label(base, x + 8., y + 6., tool.text, 0.95);
}

pub fn draw_character_bones(
    w: i32,
    h: i32,
    base: u32,
    camera: crate::math::Camera,
    bones: &[[[f32; 3]; 2]],
    selected: Option<([f32; 3], &str)>,
) {
    if w <= 0 || h <= 0 {
        return;
    }
    unsafe {
        glDisable(DEPTH_TEST);
        glMatrixMode(PROJECTION);
        glLoadIdentity();
        glOrtho(0., w as f64, h as f64, 0., -1., 1.);
        glMatrixMode(MODELVIEW);
        glLoadIdentity();
    }
    for [a, b] in bones {
        let project = |p| camera.project(crate::math::V3::from(p), w as f32, h as f32);
        if let (Some((ax, ay)), Some((bx, by))) = (project(*a), project(*b)) {
            line(ax, ay, bx, by, 0.95);
            rect(bx - 2., by - 2., 4., 4., 1.);
        }
    }
    if let Some((point, name)) = selected {
        if let Some((x, y)) = camera.project(crate::math::V3::from(point), w as f32, h as f32) {
            rect(x - 4., y - 4., 8., 8., 1.);
            label(
                base,
                x + 8.,
                y - 12.,
                &format!("{name} | XYZ 5deg | Shift reverse | R reset"),
                1.,
            );
        }
    }
}

pub struct CharacterControls<'a> {
    pub face_picker: Option<crate::character_preview::FacePickerPage<'a>>,
    pub take_picker: Option<crate::character_preview::TakePickerPage<'a>>,
    pub take: (&'a str, usize, usize),
    pub notice: Option<&'a str>,
    pub event_input: Option<&'a [u16]>,
    pub editing_take_name: bool,
    pub events: &'a [gana_core::AnimationEvent],
    pub joint_keys: &'a [gana_core::Keyframe],
    pub selected_joint_key: Option<f32>,
    pub key_editable: bool,
    pub interpolation: Option<gana_core::Interpolation>,
    pub selected_event: Option<usize>,
    pub playback_event: Option<&'a str>,
    pub event_log: Option<&'a [gana_core::AnimationEvent]>,
}

pub fn draw_character_controls(
    w: i32,
    h: i32,
    base: u32,
    playing: bool,
    transport: (f64, f64, f64, bool, Option<(f64, f64)>),
    take: CharacterControls<'_>,
    skeleton: bool,
) {
    let (time, duration, speed, looping, loop_range) = transport;
    unsafe {
        glDisable(DEPTH_TEST);
        glMatrixMode(PROJECTION);
        glLoadIdentity();
        glOrtho(0., w as f64, h as f64, 0., -1., 1.);
        glMatrixMode(MODELVIEW);
        glLoadIdentity();
    }
    let CharacterControls {
        face_picker,
        take_picker,
        take: (name, index, count),
        notice,
        event_input,
        editing_take_name,
        events,
        joint_keys,
        selected_joint_key,
        key_editable,
        interpolation,
        selected_event,
        playback_event,
        event_log,
    } = take;
    rect(12., 12., 110., 24., 0.035);
    border(12., 12., 110., 24., 0.4);
    label(
        base,
        15.,
        15.,
        if event_log.is_some() {
            "Events on [V]"
        } else {
            "Events off [V]"
        },
        0.95,
    );
    rect(128., 12., 114., 24., 0.035);
    border(128., 12., 114., 24., 0.4);
    label(base, 131., 15., "Key joint [T]", 0.95);
    for ((x, y, width, height), name) in crate::character_preview::joint_key_controls()
        .into_iter()
        .zip(["Move", "Copy", "Delete"])
    {
        rect(x as f32, y as f32, width as f32, height as f32, 0.035);
        border(
            x as f32,
            y as f32,
            width as f32,
            height as f32,
            if key_editable { 0.4 } else { 0.15 },
        );
        label(
            base,
            x as f32 + 3.,
            y as f32 + 3.,
            name,
            if key_editable { 0.95 } else { 0.4 },
        );
    }
    rect(468., 12., 122., 24., 0.035);
    border(468., 12., 122., 24., 0.4);
    label(
        base,
        471.,
        15.,
        match interpolation {
            Some(gana_core::Interpolation::Step) => "Interp: Step",
            Some(gana_core::Interpolation::Linear) => "Interp: Linear",
            Some(gana_core::Interpolation::Cubic) => "Interp: Cubic",
            None => "Interp: None",
        },
        0.95,
    );
    rect(596., 12., 90., 24., 0.035);
    border(596., 12., 90., 24., 0.4);
    label(base, 599., 15., "Smooth", 0.95);
    rect(692., 12., 100., 24., 0.035);
    border(692., 12., 100., 24., 0.4);
    label(base, 695., 15., "Takes", 0.95);
    if let Some(log) = event_log {
        rect(12., 40., 250., 150., 0.035);
        border(12., 40., 250., 150., 0.4);
        label(base, 18., 44., "Recent playback events", 0.95);
        for (i, event) in log.iter().rev().take(6).enumerate() {
            let name: String = event.name.chars().take(22).collect();
            label(
                base,
                18.,
                64. + i as f32 * 19.,
                &format!("{:.3}s {name}", event.time),
                0.95,
            );
        }
    }
    let (x, y, bw, bh) = crate::character_preview::animation_export_control(w, h);
    rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
    border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
    label(base, x as f32 + 3., y as f32 + 3., "Export clip", 0.95);
    let (x, y, bw, bh) = crate::character_preview::animation_import_control(w, h);
    rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
    border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
    label(base, x as f32 + 3., y as f32 + 3., "Load clip", 0.95);
    let (x, y, bw, bh) = crate::character_preview::animation_retarget_control(w, h);
    rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
    border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
    label(base, x as f32 + 3., y as f32 + 3., "Retarget glTF", 0.95);
    let (x, y, bw, bh) = crate::character_preview::animation_retarget_root_control(w, h);
    rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
    border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
    label(base, x as f32 + 3., y as f32 + 3., "Retarget + root", 0.95);
    let (x, y, bw, bh) = crate::character_preview::animation_retarget_map_control(w, h);
    rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
    border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
    label(base, x as f32 + 3., y as f32 + 3., "Use joint map", 0.95);
    let (x, y, bw, bh) = crate::character_preview::animation_save_map_control(w, h);
    rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
    border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
    label(
        base,
        x as f32 + 3.,
        y as f32 + 3.,
        "Save map template",
        0.95,
    );
    for ((x, y, bw, bh), name) in crate::character_preview::take_file_controls(w, h)
        .into_iter()
        .zip(["Save take", "Load take"])
    {
        rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
        border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
        label(base, x as f32 + 3., y as f32 + 3., name, 0.95);
    }
    let (x, y, bw, bh) = crate::character_preview::face_key_control(w, h);
    rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
    border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
    label(base, x as f32 + 3., y as f32 + 3., "Key face take", 0.95);
    for ((x, y, bw, bh), name) in crate::character_preview::morph_file_controls(w, h)
        .into_iter()
        .zip(["Save morph", "Load morph"])
    {
        rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
        border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
        label(base, x as f32 + 3., y as f32 + 3., name, 0.95);
    }
    for ((x, y, bw, bh), name) in crate::character_preview::facial_expression_controls(w, h)
        .into_iter()
        .zip(["Save face", "Load face", "Edit face"])
    {
        rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
        border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
        label(base, x as f32 + 3., y as f32 + 3., name, 0.95);
    }
    let (x, y, bw, bh) = crate::character_preview::animation_remove_control(w, h);
    rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
    border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
    label(base, x as f32 + 3., y as f32 + 3., "Remove clip", 0.95);
    let (x, y, bw, bh) = crate::character_preview::animation_duplicate_control(w, h);
    rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
    border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
    label(base, x as f32 + 3., y as f32 + 3., "Copy take", 0.95);
    let (x, y, bw, bh) = crate::character_preview::animation_rename_control(w, h);
    rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
    border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
    label(base, x as f32 + 3., y as f32 + 3., "Rename take", 0.95);
    for ((x, y, bw, bh), name) in crate::character_preview::offset_controls(w, h)
        .into_iter()
        .zip(["Save offsets", "Load offsets"])
    {
        rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
        border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
        label(base, x as f32 + 3., y as f32 + 3., name, 0.95);
    }
    for ((x, y, bw, bh), name) in crate::character_preview::loop_controls(w, h)
        .into_iter()
        .zip(["In [I]", "Out [O]", "Clear [U]"])
    {
        rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
        border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
        label(base, x as f32 + 3., y as f32 + 3., name, 0.95);
    }
    for ((x, y, bw, bh), name) in crate::character_preview::event_controls(w, h)
        .into_iter()
        .zip(["Add event", "Remove", "Prev event", "Next event"])
    {
        rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
        border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
        label(base, x as f32 + 3., y as f32 + 3., name, 0.95);
    }
    for ((x, y, bw, bh), name) in crate::character_preview::event_file_controls(w, h)
        .into_iter()
        .zip(["Save", "Load", "Rename", "Move"])
    {
        rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
        border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
        label(base, x as f32 + 3., y as f32 + 3., name, 0.95);
    }
    if let Some(notice) = notice {
        label(base, ((w - 332) / 2) as f32, (h - 400) as f32, notice, 0.95);
    }
    if let Some(input) = event_input {
        let text = String::from_utf16_lossy(input);
        label(
            base,
            ((w - 332) / 2) as f32,
            (h - 424) as f32,
            &format!(
                "{}: {} | Enter / Esc",
                if editing_take_name {
                    "Take name"
                } else {
                    "Event name"
                },
                text.chars().take(18).collect::<String>()
            ),
            0.95,
        );
    }
    if let Some(event) = playback_event {
        label(
            base,
            ((w - 332) / 2) as f32,
            (h - 448) as f32,
            &format!("Last event: {}", event.chars().take(27).collect::<String>()),
            0.95,
        );
    }
    let short_name: String = name.chars().take(24).collect();
    label(
        base,
        ((w - 332) / 2) as f32,
        (h - 185) as f32,
        &format!("{index}/{count}  {short_name}"),
        0.95,
    );
    let bx = ((w - 332) / 2 + 252) as f32;
    let by = (h - 188) as f32;
    rect(bx, by, 78., 24., 0.035);
    border(bx, by, 78., 24., 0.4);
    label(
        base,
        bx + 3.,
        by + 3.,
        if skeleton {
            "Bones on [B]"
        } else {
            "Bones off [B]"
        },
        0.95,
    );
    for ((x, y, bw, bh), name) in crate::character_preview::transport_controls(w, h)
        .into_iter()
        .zip([
            "Slower [-]",
            "Faster [+]",
            if looping {
                "Loop on [L]"
            } else {
                "Loop off [L]"
            },
            "|<",
            ">|",
        ])
    {
        rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
        border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
        label(base, x as f32 + 3., y as f32 + 3., name, 0.95);
    }
    let (x, y, width, height) = crate::character_preview::timeline_rect(w, h);
    rect(x as f32, y as f32, width as f32, height as f32, 0.035);
    let progress = if duration > 0. {
        (time / duration).clamp(0., 1.)
    } else {
        0.
    };
    rect(
        x as f32,
        y as f32,
        width as f32 * progress as f32,
        height as f32,
        0.35,
    );
    border(x as f32, y as f32, width as f32, height as f32, 0.4);
    if let Some((start, end)) = loop_range {
        if duration > 0. {
            for mark in [start, end] {
                let px = x as f32 + width as f32 * (mark / duration).clamp(0., 1.) as f32;
                rect(px - 1., y as f32 - 3., 2., height as f32 + 6., 0.95);
            }
        }
    }
    if duration > 0. {
        let mut occupied = vec![false; width as usize + 1];
        for event in events {
            let pixel = (f64::from(width) * (f64::from(event.time) / duration).clamp(0., 1.))
                .round() as usize;
            occupied[pixel] = true;
        }
        for (pixel, _) in occupied.iter().enumerate().filter(|(_, used)| **used) {
            rect(x as f32 + pixel as f32 - 1., y as f32 - 6., 3., 4., 0.75);
        }
        occupied.fill(false);
        for key in joint_keys {
            let pixel = (f64::from(width) * (f64::from(key.time) / duration).clamp(0., 1.)).round()
                as usize;
            occupied[pixel] = true;
        }
        for (pixel, _) in occupied.iter().enumerate().filter(|(_, used)| **used) {
            rect(
                x as f32 + pixel as f32 - 1.,
                y as f32 + height as f32 - 4.,
                3.,
                4.,
                1.,
            );
        }
        if let Some(time) = selected_joint_key {
            let px = x as f32 + width as f32 * (f64::from(time) / duration).clamp(0., 1.) as f32;
            rect(px - 2., y as f32 + height as f32 - 6., 5., 6., 0.75);
        }
        if let Some(event) = selected_event.and_then(|i| events.get(i)) {
            let px =
                x as f32 + width as f32 * (f64::from(event.time) / duration).clamp(0., 1.) as f32;
            rect(px - 2., y as f32 - 9., 5., 7., 1.);
        }
    }
    label(
        base,
        x as f32,
        y as f32 - 22.,
        &format!(
            "{time:.2}s / {duration:.2}s | {speed}x | Loop {} [L]",
            if looping { "on" } else { "off" }
        ),
        0.95,
    );
    let labels = [
        "Previous",
        if playing { "Pause" } else { "Play" },
        "Next",
        "Close",
    ];
    for ((x, y, bw, bh), name) in crate::character_preview::controls(w, h)
        .into_iter()
        .zip(labels)
    {
        rect(x as f32, y as f32, bw as f32, bh as f32, 0.035);
        border(x as f32, y as f32, bw as f32, bh as f32, 0.4);
        label(base, x as f32 + 9., y as f32 + 6., name, 0.95);
    }
    if let Some(picker) = face_picker {
        let (left, top, width, row) = crate::character_preview::face_picker_rect(w);
        let (x, y, width, row) = (left as f32, top as f32, width as f32, row as f32);
        rect(x, y, width, row * 11., 0.035);
        border(x, y, width, row * 11., 0.4);
        label(
            base,
            x + 4.,
            y + 3.,
            &format!("Face {}/{}   Close", picker.page + 1, picker.pages),
            0.95,
        );
        for (i, target) in picker.rows.iter().enumerate() {
            let top = y + (i + 1) as f32 * row;
            if target.selected {
                rect(x + 2., top, width - 4., row, 0.25);
            }
            let name: String = target.name.chars().take(20).collect();
            label(
                base,
                x + 4.,
                top + 3.,
                &format!(
                    "{} {name} {:.2}",
                    if target.overridden { "*" } else { " " },
                    target.weight
                ),
                0.95,
            );
        }
        label(base, x + 4., y + row * 9. + 3., "Previous", 0.95);
        label(base, x + width / 2. + 4., y + row * 9. + 3., "Next", 0.95);
        for (i, name) in ["-", "+", "Reset", "Clear"].iter().enumerate() {
            label(
                base,
                x + i as f32 * width / 4. + 4.,
                y + row * 10. + 3.,
                name,
                0.95,
            );
        }
    }
    if let Some(picker) = take_picker {
        let (x, y, width, row) = crate::character_preview::take_picker_rect(w);
        let x = x as f32;
        let y = y as f32;
        let width = width as f32;
        let row = row as f32;
        rect(x, y, width, row * 10., 0.035);
        border(x, y, width, row * 10., 0.4);
        label(
            base,
            x + 4.,
            y + 3.,
            &format!("Takes {}/{}", picker.page + 1, picker.pages),
            0.95,
        );
        for (i, take) in picker.rows.iter().enumerate() {
            let top = y + (i + 1) as f32 * row;
            if take.selected {
                rect(x + 2., top, width - 4., row, 0.25);
            }
            if take.focused {
                border(x + 2., top, width - 4., row, 0.85);
            }
            let name: String = take.name.chars().take(25).collect();
            label(
                base,
                x + 4.,
                top + 3.,
                &format!("{} {name}", if take.session { "S" } else { "I" }),
                0.95,
            );
        }
        label(base, x + 4., y + 9. * row + 3., "Previous", 0.95);
        label(base, x + width / 2. + 4., y + 9. * row + 3., "Next", 0.95);
    }
}

pub fn draw_dock_preview(side: crate::dock::Side, w: i32, h: i32, panel_width: i32) {
    let x = match side {
        crate::dock::Side::Left => 0.,
        crate::dock::Side::Right => (w - panel_width).max(0) as f32,
    };
    unsafe {
        let blending = glIsEnabled(0x0be2) != 0;
        glEnable(0x0be2);
        glBlendFunc(0x0302, 0x0303);
        glColor4f(0.20, 0.36, 0.46, 0.18);
        glBegin(QUADS);
        for (px, py) in [
            (x, TOP as f32),
            (x + panel_width as f32, TOP as f32),
            (x + panel_width as f32, (h - BOTTOM) as f32),
            (x, (h - BOTTOM) as f32),
        ] {
            glVertex3f(px, py, 0.);
        }
        glEnd();
        if !blending {
            glDisable(0x0be2);
        }
    }
}

fn collection_icon(name: &str, x: f32, y: f32) {
    type IconPaths = &'static [&'static [(f32, f32)]];
    // Shared, small vector symbols keep collections legible at normal UI scale.
    let (tone, paths): ([f32; 3], IconPaths) = match name {
        "Scene & objects" => (
            [0.51, 0.69, 0.83],
            &[
                &[(3., 7.), (10., 3.), (17., 7.), (10., 11.), (3., 7.)],
                &[(3., 7.), (3., 14.), (10., 18.), (17., 14.), (17., 7.)],
                &[(10., 11.), (10., 18.)],
            ],
        ),
        "World & terrain" => (
            [0.45, 0.72, 0.58],
            &[
                &[(2., 16.), (8., 6.), (12., 12.), (15., 8.), (19., 16.)],
                &[(5., 16.), (18., 16.)],
            ],
        ),
        "Animation" => (
            [0.72, 0.59, 0.82],
            &[
                &[(10., 3.), (13., 6.), (10., 9.), (7., 6.), (10., 3.)],
                &[(4., 17.), (7., 12.), (13., 12.), (16., 17.)],
            ],
        ),
        "Lighting" => (
            [0.84, 0.70, 0.43],
            &[
                &[(10., 6.), (14., 10.), (10., 14.), (6., 10.), (10., 6.)],
                &[(10., 2.), (10., 4.)],
                &[(10., 16.), (10., 18.)],
                &[(2., 10.), (4., 10.)],
                &[(16., 10.), (18., 10.)],
            ],
        ),
        "Materials & rendering" => (
            [0.73, 0.57, 0.76],
            &[
                &[
                    (10., 3.),
                    (16., 6.),
                    (18., 11.),
                    (15., 16.),
                    (10., 18.),
                    (5., 16.),
                    (2., 11.),
                    (4., 6.),
                    (10., 3.),
                ],
                &[(5., 15.), (15., 5.)],
            ],
        ),
        "Audio & effects" => (
            [0.48, 0.69, 0.78],
            &[&[
                (2., 11.),
                (5., 11.),
                (7., 5.),
                (10., 16.),
                (13., 4.),
                (16., 11.),
                (19., 11.),
            ]],
        ),
        "Scripting" => (
            [0.53, 0.66, 0.83],
            &[
                &[(3., 5.), (8., 5.), (8., 10.), (3., 10.), (3., 5.)],
                &[(12., 11.), (17., 11.), (17., 16.), (12., 16.), (12., 11.)],
                &[(8., 8.), (14., 8.), (14., 11.)],
            ],
        ),
        "Interface & localization" => (
            [0.56, 0.70, 0.76],
            &[
                &[(3., 4.), (17., 4.), (17., 16.), (3., 16.), (3., 4.)],
                &[(3., 8.), (17., 8.)],
                &[(7., 8.), (7., 16.)],
            ],
        ),
        "Cinematics" => (
            [0.76, 0.58, 0.50],
            &[
                &[(3., 7.), (17., 7.), (17., 16.), (3., 16.), (3., 7.)],
                &[(3., 7.), (5., 3.), (19., 3.), (17., 7.)],
                &[(8., 3.), (6., 7.)],
                &[(14., 3.), (12., 7.)],
            ],
        ),
        "Physics & navigation" => (
            [0.52, 0.73, 0.67],
            &[
                &[(10., 3.), (17., 10.), (10., 17.), (3., 10.), (10., 3.)],
                &[(3., 10.), (17., 10.)],
                &[(10., 3.), (10., 17.)],
            ],
        ),
        "Networking" => (
            [0.59, 0.64, 0.83],
            &[
                &[(3., 4.), (8., 4.), (8., 9.), (3., 9.), (3., 4.)],
                &[(12., 12.), (17., 12.), (17., 17.), (12., 17.), (12., 12.)],
                &[(8., 7.), (14., 7.), (14., 12.)],
            ],
        ),
        _ => (
            [0.78, 0.65, 0.43],
            &[&[
                (3., 6.),
                (8., 6.),
                (10., 8.),
                (18., 8.),
                (16., 16.),
                (3., 16.),
                (3., 6.),
            ]],
        ),
    };
    rounded_rect(
        x,
        y,
        28.,
        28.,
        7.,
        [tone[0] * 0.25, tone[1] * 0.25, tone[2] * 0.25],
    );
    unsafe {
        glColor3f(tone[0], tone[1], tone[2]);
        glBegin(QUADS);
        for path in paths {
            for pair in path.windows(2) {
                let ((ax, ay), (bx, by)) = (pair[0], pair[1]);
                let length = ((bx - ax).powi(2) + (by - ay).powi(2)).sqrt();
                let (dx, dy) = (-(by - ay) * 0.65 / length, (bx - ax) * 0.65 / length);
                for (px, py) in [
                    (ax + dx, ay + dy),
                    (bx + dx, by + dy),
                    (bx - dx, by - dy),
                    (ax - dx, ay - dy),
                ] {
                    glVertex3f(x + 4. + px, y + 4. + py, 0.);
                }
            }
        }
        glEnd();
    }
}

fn draw_browser(e: &Editor, w: i32, h: i32, base: u32) {
    use crate::browser::{self, Item, Layout};
    let Some(layout) = Layout::new(w, h, e.dock) else {
        return;
    };
    let width = layout.width as f32;
    let top = layout.top as f32;
    rgb_rect(
        0.,
        top,
        width,
        (h - BOTTOM - layout.top) as f32,
        [0.065, 0.071, 0.079],
    );
    rgb_rect(0., top, width, 1., [0.21, 0.23, 0.25]);
    let catalog_error = e.paged_catalog.as_ref().and_then(|p| p.error());
    section_label(
        14.,
        top + 5.,
        if catalog_error.is_some() {
            "Catalog error"
        } else {
            "Content"
        },
    );
    let import = layout.import_rect();
    rounded_rect(
        import.x as f32,
        import.y as f32,
        import.width as f32,
        import.height as f32,
        5.,
        [0.14, 0.15, 0.16],
    );
    label(
        base,
        (import.x + 10) as f32,
        (import.y + 2) as f32,
        "Import",
        0.86,
    );
    let r = layout.search_rect();
    rounded_rect(
        r.x as f32,
        r.y as f32,
        r.width as f32,
        r.height as f32,
        5.,
        [0.12, 0.13, 0.15],
    );
    let edit = e.edit.as_ref().filter(|v| v.field == Field::BrowserSearch);
    let query = edit.map_or(e.browser.query.as_str(), |v| v.text.as_str());
    label(
        base,
        (r.x + 9) as f32,
        (r.y + 2) as f32,
        if query.is_empty() {
            "Search content"
        } else {
            query
        },
        if query.is_empty() { 0.57 } else { 0.94 },
    );
    let start = e.browser.scroll * layout.columns;
    let (items, total) = browser::page(e, start, layout.visible());
    for (n, (item, name, kind)) in items.iter().enumerate() {
        let r = layout.cell(n);
        let selected = match item {
            Item::Paged(index) => {
                e.paged_catalog
                    .as_ref()
                    .is_some_and(|p| p.selected.get() == Some(*index))
                    && (e.details.project_mode || e.content_focus.is_some())
            }
            Item::Media(i) => e.content_focus == Some(*i),
            Item::Mesh(id) => e.details.asset_mode && e.details.asset == Some(*id),
            Item::Project(i) => {
                e.details.project_mode
                    && e.project_catalog
                        .as_ref()
                        .and_then(|c| c.assets.get(*i))
                        .is_some_and(|a| {
                            e.project_registry.focused()
                                == Some(
                                    a.relative_path
                                        .to_string_lossy()
                                        .replace('\\', "/")
                                        .as_str(),
                                )
                        })
            }
        };
        rounded_rect(
            r.x as f32,
            r.y as f32,
            r.width as f32,
            r.height as f32,
            5.,
            if selected {
                [0.16, 0.21, 0.24]
            } else {
                [0.115, 0.125, 0.14]
            },
        );
        let max = ((r.width - 20) / 7).max(1) as usize;
        let name: String = name.chars().take(max).collect();
        label(base, r.x as f32 + 9., r.y as f32 + 1., &name, 0.94);
        label(base, r.x as f32 + 9., r.y as f32 + 19., kind, 0.59);
    }
    if total == 0 {
        label(
            base,
            16.,
            top + layout.header as f32 + 5.,
            if e.paged_catalog.as_ref().is_some_and(|p| p.searching()) {
                "Searching catalog"
            } else if e.paged_catalog.as_ref().and_then(|p| p.error()).is_some() {
                "Catalog search failed. Reopen the catalog."
            } else if query.is_empty() {
                "No project content yet. Import a mesh to begin."
            } else {
                "No matching content"
            },
            0.62,
        );
    }
}

#[cfg(test)]
mod transparency_tests {
    use super::*;

    #[test]
    fn water_defaults_to_translucent_and_respects_overrides() {
        let material = gana_core::water_mesh().unwrap().materials()[0];
        assert_eq!(water_render_material(None, material).base_color[3], 0.65);
        assert_eq!(water_render_material(Some(material), material), material);
        let object = gana_core::SceneObject {
            id: 1,
            parent: None,
            mesh: Some(gana_core::water_mesh_id()),
            material: None,
            name: "Water".into(),
            transform: Default::default(),
        };
        assert!(transparent_object(&object, None));
        let opaque = gana_core::SceneObject {
            material: Some(material),
            ..object
        };
        assert!(!transparent_object(&opaque, None));
    }

    #[test]
    fn object_alpha_overrides_mesh_materials() {
        let mesh = gana_core::Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap()
        .with_materials(
            vec![Material {
                base_color: [1., 1., 1., 0.5],
                ..Default::default()
            }],
            vec![0],
        )
        .unwrap();
        let asset = gana_core::MeshAsset::new("Glass".into(), mesh).unwrap();
        let mut object = gana_core::SceneObject {
            id: 1,
            parent: None,
            mesh: Some(asset.id),
            material: None,
            name: "Glass".into(),
            transform: Default::default(),
        };
        assert!(transparent_object(&object, Some(&asset)));
        object.material = Some(Material::default());
        assert!(!transparent_object(&object, Some(&asset)));
        object.material = Some(Material {
            base_color: [1., 1., 1., 0.],
            ..Default::default()
        });
        assert!(transparent_object(&object, None));
    }
}
