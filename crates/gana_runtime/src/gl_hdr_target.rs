//! Context-owned floating-point render target for runtime compositing.
use std::{ffi::c_void, marker::PhantomData, rc::Rc};

const FRAMEBUFFER: u32 = 0x8d40;
const RENDERBUFFER: u32 = 0x8d41;
const TEXTURE_2D: u32 = 0x0de1;
const COLOR_ATTACHMENT: u32 = 0x8ce0;
const DEPTH_ATTACHMENT: u32 = 0x8d00;
const COMPLETE: u32 = 0x8cd5;

#[derive(Clone, Copy)]
pub struct GlHdrTargetApi {
    pub gen_framebuffers: unsafe extern "system" fn(i32, *mut u32),
    pub delete_framebuffers: unsafe extern "system" fn(i32, *const u32),
    pub bind_framebuffer: unsafe extern "system" fn(u32, u32),
    pub framebuffer_texture_2d: unsafe extern "system" fn(u32, u32, u32, u32, i32),
    pub check_framebuffer_status: unsafe extern "system" fn(u32) -> u32,
    pub gen_renderbuffers: unsafe extern "system" fn(i32, *mut u32),
    pub delete_renderbuffers: unsafe extern "system" fn(i32, *const u32),
    pub bind_renderbuffer: unsafe extern "system" fn(u32, u32),
    pub renderbuffer_storage: unsafe extern "system" fn(u32, u32, i32, i32),
    pub framebuffer_renderbuffer: unsafe extern "system" fn(u32, u32, u32, u32),
    pub gen_textures: unsafe extern "system" fn(i32, *mut u32),
    pub delete_textures: unsafe extern "system" fn(i32, *const u32),
    pub bind_texture: unsafe extern "system" fn(u32, u32),
    pub tex_image_2d:
        unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void),
    pub tex_parameter_i: unsafe extern "system" fn(u32, u32, i32),
    pub viewport: unsafe extern "system" fn(i32, i32, i32, i32),
    pub get_error: unsafe extern "system" fn() -> u32,
}

#[derive(Clone, Copy, Default)]
struct Names {
    framebuffer: u32,
    color: u32,
    depth: u32,
}

/// RGBA16F color and 24-bit depth. Payload accounting excludes driver overhead.
pub struct GlHdrTarget {
    api: GlHdrTargetApi,
    names: Names,
    size: [u32; 2],
    budget: usize,
    with_depth: bool,
    _thread: PhantomData<Rc<()>>,
}

impl GlHdrTarget {
    /// # Safety
    /// The API's context must stay current on this thread during use and drop.
    pub unsafe fn new(api: GlHdrTargetApi, budget: usize) -> Self {
        Self {
            api,
            names: Names::default(),
            size: [0; 2],
            budget,
            with_depth: true,
            _thread: PhantomData,
        }
    }

    pub(crate) unsafe fn color_only(api: GlHdrTargetApi, budget: usize) -> Self {
        Self {
            with_depth: false,
            ..unsafe { Self::new(api, budget) }
        }
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }
    pub fn color_texture(&self) -> Option<u32> {
        (self.names.color != 0).then_some(self.names.color)
    }
    pub fn bytes(&self) -> usize {
        self.size[0] as usize * self.size[1] as usize * if self.with_depth { 12 } else { 8 }
    }

