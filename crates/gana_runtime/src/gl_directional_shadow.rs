//! Context-owned directional shadow map and stable camera-local light projection.
use crate::GlTextureApi;
use std::{ffi::c_void, marker::PhantomData, rc::Rc};

const FRAMEBUFFER: u32 = 0x8d40;
const TEXTURE_2D: u32 = 0x0de1;
pub const SHADOW_TEXTURE_UNIT: u32 = 9;
pub const DIRECTIONAL_SHADOW_SPLITS: [f32; 3] = [12., 45., 180.];

#[derive(Clone, Copy)]
pub struct GlShadowApi {
    pub gen_framebuffers: unsafe extern "system" fn(i32, *mut u32),
    pub delete_framebuffers: unsafe extern "system" fn(i32, *const u32),
    pub bind_framebuffer: unsafe extern "system" fn(u32, u32),
    pub framebuffer_texture_2d: unsafe extern "system" fn(u32, u32, u32, u32, i32),
    pub check_framebuffer_status: unsafe extern "system" fn(u32) -> u32,
    pub draw_buffer: unsafe extern "system" fn(u32),
    pub read_buffer: unsafe extern "system" fn(u32),
    pub get_integer: unsafe extern "system" fn(u32, *mut i32),
    pub get_boolean: unsafe extern "system" fn(u32, *mut u8),
    pub is_enabled: unsafe extern "system" fn(u32) -> u8,
    pub enable: unsafe extern "system" fn(u32),
    pub disable: unsafe extern "system" fn(u32),
    pub depth_mask: unsafe extern "system" fn(u8),
    pub viewport: unsafe extern "system" fn(i32, i32, i32, i32),
    pub scissor: unsafe extern "system" fn(i32, i32, i32, i32),
    pub clear: unsafe extern "system" fn(u32),
}

/// Column-major OpenGL clip transform, with a world-space light direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirectionalShadow {
    pub clip: [f32; 16],
    pub cascades: Option<DirectionalShadowCascades>,
}

/// Three orthographic projections stored in horizontal atlas tiles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirectionalShadowCascades {
    pub clips: [[f32; 16]; 3],
    pub splits: [f32; 3],
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

impl DirectionalShadow {
    /// Snap the light-space center to texels to reduce shimmer during camera motion.
    pub fn camera_local(
        center: [f32; 3],
        direction: [f32; 3],
        radius: f32,
        depth: f32,
        resolution: u32,
    ) -> Result<Self, String> {
        let axes = gana_core::directional_light_basis(direction)
            .ok_or("Invalid shadow light direction")?;
        Self::camera_local_axes(center, axes, radius, depth, resolution)
    }

    /// Use a persistent frame for an animated directional light.
    pub fn camera_local_with_frame(
        center: [f32; 3],
        direction: [f32; 3],
        radius: f32,
        depth: f32,
        resolution: u32,
        frame: &mut gana_core::DirectionalLightFrame,
    ) -> Result<Self, String> {
        let axes = frame
            .update(direction)
            .ok_or("Invalid shadow light direction")?;
        Self::camera_local_axes(center, axes, radius, depth, resolution)
    }

    fn camera_local_axes(
        center: [f32; 3],
        axes: [[f32; 3]; 3],
        radius: f32,
        depth: f32,
        resolution: u32,
    ) -> Result<Self, String> {
        if !center.iter().all(|v| v.is_finite())
            || !radius.is_finite()
            || !depth.is_finite()
            || radius <= 0.
            || depth <= 0.
            || resolution == 0
        {
            return Err("Invalid directional shadow bounds".into());
        }
        let scales = [radius, radius, depth];
        let texel = 2. * radius / resolution as f32;
        let rows: [[f32; 4]; 3] = std::array::from_fn(|i| {
            let mut offset = dot(axes[i], center);
            if i < 2 {
                offset = (offset / texel).round() * texel;
            }
            let a = axes[i].map(|v| v / scales[i]);
            [a[0], a[1], a[2], -offset / scales[i]]
        });
        let clip = std::array::from_fn(|i| {
            let (row, col) = (i % 4, i / 4);
            if row == 3 {
                if col == 3 {
                    1.
                } else {
                    0.
                }
            } else {
                rows[row][col]
            }
        });
        if !clip.iter().all(|v| v.is_finite()) {
            return Err("Shadow projection overflow".into());
        }
        Ok(Self {
            clip,
            cascades: None,
        })
    }

