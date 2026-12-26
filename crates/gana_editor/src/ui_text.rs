use crate::native::*;
use std::{cell::RefCell, collections::HashMap, ffi::c_void, sync::OnceLock};

const REGULAR: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
const MEDIUM: &[u8] = include_bytes!("../assets/fonts/Inter-Medium.ttf");
static FONT_INSTALLED: OnceLock<bool> = OnceLock::new();

pub fn install_font() -> bool {
    *FONT_INSTALLED.get_or_init(|| unsafe {
        [REGULAR, MEDIUM].into_iter().all(|data| {
            let mut count = 0;
            AddFontMemResourceEx(data.as_ptr().cast(), data.len() as u32, 0, &mut count) != 0
                && count > 0
        })
    })
}

const TEXTURE: u32 = 0x0de1;
const BUDGET: usize = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 512;

pub fn decode_char(pending: &mut Option<u16>, unit: u16) -> Option<char> {
    match unit {
        0xd800..=0xdbff => {
            *pending = Some(unit);
            None
        }
        0xdc00..=0xdfff => {
            let high = pending.take()?;
            char::decode_utf16([high, unit]).next()?.ok()
        }
        _ => {
            *pending = None;
            char::from_u32(u32::from(unit))
        }
    }
}

#[repr(C)]
struct BitmapHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bits: u16,
    compression: u32,
    image_size: u32,
    x_ppm: i32,
    y_ppm: i32,
    colors: u32,
    important: u32,
}

#[link(name = "gdi32")]
extern "system" {
    fn AddFontMemResourceEx(
        data: *const c_void,
        size: u32,
        reserved: Handle,
        count: *mut u32,
    ) -> Handle;
    fn CreateCompatibleDC(dc: Handle) -> Handle;
    fn DeleteDC(dc: Handle) -> i32;
    fn CreateDIBSection(
        dc: Handle,
        info: *const BitmapHeader,
        usage: u32,
        bits: *mut *mut c_void,
        section: Handle,
        offset: u32,
    ) -> Handle;
    fn SetTextColor(dc: Handle, color: u32) -> u32;
    fn SetBkMode(dc: Handle, mode: i32) -> i32;
    fn GdiFlush() -> i32;
}
#[link(name = "user32")]
extern "system" {
    fn DrawTextW(dc: Handle, text: *const u16, count: i32, rect: *mut Rect, format: u32) -> i32;
}

#[derive(Clone, Copy)]
struct Entry {
    texture: u32,
    width: i32,
    height: i32,
    used: u64,
}

#[derive(Default)]
struct Cache {
    entries: HashMap<(String, bool), Entry>,
    clock: u64,
    bytes: usize,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

// GDI lays out the UTF-16 string using the installed Windows font system.
fn rasterize(text: &str, medium: bool) -> Option<(i32, i32, Vec<u8>)> {
    if text.is_empty() || text.len() > 4096 {
        return None;
    }
    let text: Vec<u16> = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .encode_utf16()
        .collect();
    unsafe {
        let dc = CreateCompatibleDC(0);
        if dc == 0 {
            return None;
        }
        let face: Vec<u16> = (if install_font() { "Inter" } else { "Arial" })
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let font = CreateFontW(
            -26,
            0,
            0,
            0,
            if medium { 500 } else { 400 },
            0,
            0,
            0,
            1,
            0,
            0,
            4,
            0,
            face.as_ptr(),
        );
        if font == 0 {
            DeleteDC(dc);
            return None;
        }
        let old_font = SelectObject(dc, font);
        let mut bounds = Rect {
            left: 0,
            top: 0,
            right: 8192,
            bottom: 256,
        };
        const FORMAT: u32 = 0x20 | 0x800; // single line, literal ampersands
        let measured = DrawTextW(
            dc,
            text.as_ptr(),
            text.len() as i32,
            &mut bounds,
            FORMAT | 0x400,
        );
        let width = (bounds.right + 4).clamp(2, 8192);
        let height = (bounds.bottom + 4).clamp(2, 256);
        if measured == 0 {
            SelectObject(dc, old_font);
            DeleteObject(font);
            DeleteDC(dc);
            return None;
        }
        let header = BitmapHeader {
            size: std::mem::size_of::<BitmapHeader>() as u32,
            width,
            height: -height,
            planes: 1,
            bits: 32,
            compression: 0,
            image_size: 0,
            x_ppm: 0,
            y_ppm: 0,
            colors: 0,
            important: 0,
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &header, 0, &mut bits, 0, 0);
        if bitmap == 0 || bits.is_null() {
            if bitmap != 0 {
                DeleteObject(bitmap);
            }
            SelectObject(dc, old_font);
            DeleteObject(font);
            DeleteDC(dc);
            return None;
        }
        let old_bitmap = SelectObject(dc, bitmap);
        let len = width as usize * height as usize * 4;
        std::ptr::write_bytes(bits.cast::<u8>(), 0, len);
        SetTextColor(dc, 0x00ff_ffff);
        SetBkMode(dc, 1);
        let mut rect = Rect {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut rect, FORMAT);
        GdiFlush();
        let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), len);
        // Rasterize at twice the display size and average coverage into device pixels.
        // Grayscale coverage avoids subpixel color fringes on the OpenGL surface.
        let out_w = (width + 1) / 2;
        let out_h = (height + 1) / 2;
        let mut rgba = Vec::with_capacity((out_w * out_h * 4) as usize);
        for y in 0..out_h as usize {
            for x in 0..out_w as usize {
                let mut alpha = 0u32;
                for dy in 0..2 {
                    for dx in 0..2 {
                        let (sx, sy) = (x * 2 + dx, y * 2 + dy);
                        if sx < width as usize && sy < height as usize {
                            let i = (sy * width as usize + sx) * 4;
                            alpha += u32::from(pixels[i].max(pixels[i + 1]).max(pixels[i + 2]));
                        }
                    }
                }
                rgba.extend_from_slice(&[255, 255, 255, ((alpha + 2) / 4) as u8]);
            }
        }
        SelectObject(dc, old_bitmap);
        DeleteObject(bitmap);
        SelectObject(dc, old_font);
        DeleteObject(font);
        DeleteDC(dc);
        Some((out_w, out_h, rgba))
    }
}

