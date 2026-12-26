//! Present the runtime UI in the Windows player.
use gana_core::{Scene, TextureUsage};
use gana_runtime::{GlTextureDevice, SurfaceTextureKey, UiContent, UiDraw};
use gana_win32::*;

fn focus_border(rect: gana_runtime::UiRect) {
    let t = 1f32.min(rect.width * 0.5).min(rect.height * 0.5);
    unsafe {
        glColor4f(1., 1., 1., 0.75);
        glBegin(7);
        for (x, y, w, h) in [
            (rect.x, rect.y, rect.width, t),
            (rect.x, rect.y + rect.height - t, rect.width, t),
            (rect.x, rect.y + t, t, rect.height - 2. * t),
            (rect.x + rect.width - t, rect.y + t, t, rect.height - 2. * t),
        ] {
            for (px, py) in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)] {
                glVertex3f(px, py, 0.);
            }
        }
        glEnd();
    }
}

pub unsafe fn draw(
    scene: &Scene,
    draws: &[UiDraw],
    textures: &mut GlTextureDevice,
    width: i32,
    height: i32,
) -> Result<(), String> {
    if draws.is_empty() {
        return Ok(());
    }
    unsafe {
        crate::gl::use_fixed_pipeline()?;
    }
    unsafe {
        glDisable(0x0b71);
        glDisable(0x0b50);
        glDisable(0x0b44);
        glViewport(0, 0, width, height);
        glMatrixMode(0x1701);
        glLoadIdentity();
        glOrtho(0., width as f64, height as f64, 0., -1., 1.);
        glMatrixMode(0x1700);
        glLoadIdentity();
        glEnable(0x0c11);
        glEnable(0x0be2);
        glBlendFunc(0x0302, 0x0303);
        glDisable(0x0de1);
    }
    let result = (|| {
        for item in draws {
            let clip = item.clip;
            let left = clip.x.floor().clamp(0., width as f32) as i32;
            let top = clip.y.floor().clamp(0., height as f32) as i32;
            let right = (clip.x + clip.width).ceil().clamp(0., width as f32) as i32;
            let bottom = (clip.y + clip.height).ceil().clamp(0., height as f32) as i32;
            if right <= left || bottom <= top {
                continue;
            }
            let rect = item.rect;
            unsafe {
                glScissor(left, height - bottom, right - left, bottom - top);
                glColor4f(item.color[0], item.color[1], item.color[2], item.color[3]);
            }
            match &item.content {
                UiContent::Panel | UiContent::Button(_) => {
                    unsafe {
                        glBegin(7);
                        for (x, y) in [
                            (rect.x, rect.y),
                            (rect.x + rect.width, rect.y),
                            (rect.x + rect.width, rect.y + rect.height),
                            (rect.x, rect.y + rect.height),
                        ] {
                            glVertex3f(x, y, 0.);
                        }
                        glEnd();
                    }
                    if let UiContent::Button(text) = &item.content {
                        if item.focused {
                            focus_border(rect);
                        }
                        if !ui_text::draw(text, rect.x + 8., rect.y, rect.height, [1.; 4]) {
                            return Err("Could not render player UI text".into());
                        }
                    }
                }
                UiContent::Label(text) => {
                    if !ui_text::draw(text, rect.x, rect.y, rect.height, item.color) {
                        return Err("Could not render player UI text".into());
                    }
                }
                UiContent::Image(id) => {
                    let image = scene
                        .assets
                        .iter()
                        .flat_map(|a| a.mesh.textures())
                        .find(|t| t.content_id() == *id)
                        .ok_or("Missing player UI image")?;
                    let key = SurfaceTextureKey {
                        content: *id,
                        usage: TextureUsage::Color,
                    };
                    textures.ensure(key, image)?;
                    let name = textures.name(key).ok_or("Missing uploaded UI image")?;
                    unsafe {
                        glEnable(0x0de1);
                        glBindTexture(0x0de1, name);
                        glColor4f(1., 1., 1., item.color[3]);
                        glBegin(7);
                        for (u, v) in [(0., 0.), (1., 0.), (1., 1.), (0., 1.)] {
                            glTexCoord2f(u, v);
                            glVertex3f(rect.x + u * rect.width, rect.y + v * rect.height, 0.);
                        }
                        glEnd();
                        glDisable(0x0de1);
                    }
                }
            }
        }
        Ok(())
    })();
    unsafe {
        glDisable(0x0c11);
        glDisable(0x0be2);
        glDisable(0x0de1);
    }
    result
}

pub struct TextResources;
impl Drop for TextResources {
    fn drop(&mut self) {
        ui_text::clear();
    }
}