    /// Stable, camera-centered cascades with increasing world-space coverage.
    pub fn camera_cascaded(
        center: [f32; 3],
        direction: [f32; 3],
        resolution: u32,
    ) -> Result<Self, String> {
        Self::camera_cascaded_at([center; 3], direction, resolution)
    }

    /// Each cascade may have an independently snapped world-space center.
    pub fn camera_cascaded_at(
        centers: [[f32; 3]; 3],
        direction: [f32; 3],
        resolution: u32,
    ) -> Result<Self, String> {
        let axes = gana_core::directional_light_basis(direction)
            .ok_or("Invalid shadow light direction")?;
        Self::camera_cascaded_axes(centers, axes, resolution)
    }

    /// Keep all cascades in the same transported frame.
    pub fn camera_cascaded_at_with_frame(
        centers: [[f32; 3]; 3],
        direction: [f32; 3],
        resolution: u32,
        frame: &mut gana_core::DirectionalLightFrame,
    ) -> Result<Self, String> {
        let axes = frame
            .update(direction)
            .ok_or("Invalid shadow light direction")?;
        Self::camera_cascaded_axes(centers, axes, resolution)
    }

    fn camera_cascaded_axes(
        centers: [[f32; 3]; 3],
        axes: [[f32; 3]; 3],
        resolution: u32,
    ) -> Result<Self, String> {
        let splits = DIRECTIONAL_SHADOW_SPLITS;
        let mut clips = [[0.; 16]; 3];
        for (i, split) in splits.into_iter().enumerate() {
            clips[i] = Self::camera_local_axes(
                centers[i],
                axes,
                split * 1.2,
                (split * 2.).max(200.),
                resolution,
            )?
            .clip;
        }
        Ok(Self {
            clip: clips[0],
            cascades: Some(DirectionalShadowCascades { clips, splits }),
        })
    }
}

pub struct GlDirectionalShadow {
    api: GlShadowApi,
    textures: GlTextureApi,
    framebuffer: u32,
    texture: u32,
    resolution: u32,
    tiles: u32,
    _thread: PhantomData<Rc<()>>,
}

impl GlDirectionalShadow {
    /// # Safety
    /// The APIs must belong to the context current on this thread through destruction.
    pub unsafe fn new(
        api: GlShadowApi,
        textures: GlTextureApi,
        resolution: u32,
    ) -> Result<Self, String> {
        unsafe { Self::with_tiles(api, textures, resolution, 1) }
    }

    /// Allocate a horizontal atlas for the three camera cascades.
    ///
    /// # Safety
    /// The APIs must belong to the context current through destruction.
    pub unsafe fn new_cascaded(
        api: GlShadowApi,
        textures: GlTextureApi,
        resolution: u32,
    ) -> Result<Self, String> {
        unsafe { Self::with_tiles(api, textures, resolution, 3) }
    }

    unsafe fn with_tiles(
        api: GlShadowApi,
        textures: GlTextureApi,
        resolution: u32,
        tiles: u32,
    ) -> Result<Self, String> {
        if !matches!(resolution, 512 | 1024 | 2048) {
            return Err("Unsupported shadow resolution".into());
        }
        let mut old_fb = 0;
        let mut framebuffer = 0;
        let mut texture = 0;
        let status;
        unsafe {
            (api.get_integer)(0x8ca6, &mut old_fb);
            (api.gen_framebuffers)(1, &mut framebuffer);
            (textures.gen_textures)(1, &mut texture);
            if framebuffer == 0 || texture == 0 {
                if framebuffer != 0 {
                    (api.delete_framebuffers)(1, &framebuffer);
                }
                if texture != 0 {
                    (textures.delete_textures)(1, &texture);
                }
                return Err("Could not allocate directional shadow".into());
            }
            (textures.bind_texture)(TEXTURE_2D, texture);
            (textures.tex_image_2d)(
                TEXTURE_2D,
                0,
                0x81a6,
                (resolution * tiles) as i32,
                resolution as i32,
                0,
                0x1902,
                0x1405,
                std::ptr::null::<c_void>(),
            );
            for (name, value) in [
                (0x2801, 0x2600),
                (0x2800, 0x2600),
                (0x2802, 0x812f),
                (0x2803, 0x812f),
            ] {
                (textures.tex_parameter_i)(TEXTURE_2D, name, value);
            }
            (api.bind_framebuffer)(FRAMEBUFFER, framebuffer);
            (api.framebuffer_texture_2d)(FRAMEBUFFER, 0x8d00, TEXTURE_2D, texture, 0);
            (api.draw_buffer)(0);
            (api.read_buffer)(0);
            status = (api.check_framebuffer_status)(FRAMEBUFFER);
            (api.bind_framebuffer)(FRAMEBUFFER, old_fb as u32);
            (textures.bind_texture)(TEXTURE_2D, 0);
        }
        let error = unsafe { (textures.get_error)() };
        if status != 0x8cd5 || error != 0 {
            unsafe {
                (api.delete_framebuffers)(1, &framebuffer);
                (textures.delete_textures)(1, &texture);
            }
            return Err(format!(
                "Shadow framebuffer incomplete 0x{status:04x}, OpenGL error 0x{error:04x}"
            ));
        }
        Ok(Self {
            api,
            textures,
            framebuffer,
            texture,
            resolution,
            tiles,
            _thread: PhantomData,
        })
    }