fn entry(text: &str, medium: bool) -> Option<Entry> {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.clock = cache.clock.wrapping_add(1);
        let now = cache.clock;
        let key = (text.to_owned(), medium);
        if let Some(entry) = cache.entries.get_mut(&key) {
            entry.used = now;
            return Some(*entry);
        }
        let (width, height, pixels) = rasterize(text, medium)?;
        while cache.bytes + pixels.len() > BUDGET || cache.entries.len() >= MAX_ENTRIES {
            let key = cache.entries.iter().min_by_key(|(_, v)| v.used)?.0.clone();
            let old = cache.entries.remove(&key)?;
            cache.bytes -= old.width as usize * old.height as usize * 4;
            unsafe {
                glDeleteTextures(1, &old.texture);
            }
        }
        let mut texture = 0;
        unsafe {
            glGenTextures(1, &mut texture);
            if texture == 0 {
                return None;
            }
            glBindTexture(TEXTURE, texture);
            glTexParameteri(TEXTURE, 0x2801, 0x2600);
            glTexParameteri(TEXTURE, 0x2800, 0x2600);
            glTexParameteri(TEXTURE, 0x2802, 0x812f);
            glTexParameteri(TEXTURE, 0x2803, 0x812f);
            glTexImage2D(
                TEXTURE,
                0,
                0x1908,
                width,
                height,
                0,
                0x1908,
                0x1401,
                pixels.as_ptr().cast(),
            );
        }
        let value = Entry {
            texture,
            width,
            height,
            used: now,
        };
        cache.bytes += pixels.len();
        cache.entries.insert(key, value);
        Some(value)
    })
}

pub fn draw(text: &str, x: f32, y: f32, height: f32, color: [f32; 4]) -> bool {
    draw_weight(text, x, y, height, color, false)
}

pub fn draw_weight(text: &str, x: f32, y: f32, height: f32, color: [f32; 4], medium: bool) -> bool {
    if text.is_empty() {
        return true;
    }
    let Some(entry) = entry(text, medium) else {
        return false;
    };
    let w = entry.width as f32;
    let h = entry.height as f32;
    let x = x.round();
    let y = (y + (height - h) * 0.5).round();
    unsafe {
        glEnable(TEXTURE);
        glBindTexture(TEXTURE, entry.texture);
        glColor4f(color[0], color[1], color[2], color[3]);
        glBegin(7);
        for (u, v) in [(0., 0.), (1., 0.), (1., 1.), (0., 1.)] {
            glTexCoord2f(u, v);
            glVertex3f(x + u * w, y + v * h, 0.);
        }
        glEnd();
        glDisable(TEXTURE);
    }
    true
}

pub fn clear() {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        for entry in cache.entries.values() {
            unsafe {
                glDeleteTextures(1, &entry.texture);
            }
        }
        *cache = Cache::default();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_text_produces_distinct_raster_data() {
        let (w, h, pixels) = rasterize("ΩéЖ", false).expect("Windows font raster");
        let (_, _, fallback) = rasterize("???", false).expect("Windows font raster");
        assert!(w > 0 && h > 0);
        assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
        assert_ne!(pixels, fallback);
    }

    #[test]
    fn utf16_input_combines_surrogates_and_recovers() {
        let mut pending = None;
        assert_eq!(decode_char(&mut pending, 0xd83d), None);
        assert_eq!(decode_char(&mut pending, 0xde00), Some('😀'));
        assert_eq!(decode_char(&mut pending, 0xdc00), None);
        assert_eq!(decode_char(&mut pending, 0xd800), None);
        assert_eq!(decode_char(&mut pending, b'A' as u16), Some('A'));
    }
}
