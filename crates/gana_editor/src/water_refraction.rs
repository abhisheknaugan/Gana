use crate::native::*;
use std::cell::Cell;

#[derive(Clone, Copy)]
pub struct Capture {
    pub texture: u32,
    /// Framebuffer viewport origin and dimensions.
    pub viewport: [f32; 4],
    pub distortion_pixels: f32,
}

thread_local! {
    static TARGET: Cell<(u32, i32, i32)> = const { Cell::new((0, 0, 0)) };
    static DISTORTION: Cell<f32> = const { Cell::new(8.) };
}

pub fn set_distortion_pixels(pixels: f32) {
    if pixels.is_finite() {
        DISTORTION.set(pixels.clamp(0., 16.));
    }
}

/// Copy the opaque viewport before drawing transparent water.
pub fn capture() -> Option<Capture> {
    unsafe {
        let mut viewport = [0; 4];
        let mut units = 0;
        glGetIntegerv(0x0ba2, viewport.as_mut_ptr());
        glGetIntegerv(0x8872, &mut units);
        let [x, y, width, height] = viewport;
        if units < 9
            || x < 0
            || y < 0
            || width < 2
            || height < 2
            || i64::from(width) * i64::from(height) > 16_777_216
        {
            return None;
        }
        TARGET.with(|target| {
            let (mut texture, old_width, old_height) = target.get();
            if texture == 0 {
                glGenTextures(1, &mut texture);
            }
            if texture == 0 {
                return None;
            }
            glBindTexture(0x0de1, texture);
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
            let ok = glGetError() == 0;
            glBindTexture(0x0de1, 0);
            if !ok {
                glDeleteTextures(1, &texture);
                target.set((0, 0, 0));
                return None;
            }
            target.set((texture, width, height));
            Some(Capture {
                texture,
                viewport: viewport.map(|v| v as f32),
                distortion_pixels: DISTORTION.get(),
            })
        })
    }
}

pub fn clear() {
    TARGET.with(|target| {
        let (texture, _, _) = target.replace((0, 0, 0));
        if texture != 0 {
            unsafe { glDeleteTextures(1, &texture) };
        }
    });
}
