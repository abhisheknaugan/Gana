//! Hidden-window OpenGL buffer smoke test. Run with cargo run -p gana_runtime --example gl_instance_smoke.
#[cfg(windows)]
mod windows {
    use gana_runtime::{
        GlInstanceApi, GlInstanceDevice, InstanceBufferDevice, InstanceBufferKey, INSTANCE_FLOATS,
    };
    use std::ffi::c_void;
    type Handle = *mut c_void;

    #[repr(C)]
    struct PixelFormat {
        size: u16,
        version: u16,
        flags: u32,
        pixel_type: u8,
        color_bits: u8,
        red_bits: u8,
        red_shift: u8,
        green_bits: u8,
        green_shift: u8,
        blue_bits: u8,
        blue_shift: u8,
        alpha_bits: u8,
        alpha_shift: u8,
        accum_bits: u8,
        accum_red: u8,
        accum_green: u8,
        accum_blue: u8,
        accum_alpha: u8,
        depth_bits: u8,
        stencil_bits: u8,
        aux_buffers: u8,
        layer_type: u8,
        reserved: u8,
        layer_mask: u32,
        visible_mask: u32,
        damage_mask: u32,
    }
    #[link(name = "user32")]
    extern "system" {
        fn CreateWindowExW(
            ex: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Handle,
            menu: Handle,
            instance: Handle,
            param: Handle,
        ) -> Handle;
        fn DestroyWindow(window: Handle) -> i32;
        fn GetDC(window: Handle) -> Handle;
        fn ReleaseDC(window: Handle, dc: Handle) -> i32;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn ChoosePixelFormat(dc: Handle, format: *const PixelFormat) -> i32;
        fn SetPixelFormat(dc: Handle, index: i32, format: *const PixelFormat) -> i32;
    }
    #[link(name = "opengl32")]
    extern "system" {
        fn wglCreateContext(dc: Handle) -> Handle;
        fn wglMakeCurrent(dc: Handle, context: Handle) -> i32;
        fn wglDeleteContext(context: Handle) -> i32;
        fn wglGetProcAddress(name: *const u8) -> *const c_void;
        fn glGetError() -> u32;
    }
    struct Context {
        window: Handle,
        dc: Handle,
        context: Handle,
    }
    impl Drop for Context {
        fn drop(&mut self) {
            unsafe {
                if !self.context.is_null() {
                    wglMakeCurrent(std::ptr::null_mut(), std::ptr::null_mut());
                    wglDeleteContext(self.context);
                }
                if !self.dc.is_null() {
                    ReleaseDC(self.window, self.dc);
                }
                if !self.window.is_null() {
                    DestroyWindow(self.window);
                }
            }
        }
    }
    fn context() -> Result<Context, String> {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = "Gana GL smoke\0".encode_utf16().collect();
        let nil = std::ptr::null_mut();
        let window = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                0x80000000,
                0,
                0,
                16,
                16,
                nil,
                nil,
                nil,
                nil,
            )
        };
        if window.is_null() {
            return Err("CreateWindowExW failed".into());
        }
        let mut ctx = Context {
            window,
            dc: nil,
            context: nil,
        };
        ctx.dc = unsafe { GetDC(window) };
        if ctx.dc.is_null() {
            return Err("GetDC failed".into());
        }
        let mut format: PixelFormat = unsafe { std::mem::zeroed() };
        format.size = std::mem::size_of::<PixelFormat>() as u16;
        format.version = 1;
        format.flags = 0x00000004 | 0x00000020;
        format.color_bits = 24;
        let index = unsafe { ChoosePixelFormat(ctx.dc, &format) };
        if index == 0 || unsafe { SetPixelFormat(ctx.dc, index, &format) } == 0 {
            return Err("Pixel format setup failed".into());
        }
        ctx.context = unsafe { wglCreateContext(ctx.dc) };
        if ctx.context.is_null() || unsafe { wglMakeCurrent(ctx.dc, ctx.context) } == 0 {
            return Err("OpenGL context setup failed".into());
        }
        Ok(ctx)
    }

    pub fn run() -> Result<(), String> {
        let _context = context()?;
        macro_rules! proc {
            ($name:literal, $ty:ty) => {{
                let p = unsafe { wglGetProcAddress(concat!($name, "\0").as_ptr()) };
                if p.is_null() || p as usize <= 3 || p as usize == usize::MAX {
                    return Err(format!("Missing OpenGL entry point {}", $name));
                }
                unsafe { std::mem::transmute::<*const c_void, $ty>(p) }
            }};
        }
        let api = GlInstanceApi {
            gen_buffers: proc!("glGenBuffers", unsafe extern "system" fn(i32, *mut u32)),
            delete_buffers: proc!(
                "glDeleteBuffers",
                unsafe extern "system" fn(i32, *const u32)
            ),
            bind_buffer: proc!("glBindBuffer", unsafe extern "system" fn(u32, u32)),
            buffer_data: proc!(
                "glBufferData",
                unsafe extern "system" fn(u32, isize, *const c_void, u32)
            ),
            buffer_sub_data: proc!(
                "glBufferSubData",
                unsafe extern "system" fn(u32, isize, isize, *const c_void)
            ),
            copy_buffer_sub_data: proc!(
                "glCopyBufferSubData",
                unsafe extern "system" fn(u32, u32, isize, isize, isize)
            ),
            get_error: glGetError,
        };
        let mut device = unsafe { GlInstanceDevice::new(api, 4096) };
        let key = InstanceBufferKey {
            mesh: 1,
            material: None,
            mirrored: false,
            chunk: 0,
        };
        device.resize(key, 2)?;
        device.write(key, 1, &[1.; INSTANCE_FLOATS])?;
        device.resize(key, 3)?;
        if device.buffer(key).is_none() {
            return Err("Missing OpenGL buffer".into());
        }
        let readback = proc!(
            "glGetBufferSubData",
            unsafe extern "system" fn(u32, isize, isize, *mut c_void)
        );
        let mut values = [0f32; INSTANCE_FLOATS];
        unsafe {
            (api.bind_buffer)(0x8f36, device.buffer(key).unwrap());
            readback(
                0x8f36,
                std::mem::size_of_val(&values) as isize,
                std::mem::size_of_val(&values) as isize,
                values.as_mut_ptr().cast(),
            );
            (api.bind_buffer)(0x8f36, 0);
            if glGetError() != 0 {
                return Err("OpenGL readback failed".into());
            }
        }
        if values != [1.; INSTANCE_FLOATS] {
            return Err("OpenGL resize lost buffer contents".into());
        }
        device.remove(key)?;
        if device.bytes() != 0 {
            return Err("OpenGL buffer was not released".into());
        }
        Ok(())
    }
}

fn main() {
    #[cfg(windows)]
    match windows::run() {
        Ok(()) => println!("OpenGL instance buffer smoke passed"),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
    #[cfg(not(windows))]
    {
        eprintln!("This smoke test requires Windows WGL");
        std::process::exit(1);
    }
}
