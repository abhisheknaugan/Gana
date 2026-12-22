use crate::native::*;
use std::cell::Cell;

#[derive(Clone, Copy)]
pub struct Capture {
    pub texture: u32,
    pub depth: u32,
    /// Framebuffer viewport origin and dimensions.
    pub viewport: [f32; 4],
    pub distortion_pixels: f32,
    pub depth_debug: bool,
    pub reflection_strength: f32,
    pub reflection_steps: i32,
}

thread_local! {
    static TARGET: Cell<([u32; 2], i32, i32)> = const { Cell::new(([0; 2], 0, 0)) };
    static DISTORTION: Cell<f32> = const { Cell::new(8.) };
    static DEPTH_DEBUG: Cell<bool> = const { Cell::new(false) };
    static REFLECTION: Cell<f32> = const { Cell::new(1.) };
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
fn reflection_steps(post: gana_core::PostProcessing) -> i32 {
    if post.render_scale.is_finite() && post.render_scale <= 0.8 {
        8
    } else if post.antialiasing == gana_core::Antialiasing::FxaaLow {
        12
    } else {
        16
    }
}

pub fn capture(post: gana_core::PostProcessing) -> Option<Capture> {
    unsafe {
        let mut viewport = [0; 4];
        let mut units = 0;
        glGetIntegerv(0x0ba2, viewport.as_mut_ptr());
        glGetIntegerv(0x8872, &mut units);
        let [x, y, width, height] = viewport;
        if units < 10
            || x < 0
            || y < 0
            || width < 2
            || height < 2
            || i64::from(width) * i64::from(height) > 16_777_216
        {
            return None;
        }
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
            glBindTexture(0x0de1, 0);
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
                reflection_strength: REFLECTION.get(),
                reflection_steps: reflection_steps(post),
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
