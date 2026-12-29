use crate::native::*;
use gana_runtime::WaterReflectionSettings;
use std::cell::Cell;

#[derive(Clone, Copy)]
pub struct Capture {
    pub texture: u32,
    pub depth: u32,
    /// Framebuffer viewport origin and dimensions.
    pub viewport: [f32; 4],
    pub distortion_pixels: f32,
    pub depth_debug: bool,
    pub reflection: WaterReflectionSettings,
}

thread_local! {
    static TARGET: Cell<([u32; 2], i32, i32)> = const { Cell::new(([0; 2], 0, 0)) };
    static DISTORTION: Cell<f32> = const { Cell::new(8.) };
    static DEPTH_DEBUG: Cell<bool> = const { Cell::new(false) };
    static REFLECTION: Cell<f32> = const { Cell::new(0.8) };
}

pub fn set_reflection_strength(strength: f32) {
    if strength.is_finite() {
        REFLECTION.set(strength.clamp(0., 1.));
    }
}

pub fn set_depth_debug(enabled: bool) {
    DEPTH_DEBUG.set(enabled);
}

pub fn set_distortion_pixels(pixels: f32) {
    if pixels.is_finite() {
        DISTORTION.set(pixels.clamp(0., 128.));
    }
}

/// Copy the opaque viewport before drawing transparent water.
fn reflection_steps(post: gana_core::PostProcessing) -> u8 {
    if post.render_scale.is_finite() && post.render_scale <= 0.8 {
        8
    } else if post.antialiasing == gana_core::Antialiasing::FxaaLow {
        12
    } else {
        16
    }
}

fn capture_fits(width: i32, height: i32, max_texture_size: i32, texture_units: i32) -> bool {
    width >= 2
        && height >= 2
        && width <= max_texture_size
        && height <= max_texture_size
        && texture_units >= 10
}

pub fn capture(post: gana_core::PostProcessing) -> Option<Capture> {
    unsafe {
        let mut viewport = [0; 4];
        let mut units = 0;
        let mut max_texture_size = 0;
        let mut previous_binding = 0;
        glGetIntegerv(0x0ba2, viewport.as_mut_ptr());
        glGetIntegerv(0x8872, &mut units);
        glGetIntegerv(0x0d33, &mut max_texture_size);
        glGetIntegerv(0x8069, &mut previous_binding);
        let [x, y, width, height] = viewport;
        if x < 0 || y < 0 || !capture_fits(width, height, max_texture_size, units) {
            return None;
        }
        let defaults = WaterReflectionSettings::default();
        let reflection = WaterReflectionSettings::new(
            REFLECTION.get(),
            defaults.distance(),
            defaults.thickness(),
            reflection_steps(post),
        )
        .ok()?;
        TARGET.with(|target| {
            let (mut textures, old_width, old_height) = target.get();
            if textures == [0; 2] {
                glGenTextures(2, textures.as_mut_ptr());
            }
            if textures.contains(&0) {
                glDeleteTextures(2, textures.as_ptr());
                return None;
            }
            glBindTexture(0x0de1, textures[0]);
            if (width, height) != (old_width, old_height) {
                glTexParameteri(0x0de1, 0x2801, 0x2601);
                glTexParameteri(0x0de1, 0x2800, 0x2601);
                glTexParameteri(0x0de1, 0x2802, 0x812f);
                glTexParameteri(0x0de1, 0x2803, 0x812f);
                glTexImage2D(
                    0x0de1,
                    0,
                    0x881a,
                    width,
                    height,
                    0,
                    0x1908,
                    0x1406,
                    std::ptr::null(),
                );
            }
            glCopyTexSubImage2D(0x0de1, 0, 0, 0, x, y, width, height);
            glBindTexture(0x0de1, textures[1]);
            if (width, height) != (old_width, old_height) {
                glTexParameteri(0x0de1, 0x2801, 0x2600);
                glTexParameteri(0x0de1, 0x2800, 0x2600);
                glTexParameteri(0x0de1, 0x2802, 0x812f);
                glTexParameteri(0x0de1, 0x2803, 0x812f);
                glTexImage2D(
                    0x0de1,
                    0,
                    0x81a6,
                    width,
                    height,
                    0,
                    0x1902,
                    0x1405,
                    std::ptr::null(),
                );
            }
            glCopyTexSubImage2D(0x0de1, 0, 0, 0, x, y, width, height);
            let ok = glGetError() == 0;
            glBindTexture(0x0de1, previous_binding as u32);
            if !ok {
                glDeleteTextures(2, textures.as_ptr());
                target.set(([0; 2], 0, 0));
                return None;
            }
            target.set((textures, width, height));
            Some(Capture {
                texture: textures[0],
                depth: textures[1],
                viewport: viewport.map(|v| v as f32),
                distortion_pixels: DISTORTION.get(),
                depth_debug: DEPTH_DEBUG.get(),
                reflection,
            })
        })
    }
}

pub fn clear() {
    TARGET.with(|target| {
        let (textures, _, _) = target.replace(([0; 2], 0, 0));
        if textures != [0; 2] {
            unsafe { glDeleteTextures(2, textures.as_ptr()) };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{PostProcessing, RenderQuality};

    #[test]
    fn capture_size_follows_device_dimensions() {
        assert!(capture_fits(8192, 8192, 8192, 16));
        assert!(!capture_fits(8193, 2, 8192, 16));
        assert!(!capture_fits(2, 2, 8192, 9));
        assert!(!capture_fits(0, 2, 8192, 16));
    }

    #[test]
    fn reflection_budget_follows_viewport_quality() {
        let post = PostProcessing::default();
        assert_eq!(reflection_steps(post), 16);
        assert_eq!(
            reflection_steps(post.with_quality(RenderQuality::Performance)),
            8
        );
        assert_eq!(
            reflection_steps(post.with_quality(RenderQuality::Balanced)),
            12
        );
        assert_eq!(
            reflection_steps(post.with_quality(RenderQuality::Quality)),
            16
        );
        assert_eq!(
            reflection_steps(PostProcessing {
                render_scale: f32::NAN,
                ..post
            }),
            16
        );
    }
}