    pub(crate) fn allocate_color_mips(&self, max_level: u32) -> Result<(), String> {
        if self.with_depth
            || max_level >= 32
            || (self.size[0] >> max_level) == 0
            || (self.size[1] >> max_level) == 0
        {
            return Err("Invalid color mip target".into());
        }
        let color = self.color_texture().ok_or("HDR target is not allocated")?;
        unsafe {
            (self.api.bind_texture)(TEXTURE_2D, color);
            for level in 1..=max_level {
                (self.api.tex_image_2d)(
                    TEXTURE_2D,
                    level as i32,
                    0x881a,
                    (self.size[0] >> level) as i32,
                    (self.size[1] >> level) as i32,
                    0,
                    0x1908,
                    0x1406,
                    std::ptr::null(),
                );
            }
            (self.api.tex_parameter_i)(TEXTURE_2D, 0x813d, max_level as i32);
            (self.api.tex_parameter_i)(TEXTURE_2D, 0x2801, 0x2703);
            (self.api.bind_texture)(TEXTURE_2D, 0);
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("Color mip allocation error 0x{error:04x}"));
        }
        Ok(())
    }

    pub(crate) fn begin_color_level(&self, level: u32) -> Result<(), String> {
        if self.with_depth
            || level >= 32
            || (self.size[0] >> level) == 0
            || (self.size[1] >> level) == 0
        {
            return Err("Invalid color mip level".into());
        }
        unsafe {
            (self.api.bind_framebuffer)(FRAMEBUFFER, self.names.framebuffer);
            (self.api.framebuffer_texture_2d)(
                FRAMEBUFFER,
                COLOR_ATTACHMENT,
                TEXTURE_2D,
                self.names.color,
                level as i32,
            );
            let status = (self.api.check_framebuffer_status)(FRAMEBUFFER);
            if status != COMPLETE {
                return Err(format!("Color mip framebuffer incomplete 0x{status:04x}"));
            }
            (self.api.viewport)(
                0,
                0,
                (self.size[0] >> level) as i32,
                (self.size[1] >> level) as i32,
            );
        }
        Ok(())
    }

    fn delete(&self, names: Names) {
        unsafe {
            if names.framebuffer != 0 {
                (self.api.delete_framebuffers)(1, &names.framebuffer);
            }
            if names.color != 0 {
                (self.api.delete_textures)(1, &names.color);
            }
            if names.depth != 0 {
                (self.api.delete_renderbuffers)(1, &names.depth);
            }
        }
    }

    /// Allocate a replacement before discarding the old target. Leaves
    /// framebuffer, texture and renderbuffer bindings at zero.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        if width == 0 || height == 0 || width > 16384 || height > 16384 {
            return Err("Invalid HDR target size".into());
        }
        let bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(if self.with_depth { 12 } else { 8 }))
            .filter(|n| *n <= self.budget)
            .ok_or("HDR target budget exceeded")?;
        if bytes == self.bytes() && self.size == [width, height] {
            return Ok(());
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        let mut names = Names::default();
        let status;
        unsafe {
            (self.api.gen_framebuffers)(1, &mut names.framebuffer);
            (self.api.gen_textures)(1, &mut names.color);
            if self.with_depth {
                (self.api.gen_renderbuffers)(1, &mut names.depth);
            }
            if names.framebuffer == 0 || names.color == 0 || (self.with_depth && names.depth == 0) {
                self.delete(names);
                return Err("OpenGL failed to create HDR target".into());
            }
            (self.api.bind_texture)(TEXTURE_2D, names.color);
            (self.api.tex_image_2d)(
                TEXTURE_2D,
                0,
                0x881a,
                width as i32,
                height as i32,
                0,
                0x1908,
                0x1406,
                std::ptr::null(),
            );
            (self.api.tex_parameter_i)(TEXTURE_2D, 0x2801, 0x2601);
            (self.api.tex_parameter_i)(TEXTURE_2D, 0x2800, 0x2601);
            (self.api.tex_parameter_i)(TEXTURE_2D, 0x2802, 0x812f);
            (self.api.tex_parameter_i)(TEXTURE_2D, 0x2803, 0x812f);
            if self.with_depth {
                (self.api.bind_renderbuffer)(RENDERBUFFER, names.depth);
                (self.api.renderbuffer_storage)(RENDERBUFFER, 0x81a6, width as i32, height as i32);
            }
            (self.api.bind_framebuffer)(FRAMEBUFFER, names.framebuffer);
            (self.api.framebuffer_texture_2d)(
                FRAMEBUFFER,
                COLOR_ATTACHMENT,
                TEXTURE_2D,
                names.color,
                0,
            );
            if self.with_depth {
                (self.api.framebuffer_renderbuffer)(
                    FRAMEBUFFER,
                    DEPTH_ATTACHMENT,
                    RENDERBUFFER,
                    names.depth,
                );
            }
            status = (self.api.check_framebuffer_status)(FRAMEBUFFER);
            (self.api.bind_framebuffer)(FRAMEBUFFER, 0);
            (self.api.bind_renderbuffer)(RENDERBUFFER, 0);
            (self.api.bind_texture)(TEXTURE_2D, 0);
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 || status != COMPLETE {
            self.delete(names);
            return Err(format!(
                "HDR framebuffer incomplete 0x{status:04x}, OpenGL error 0x{error:04x}"
            ));
        }
        self.delete(self.names);
        self.names = names;
        self.size = [width, height];
        Ok(())
    }

    pub fn begin(&self) -> Result<(), String> {
        if self.names.framebuffer == 0 {
            return Err("HDR target is not allocated".into());
        }
        unsafe {
            (self.api.bind_framebuffer)(FRAMEBUFFER, self.names.framebuffer);
            (self.api.viewport)(0, 0, self.size[0] as i32, self.size[1] as i32);
        }
        let error = unsafe { (self.api.get_error)() };
        if error == 0 {
            Ok(())
        } else {
            Err(format!("HDR target binding error 0x{error:04x}"))
        }
    }

    /// Bind a bounded viewport within this target. Clearing still affects the
    /// entire attachment unless the caller also enables scissoring.
    pub(crate) fn begin_region(&self, origin: [u32; 2], size: [u32; 2]) -> Result<(), String> {
        if size.contains(&0)
            || (0..2).any(|i| {
                origin[i]
                    .checked_add(size[i])
                    .is_none_or(|n| n > self.size[i])
            })
        {
            return Err("Invalid HDR target region".into());
        }
        self.begin()?;
        unsafe {
            (self.api.viewport)(
                origin[0] as i32,
                origin[1] as i32,
                size[0] as i32,
                size[1] as i32,
            );
        }
        let error = unsafe { (self.api.get_error)() };
        if error == 0 {
            Ok(())
        } else {
            Err(format!("HDR viewport error 0x{error:04x}"))
        }
    }

    /// Bind the default framebuffer and restore the output viewport.
    pub fn end(&self, output: [u32; 2]) -> Result<(), String> {
        if output.contains(&0) || output.iter().any(|v| *v > i32::MAX as u32) {
            return Err("Invalid output viewport".into());
        }
        unsafe {
            (self.api.bind_framebuffer)(FRAMEBUFFER, 0);
            (self.api.viewport)(0, 0, output[0] as i32, output[1] as i32);
        }
        let error = unsafe { (self.api.get_error)() };
        if error == 0 {
            Ok(())
        } else {
            Err(format!("HDR target release error 0x{error:04x}"))
        }
    }
}