    pub fn resolution(&self) -> u32 {
        self.resolution
    }

    pub fn payload_bytes(&self) -> usize {
        self.resolution as usize * self.resolution as usize * self.tiles as usize * 4
    }

    pub fn is_cascaded(&self) -> bool {
        self.tiles == 3
    }

    /// Restore framebuffer and viewport even when the depth submission fails.
    pub fn render<T>(&self, draw: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        if self.tiles != 1 {
            return Err("Use render_tiles for a shadow atlas".into());
        }
        let mut draw = Some(draw);
        let mut result = None;
        self.render_tiles(|_| {
            result = Some(draw
                .take()
                .ok_or("Single shadow draw used with an atlas")?(
            )?);
            Ok(())
        })?;
        result.ok_or_else(|| "Missing shadow draw".into())
    }

    /// Clear the atlas once, then draw each tile with its own viewport.
    pub fn render_tiles(
        &self,
        draw: impl FnMut(usize) -> Result<(), String>,
    ) -> Result<(), String> {
        self.render_selected_tiles(None, draw)
    }

    /// Clear and redraw only selected tiles, retaining the depth in all others.
    /// A failed draw leaves that tile undefined until it is rendered again.
    pub fn render_selected_tiles(
        &self,
        selected: Option<&[bool]>,
        mut draw: impl FnMut(usize) -> Result<(), String>,
    ) -> Result<(), String> {
        if selected.is_some_and(|s| s.len() != self.tiles as usize) {
            return Err("Shadow tile selection length does not match atlas".into());
        }
        let mut framebuffer = 0;
        let mut viewport = [0; 4];
        let mut scissor_box = [0; 4];
        let mut depth_mask = 0;
        let depth_enabled;
        let scissor_enabled;
        unsafe {
            (self.api.get_integer)(0x8ca6, &mut framebuffer);
            (self.api.get_integer)(0x0ba2, viewport.as_mut_ptr());
            (self.api.get_integer)(0x0c10, scissor_box.as_mut_ptr());
            (self.api.get_boolean)(0x0b72, &mut depth_mask);
            depth_enabled = (self.api.is_enabled)(0x0b71) != 0;
            scissor_enabled = (self.api.is_enabled)(0x0c11) != 0;
            if scissor_enabled {
                (self.api.disable)(0x0c11);
            }
            (self.api.enable)(0x0b71);
            (self.api.depth_mask)(1);
            (self.textures.active_texture)(0x84c0 + SHADOW_TEXTURE_UNIT);
            (self.textures.bind_texture)(TEXTURE_2D, 0);
            (self.textures.active_texture)(0x84c0);
            (self.api.bind_framebuffer)(FRAMEBUFFER, self.framebuffer);
            (self.api.viewport)(0, 0, self.resolution as i32, self.resolution as i32);
            if selected.is_none() {
                (self.api.clear)(0x0100);
            } else {
                (self.api.enable)(0x0c11);
            }
        }
        let result = (|| {
            for tile in 0..self.tiles {
                if selected.is_some_and(|s| !s[tile as usize]) {
                    continue;
                }
                unsafe {
                    if selected.is_some() {
                        (self.api.scissor)(
                            (tile * self.resolution) as i32,
                            0,
                            self.resolution as i32,
                            self.resolution as i32,
                        );
                        (self.api.clear)(0x0100);
                    }
                    (self.api.viewport)(
                        (tile * self.resolution) as i32,
                        0,
                        self.resolution as i32,
                        self.resolution as i32,
                    )
                };
                draw(tile as usize)?;
            }
            Ok(())
        })();
        unsafe {
            (self.api.bind_framebuffer)(FRAMEBUFFER, framebuffer as u32);
            (self.api.viewport)(viewport[0], viewport[1], viewport[2], viewport[3]);
            (self.api.depth_mask)(depth_mask);
            if !depth_enabled {
                (self.api.disable)(0x0b71);
            }
            (self.api.scissor)(
                scissor_box[0],
                scissor_box[1],
                scissor_box[2],
                scissor_box[3],
            );
            if scissor_enabled {
                (self.api.enable)(0x0c11);
            } else {
                (self.api.disable)(0x0c11);
            }
        }
        result
    }

