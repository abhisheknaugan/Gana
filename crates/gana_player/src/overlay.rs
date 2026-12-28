//! Present the runtime UI in the Windows player.
use gana_core::{Scene, TextureUsage};
use gana_runtime::{GlTextureDevice, SurfaceTextureKey, UiContent, UiDraw};
use gana_win32::*;
use std::collections::{HashMap, HashSet};

fn visible_clip(
    clip: gana_runtime::UiRect,
    width: i32,
    height: i32,
) -> Option<(i32, i32, i32, i32)> {
    let left = clip.x.floor().clamp(0., width as f32) as i32;
    let top = clip.y.floor().clamp(0., height as f32) as i32;
    let right = (clip.x + clip.width).ceil().clamp(0., width as f32) as i32;
    let bottom = (clip.y + clip.height).ceil().clamp(0., height as f32) as i32;
    (right > left && bottom > top).then_some((left, top, right, bottom))
}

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
    if width <= 0 || height <= 0 {
        return Err("Invalid player UI viewport".into());
    }
    let needed: HashSet<_> = draws
        .iter()
        .filter(|item| visible_clip(item.clip, width, height).is_some())
        .filter_map(|item| match item.content {
            UiContent::Image(id) => Some(id),
            _ => None,
        })
        .collect();
    let mut sources = HashMap::new();
    if !needed.is_empty() {
        for image in scene.assets.iter().flat_map(|asset| asset.mesh.textures()) {
            let id = image.content_id();
            if needed.contains(&id) && sources.insert(id, image).is_some_and(|old| old != image) {
                return Err("Player UI image content ID collision".into());
            }
        }
    }
    if needed.iter().any(|id| !sources.contains_key(id)) {
        return Err("Missing player UI image".into());
    }
    let key = |content| SurfaceTextureKey {
        content,
        usage: TextureUsage::Color,
    };
    let pins = if sources.is_empty() {
        None
    } else {
        Some(
            textures
                .prepare_scoped_textures(sources.iter().map(|(&id, &image)| (key(id), image)))?,
        )
    };
    let result = (|| {
        let names: HashMap<_, _> = needed
            .iter()
            .map(|&id| {
                Ok((
                    id,
                    textures.name(key(id)).ok_or("Missing uploaded UI image")?,
                ))
            })
            .collect::<Result<_, String>>()?;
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
                let Some((left, top, right, bottom)) = visible_clip(item.clip, width, height)
                else {
                    continue;
                };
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
                        let name = names[id];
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
    })();
    if let Some(pins) = pins {
        textures.release_texture_pins(pins);
    }
    result
}

pub struct TextResources;
impl Drop for TextResources {
    fn drop(&mut self) {
        ui_text::clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipped_images_do_not_request_offscreen_resources() {
        let clip = gana_runtime::UiRect {
            x: -4.,
            y: 8.,
            width: 10.,
            height: 8.,
        };
        assert_eq!(visible_clip(clip, 10, 12), Some((0, 8, 6, 12)));
        assert_eq!(
            visible_clip(gana_runtime::UiRect { x: 12., ..clip }, 10, 12),
            None
        );
    }
}