impl Drop for GlHdrTarget {
    fn drop(&mut self) {
        self.delete(self.names);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    #[derive(Default)]
    struct Mock {
        next: u32,
        incomplete: bool,
        deleted: Vec<u32>,
    }
    thread_local! { static GL: RefCell<Mock> = RefCell::new(Mock::default()); }
    unsafe extern "system" fn gen(_: i32, out: *mut u32) {
        GL.with(|s| {
            let mut s = s.borrow_mut();
            s.next += 1;
            unsafe {
                *out = s.next;
            }
        });
    }
    unsafe extern "system" fn delete(_: i32, name: *const u32) {
        GL.with(|s| s.borrow_mut().deleted.push(unsafe { *name }));
    }
    unsafe extern "system" fn bind(_: u32, _: u32) {}
    unsafe extern "system" fn attach(_: u32, _: u32, _: u32, _: u32, _: i32) {}
    unsafe extern "system" fn attach_rb(_: u32, _: u32, _: u32, _: u32) {}
    unsafe extern "system" fn storage(_: u32, _: u32, _: i32, _: i32) {}
    unsafe extern "system" fn image(
        _: u32,
        _: i32,
        _: i32,
        _: i32,
        _: i32,
        _: i32,
        _: u32,
        _: u32,
        _: *const c_void,
    ) {
    }
    unsafe extern "system" fn param(_: u32, _: u32, _: i32) {}
    unsafe extern "system" fn viewport(_: i32, _: i32, _: i32, _: i32) {}
    unsafe extern "system" fn error() -> u32 {
        0
    }
    unsafe extern "system" fn status(_: u32) -> u32 {
        GL.with(|s| if s.borrow().incomplete { 0 } else { COMPLETE })
    }
    #[test]
    fn resize_keeps_old_target_when_allocation_fails() {
        GL.with(|s| *s.borrow_mut() = Mock::default());
        let api = GlHdrTargetApi {
            gen_framebuffers: gen,
            delete_framebuffers: delete,
            bind_framebuffer: bind,
            framebuffer_texture_2d: attach,
            check_framebuffer_status: status,
            gen_renderbuffers: gen,
            delete_renderbuffers: delete,
            bind_renderbuffer: bind,
            renderbuffer_storage: storage,
            framebuffer_renderbuffer: attach_rb,
            gen_textures: gen,
            delete_textures: delete,
            bind_texture: bind,
            tex_image_2d: image,
            tex_parameter_i: param,
            viewport,
            get_error: error,
        };
        let mut target = unsafe { GlHdrTarget::new(api, 4096) };
        assert!(target.begin().is_err());
        target.resize(8, 8).unwrap();
        let color = target.color_texture();
        assert_eq!(target.bytes(), 768);
        GL.with(|s| s.borrow_mut().incomplete = true);
        assert!(target.resize(12, 12).is_err());
        assert_eq!(target.size(), [8, 8]);
        assert_eq!(target.color_texture(), color);
        assert!(target.resize(100, 100).is_err());
        assert!(target.resize(0, 8).is_err());
        GL.with(|s| assert_eq!(s.borrow().deleted.len(), 3));
    }
}
