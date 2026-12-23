//! Hidden-window OpenGL instanced drawing and pixel readback smoke test.
#[cfg(windows)]
mod windows {
    use gana_core::{Affine, Mesh, Transform};
    use gana_runtime::{
        pack_instance_updates, submit_instance_updates, GlDrawApi, GlInstanceApi, GlInstanceDevice,
        GlInstancedDraw, GlMeshDevice, InstanceBufferDevice, InstanceBufferKey,
        InstanceUploadTracker, MeshDrawData, RenderBatch, RenderInstance,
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
        fn glViewport(x: i32, y: i32, w: i32, h: i32);
        fn glClearColor(r: f32, g: f32, b: f32, a: f32);
        fn glClear(mask: u32);
        fn glReadPixels(x: i32, y: i32, w: i32, h: i32, format: u32, ty: u32, data: *mut c_void);
        fn glFrontFace(mode: u32);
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

        let draw_api = GlDrawApi {
            gen_vertex_arrays: proc!(
                "glGenVertexArrays",
                unsafe extern "system" fn(i32, *mut u32)
            ),
            delete_vertex_arrays: proc!(
                "glDeleteVertexArrays",
                unsafe extern "system" fn(i32, *const u32)
            ),
            bind_vertex_array: proc!("glBindVertexArray", unsafe extern "system" fn(u32)),
            bind_buffer: api.bind_buffer,
            vertex_attrib_pointer: proc!(
                "glVertexAttribPointer",
                unsafe extern "system" fn(u32, i32, u32, u8, i32, *const c_void)
            ),
            enable_vertex_attrib_array: proc!(
                "glEnableVertexAttribArray",
                unsafe extern "system" fn(u32)
            ),
            vertex_attrib_divisor: proc!(
                "glVertexAttribDivisor",
                unsafe extern "system" fn(u32, u32)
            ),
            draw_elements_instanced: proc!(
                "glDrawElementsInstanced",
                unsafe extern "system" fn(u32, i32, u32, *const c_void, i32)
            ),
            front_face: glFrontFace,
            get_error: glGetError,
        };
        let create_shader = proc!("glCreateShader", unsafe extern "system" fn(u32) -> u32);
        let shader_source = proc!(
            "glShaderSource",
            unsafe extern "system" fn(u32, i32, *const *const u8, *const i32)
        );
        let compile = proc!("glCompileShader", unsafe extern "system" fn(u32));
        let shader_status = proc!(
            "glGetShaderiv",
            unsafe extern "system" fn(u32, u32, *mut i32)
        );
        let delete_shader = proc!("glDeleteShader", unsafe extern "system" fn(u32));
        let create_program = proc!("glCreateProgram", unsafe extern "system" fn() -> u32);
        let attach = proc!("glAttachShader", unsafe extern "system" fn(u32, u32));
        let link = proc!("glLinkProgram", unsafe extern "system" fn(u32));
        let program_status = proc!(
            "glGetProgramiv",
            unsafe extern "system" fn(u32, u32, *mut i32)
        );
        let use_program = proc!("glUseProgram", unsafe extern "system" fn(u32));
        let delete_program = proc!("glDeleteProgram", unsafe extern "system" fn(u32));
        let sources: [(u32, &[u8]); 2] = [
            (0x8b31, b"#version 330\nlayout(location=0) in vec3 p; layout(location=3) in mat4 model; void main(){gl_Position=model*vec4(p,1);}"),
            (0x8b30, b"#version 330\nout vec4 color; void main(){color=vec4(1,0,0,1);}"),
        ];
        let program = unsafe { create_program() };
        for (kind, source) in sources {
            let shader = unsafe { create_shader(kind) };
            let ptr = source.as_ptr();
            let len = source.len() as i32;
            let mut ok = 0;
            unsafe {
                shader_source(shader, 1, &ptr, &len);
                compile(shader);
                shader_status(shader, 0x8b81, &mut ok);
            }
            if ok == 0 {
                return Err("Shader compilation failed".into());
            }
            unsafe {
                attach(program, shader);
                delete_shader(shader);
            }
        }
        let mut ok = 0;
        unsafe {
            link(program);
            program_status(program, 0x8b82, &mut ok);
        }
        if ok == 0 {
            return Err("Shader link failed".into());
        }
        let mesh = Mesh::new(
            vec![[-0.23, -0.4, 0.], [0.23, -0.4, 0.], [0., 0.4, 0.]],
            vec![[0, 1, 2]],
        )?;
        let data = MeshDrawData::from_mesh(&mesh)?;
        let mut meshes = unsafe { GlMeshDevice::new(api, 4096) };
        meshes.upload(1, &data)?;
        let mut instances = unsafe { GlInstanceDevice::new(api, 4096) };
        let key = InstanceBufferKey {
            mesh: 1,
            material: None,
            mirrored: false,
            chunk: 0,
        };
        let mut batches = vec![RenderBatch {
            mesh: 1,
            material: None,
            mirrored: false,
            instances: [-0.5, 0.5]
                .into_iter()
                .enumerate()
                .map(|(i, x)| RenderInstance {
                    object: i as u64,
                    world: Affine::from_transform(&Transform {
                        position: [x, 0., 0.],
                        ..Transform::default()
                    }),
                })
                .collect(),
        }];
        let mut tracker = InstanceUploadTracker::default();
        let updates = tracker.update(&batches);
        let packed = pack_instance_updates(&batches, &updates)?;
        submit_instance_updates(&mut instances, &packed)?;
        let mut draw = unsafe { GlInstancedDraw::new(draw_api)? };
        unsafe {
            glViewport(0, 0, 16, 16);
            glClearColor(0., 0., 0., 1.);
            glClear(0x4000);
            use_program(program);
        }
        let mut bindings = 0;
        let stats = draw.draw_batches(&meshes, &instances, &batches, |bound, _, _| {
            if bound != key {
                return Err("Unexpected draw key".into());
            }
            bindings += 1;
            Ok(())
        })?;
        if bindings != 1
            || stats.draw_calls != 1
            || stats.submitted_instances != 2
            || stats.triangles != 2
        {
            return Err(format!("Unexpected draw statistics: {stats:?}"));
        }
        for x in [4, 12] {
            let mut pixel = [0u8; 4];
            unsafe {
                glReadPixels(x, 7, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast());
            }
            if pixel[0] < 200 || pixel[1] > 20 || pixel[2] > 20 {
                return Err(format!("Expected red instance at {x}, got {pixel:?}"));
            }
        }
        let mut gap = [0u8; 4];
        unsafe {
            glReadPixels(8, 7, 1, 1, 0x1908, 0x1401, gap.as_mut_ptr().cast());
        }
        if gap[0] > 20 || unsafe { glGetError() } != 0 {
            return Err(format!("Unexpected center pixel or OpenGL error: {gap:?}"));
        }
        // Replace both resources while retaining the draw object and its VAO.
        instances.remove(key)?;
        let mut premature_bind = false;
        if draw
            .draw_batches(&meshes, &instances, &batches, |_, _, _| {
                premature_bind = true;
                Ok(())
            })
            .is_ok()
            || premature_bind
        {
            return Err("Missing buffers should fail before binding".into());
        }
        meshes.upload(1, &data)?;
        for (instance, x) in batches[0].instances.iter_mut().zip([-0.65, 0.65]) {
            instance.world = Affine::from_transform(&Transform {
                position: [x, 0., 0.],
                ..Transform::default()
            });
        }
        tracker.invalidate_device_state();
        let updates = tracker.update(&batches);
        submit_instance_updates(&mut instances, &pack_instance_updates(&batches, &updates)?)?;
        unsafe {
            glClear(0x4000);
        }
        draw.draw_batches(&meshes, &instances, &batches, |_, _, _| Ok(()))?;
        for x in [3, 13] {
            let mut pixel = [0u8; 4];
            unsafe {
                glReadPixels(x, 7, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast());
            }
            if pixel[0] < 200 || pixel[1] > 20 || pixel[2] > 20 {
                return Err(format!("Replacement draw failed at {x}: {pixel:?}"));
            }
        }
        unsafe {
            use_program(0);
            delete_program(program);
        }
        Ok(())
    }
}

fn main() {
    #[cfg(windows)]
    match windows::run() {
        Ok(()) => println!("OpenGL instanced draw pixel smoke passed"),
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