    pub fn bind_sampling(&self) {
        unsafe {
            (self.textures.active_texture)(0x84c0 + SHADOW_TEXTURE_UNIT);
            (self.textures.bind_texture)(TEXTURE_2D, self.texture);
            (self.textures.active_texture)(0x84c0);
        }
    }
}

impl Drop for GlDirectionalShadow {
    fn drop(&mut self) {
        unsafe {
            (self.api.delete_framebuffers)(1, &self.framebuffer);
            (self.textures.delete_textures)(1, &self.texture);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animated_cascades_share_a_continuous_frame_at_the_pole() {
        let mut frame = gana_core::DirectionalLightFrame::default();
        let mut previous: Option<[f32; 16]> = None;
        for step in -100..=100 {
            let angle = step as f32 * 0.0001;
            let shadow = DirectionalShadow::camera_cascaded_at_with_frame(
                [[0.; 3]; 3],
                [angle.sin(), 0., angle.cos()],
                1024,
                &mut frame,
            )
            .unwrap();
            let clips = shadow.cascades.unwrap().clips;
            for clip in clips {
                let row = [clip[0], clip[4], clip[8]];
                let length = dot(row, row).sqrt();
                let reference = [clips[0][0], clips[0][4], clips[0][8]];
                let reference_length = dot(reference, reference).sqrt();
                assert!(dot(row, reference) / (length * reference_length) > 0.99999);
            }
            if let Some(prev) = previous {
                let a = [prev[0], prev[4], prev[8]];
                let b = [clips[0][0], clips[0][4], clips[0][8]];
                assert!(dot(a, b) / (dot(a, a) * dot(b, b)).sqrt() > 0.99999);
            }
            previous = Some(clips[0]);
        }
    }

    #[test]
    fn projection_is_stable_within_a_texel_and_faces_the_light() {
        let a = DirectionalShadow::camera_local([0.; 3], [0., 1., 0.], 64., 128., 1024).unwrap();
        let b =
            DirectionalShadow::camera_local([0.01, 0., 0.], [0., 1., 0.], 64., 128., 1024).unwrap();
        assert_eq!(a, b);
        assert!(a.clip[6] < 0.); // light-facing points have smaller clip depth
        assert!(DirectionalShadow::camera_local([0.; 3], [0.; 3], 1., 1., 1).is_err());
        assert!(DirectionalShadow::camera_local([f32::NAN; 3], [0., 1., 0.], 1., 1., 1).is_err());
    }

    #[test]
    fn cascades_cover_their_distance_and_keep_distinct_texel_scales() {
        let center = [2., 3., 4.];
        let shadow = DirectionalShadow::camera_cascaded(center, [0.2, 1., 0.3], 1024).unwrap();
        let cascades = shadow.cascades.unwrap();
        assert_eq!(shadow.clip, cascades.clips[0]);
        for (clip, split) in cascades.clips.into_iter().zip(cascades.splits) {
            for axis in 0..3 {
                for sign in [-1., 1.] {
                    let mut point = center;
                    point[axis] += split * sign;
                    for row in 0..3 {
                        let p = clip[12 + row]
                            + (0..3)
                                .map(|col| clip[col * 4 + row] * point[col])
                                .sum::<f32>();
                        assert!(p.abs() < 1.0, "split {split}, row {row}, coordinate {p}");
                    }
                }
            }
        }
        let x_scale =
            |clip: [f32; 16]| (clip[0].powi(2) + clip[4].powi(2) + clip[8].powi(2)).sqrt();
        assert!(x_scale(cascades.clips[0]) > x_scale(cascades.clips[2]));
        assert!(DirectionalShadow::camera_cascaded(center, [0.; 3], 1024).is_err());
    }
}
