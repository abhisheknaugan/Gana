//! Hidden-window OpenGL instanced drawing and pixel readback smoke test.
#[cfg(windows)]
mod windows {
    use gana_core::{
        Affine, HeightField, Material, Mesh, MeshAsset, Scene, SceneObject, TerrainAsset, Texture,
        Transform, VegetationLod, VegetationMeshBinding, VegetationProfile, VegetationSettings,
        VegetationSpecies,
    };
    use gana_runtime::{
        pack_instance_updates, submit_instance_updates, GlDrawApi, GlInstanceApi, GlInstanceDevice,
        GlInstancedDraw, GlMaterialApi, GlMaterialProgram, GlMeshDevice, GlTextureApi,
        GlTextureDevice, GlVegetationRenderer, InstanceBufferDevice, InstanceBufferKey,
        InstanceUploadTracker, MaterialFrame, MeshDrawData, RenderBatch, RenderInstance,
    };
    use std::ffi::c_void;
    type Handle = *mut c_void;

    struct TestVirtualSource(gana_core::TextureUsage);
    struct SolidVirtualSource([u8; 4]);
    impl gana_core::VirtualTextureSource for SolidVirtualSource {
        fn dimensions(&self) -> (u32, u32, u32) {
            (64, 64, 32)
        }
        fn usage(&self) -> gana_core::TextureUsage {
            gana_core::TextureUsage::Color
        }
        fn read_page(&self, _: u8, _: u32, _: u32) -> Result<Texture, String> {
            Texture::new(32, 32, self.0.repeat(32 * 32))
        }
    }
    impl gana_core::VirtualTextureSource for TestVirtualSource {
        fn dimensions(&self) -> (u32, u32, u32) {
            (64, 64, 32)
        }
        fn usage(&self) -> gana_core::TextureUsage {
            self.0
        }
        fn read_page(&self, mip: u8, x: u32, _: u32) -> Result<Texture, String> {
            let color = if mip != 0 {
                [255, 0, 0, 255]
            } else if x == 0 {
                [0, 255, 0, 255]
            } else {
                [0, 0, 255, 255]
            };
            Texture::new(32, 32, color.repeat(32 * 32))
        }
    }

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
        fn glFinish();
        fn glEnable(cap: u32);
        fn glDisable(cap: u32);
        fn glDrawArrays(mode: u32, first: i32, count: i32);
        fn glColorMask(r: u8, g: u8, b: u8, a: u8);
        fn glDepthMask(enabled: u8);
        fn glBlendFunc(source: u32, destination: u32);
        fn glGenTextures(n: i32, names: *mut u32);
        fn glDeleteTextures(n: i32, names: *const u32);
        fn glBindTexture(target: u32, name: u32);
        fn glTexImage2D(
            target: u32,
            level: i32,
            internal: i32,
            width: i32,
            height: i32,
            border: i32,
            format: u32,
            ty: u32,
            pixels: *const c_void,
        );
        fn glTexParameteri(target: u32, parameter: u32, value: i32);
        fn glViewport(x: i32, y: i32, w: i32, h: i32);
        fn glScissor(x: i32, y: i32, w: i32, h: i32);
        fn glGetIntegerv(name: u32, value: *mut i32);
        fn glGetBooleanv(name: u32, value: *mut u8);
        fn glIsEnabled(cap: u32) -> u8;
        fn glDrawBuffer(buffer: u32);
        fn glReadBuffer(buffer: u32);
        fn glClearColor(r: f32, g: f32, b: f32, a: f32);
        fn glClear(mask: u32);
        fn glCopyTexSubImage2D(
            target: u32,
            level: i32,
            xoffset: i32,
            yoffset: i32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
        );
        fn glReadPixels(x: i32, y: i32, w: i32, h: i32, format: u32, ty: u32, data: *mut c_void);
        fn glGetTexImage(target: u32, level: i32, format: u32, ty: u32, data: *mut c_void);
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
                128,
                128,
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

    fn water_capture_smoke(
        buffers: GlInstanceApi,
        draws: GlDrawApi,
        texture_api: GlTextureApi,
        api: GlMaterialApi,
    ) -> Result<(), String> {
        use gana_runtime::{
            CameraPose, GlScenePass, GlSceneRenderer, GlVirtualWorldView, RenderCamera,
            SceneTerrain,
        };
        fn pass_state(pass: GlScenePass) -> Result<(), String> {
            unsafe {
                match pass {
                    GlScenePass::Opaque => {
                        glEnable(0x0b71);
                        glDisable(0x0be2);
                        glDepthMask(1);
                    }
                    GlScenePass::Transparent => {
                        glEnable(0x0be2);
                        glBlendFunc(0x0302, 0x0303);
                        glDepthMask(0);
                    }
                    GlScenePass::Restore => {
                        glDisable(0x0be2);
                        glDepthMask(1);
                    }
                }
            }
            Ok(())
        }
        let mut scene = Scene::default();
        let ground = Mesh::new(
            vec![
                [-10., -1., -10.],
                [10., -1., -10.],
                [-10., -1., 10.],
                [10., -1., 10.],
            ],
            vec![[0, 2, 1], [1, 2, 3]],
        )?
        .with_materials(
            vec![Material {
                base_color: [0., 0., 0., 1.],
                emissive: [0.8, 0.05, 0.02],
                ..Default::default()
            }],
            vec![0, 0],
        )?;
        let ground = scene.add_asset(MeshAsset::new("Ground".into(), ground)?)?;
        let water = scene.add_asset(MeshAsset::new("Water".into(), gana_core::water_mesh()?)?)?;
        for (id, mesh, scale) in [(1, ground, [1.; 3]), (2, water, [20., 1., 20.])] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: format!("Object {id}"),
                transform: Transform {
                    scale,
                    ..Default::default()
                },
            });
        }
        let program = unsafe { GlMaterialProgram::new(api)? };
        let mut renderer = unsafe { GlSceneRenderer::new(buffers, draws, 8_000_000, 8_000_000)? };
        let mut textures = unsafe { GlTextureDevice::new(texture_api, 1_000_000) };
        let mut terrain = SceneTerrain::new(8)?;
        let mut samples = [[0u8; 4]; 6];
        for (i, size) in [128, 128, 96, 128, 128, 128].into_iter().enumerate() {
            if i == 1 {
                unsafe { program.configure_water_capture(glCopyTexSubImage2D, glGetIntegerv) };
            }
            if i == 3 {
                scene.objects[0].transform.position[1] = 0.9;
            }
            if i == 4 {
                scene.objects[1].material = Some(Material {
                    base_color: [1., 1., 1., 0.],
                    ..Default::default()
                });
            }
            let camera = RenderCamera::from_pose(
                CameraPose {
                    position: [0., 3., 4.],
                    forward: [0., -0.6, -0.8],
                },
                1.,
                [size, size],
                [0.1, 100.],
            )?;
            let frame = camera.material_frame(scene.lighting)?;
            let view = camera.terrain_view(100., 1., 16, 4096)?;
            unsafe {
                glViewport(0, 0, size as i32, size as i32);
                glClearColor(0., 0., 0., 1.);
                glDepthMask(1);
                glClear(0x4000 | 0x0100);
            }
            renderer.render_world_presented(
                &scene,
                &mut terrain,
                GlVirtualWorldView {
                    terrain: view,
                    material: &frame,
                    selection: None,
                    viewport: None,
                },
                None,
                &mut textures,
                &program,
                camera.forward(),
                |id| i != 5 || id != 2,
                pass_state,
            )?;
            let expected_bytes = if i == 0 {
                0
            } else {
                size as usize * size as usize * 12
            };
            if program.water_capture_bytes() != expected_bytes {
                return Err("Water capture payload accounting failed".into());
            }
            unsafe {
                glReadPixels(
                    size as i32 / 2,
                    size as i32 / 2,
                    1,
                    1,
                    0x1908,
                    0x1401,
                    samples[i].as_mut_ptr().cast(),
                );
                let error = glGetError();
                if error != 0 {
                    return Err(format!("Water capture GL error 0x{error:04x}"));
                }
            }
        }
        if samples[0][0].abs_diff(samples[1][0]) < 3
            || samples[1][0].abs_diff(samples[2][0]) > 8
            || samples[1][0].abs_diff(samples[3][0]) < 3
            || samples[4][0].abs_diff(samples[5][0]) > 2
        {
            return Err(format!(
                "Water capture or resize readback failed: {samples:?}"
            ));
        }
        // A green wall above the far shore should appear in the water only
        // when screen-space reflection tracing is enabled.
        scene.objects[0].transform.position[1] = 0.;
        scene.objects[1].material = None;
        let wall = Mesh::new(
            vec![
                [-6., 0.5, -4.],
                [6., 0.5, -4.],
                [-6., 5., -4.],
                [6., 5., -4.],
            ],
            vec![[0, 1, 2], [1, 3, 2]],
        )?
        .with_materials(
            vec![Material {
                base_color: [0., 0., 0., 1.],
                emissive: [0., 1., 0.],
                ..Default::default()
            }],
            vec![0, 0],
        )?;
        let wall = scene.add_asset(MeshAsset::new("Reflection wall".into(), wall)?)?;
        scene.objects.push(SceneObject {
            id: 3,
            parent: None,
            mesh: Some(wall),
            material: None,
            name: "Reflection wall".into(),
            transform: Transform::default(),
        });
        program.set_water_state(0., &gana_core::WaterWaves::new(vec![])?)?;
        let camera = RenderCamera::from_pose(
            CameraPose {
                position: [0., 3., 4.],
                forward: [0., -0.6, -0.8],
            },
            1.,
            [128, 128],
            [0.1, 100.],
        )?;
        let frame = camera.material_frame(scene.lighting)?;
        let view = camera.terrain_view(100., 1., 16, 4096)?;
        let mut images = vec![vec![0u8; 128 * 128 * 4]; 4];
        for (index, (strength, wall_visible)) in [(0., true), (1., true), (0., false), (1., false)]
            .into_iter()
            .enumerate()
        {
            program.set_water_reflections(gana_runtime::WaterReflectionSettings::new(
                strength, 35., 0.5, 24,
            )?);
            unsafe {
                glViewport(0, 0, 128, 128);
                glDepthMask(1);
                glClear(0x4000 | 0x0100);
            }
            renderer.render_world_presented(
                &scene,
                &mut terrain,
                GlVirtualWorldView {
                    terrain: view,
                    material: &frame,
                    selection: None,
                    viewport: None,
                },
                None,
                &mut textures,
                &program,
                camera.forward(),
                |id| id != 3 || wall_visible,
                pass_state,
            )?;
            unsafe {
                glReadPixels(
                    0,
                    0,
                    128,
                    128,
                    0x1908,
                    0x1401,
                    images[index].as_mut_ptr().cast(),
                );
            }
        }
        let reflected_pixels = images[0]
            .as_chunks::<4>()
            .0
            .iter()
            .zip(images[1].as_chunks::<4>().0.iter())
            .filter(|(a, b)| b[1] >= a[1].saturating_add(3))
            .count();
        if reflected_pixels < 10 {
            return Err(format!(
                "Water screen-space reflection did not appear: {reflected_pixels} pixels"
            ));
        }
        let miss_difference = images[2]
            .iter()
            .zip(&images[3])
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        if miss_difference > 2 {
            return Err(format!(
                "Water reflection miss changed the environment fallback: {miss_difference}"
            ));
        }
        if std::env::var_os("GANA_WATER_CAPTURE_BENCH").is_some() {
            scene.objects[0].transform.position[1] = 0.;
            scene.objects[1].material = None;
            let plain = unsafe { GlMaterialProgram::new(api)? };
            let camera = RenderCamera::from_pose(
                CameraPose {
                    position: [0., 3., 4.],
                    forward: [0., -0.6, -0.8],
                },
                1.,
                [128, 128],
                [0.1, 100.],
            )?;
            let frame = camera.material_frame(scene.lighting)?;
            let view = camera.terrain_view(100., 1., 16, 4096)?;
            unsafe { glViewport(0, 0, 128, 128) };
            for (name, shader, strength) in [
                ("surface", &plain, 0.),
                ("capture", &program, 0.),
                ("reflection", &program, 0.8),
            ] {
                shader.set_water_reflections(gana_runtime::WaterReflectionSettings::new(
                    strength, 35., 0.35, 16,
                )?);
                let mut elapsed = std::time::Duration::ZERO;
                for iteration in 0..72 {
                    if iteration == 8 {
                        unsafe { glFinish() };
                    }
                    let start = std::time::Instant::now();
                    unsafe {
                        glDepthMask(1);
                        glClear(0x4000 | 0x0100);
                    }
                    renderer.render_world_presented(
                        &scene,
                        &mut terrain,
                        GlVirtualWorldView {
                            terrain: view,
                            material: &frame,
                            selection: None,
                            viewport: None,
                        },
                        None,
                        &mut textures,
                        shader,
                        camera.forward(),
                        |_| true,
                        pass_state,
                    )?;
                    if iteration == 71 {
                        unsafe { glFinish() };
                    }
                    if iteration >= 8 {
                        elapsed += start.elapsed();
                    }
                }
                println!("Water {name}, 128x128, 64 frames, synchronized wall time {:.3} ms/frame, capture payload {} bytes",
                    elapsed.as_secs_f64() * 1000. / 64., shader.water_capture_bytes());
            }
        }
        scene.objects.pop();
        program.set_water_reflections(Default::default());
        renderer.release()?;
        Ok(())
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
        let uniform_location = proc!(
            "glGetUniformLocation",
            unsafe extern "system" fn(u32, *const u8) -> i32
        );
        let uniform_int = proc!("glUniform1i", unsafe extern "system" fn(i32, i32));
        let sources: [(u32, &[u8]); 2] = [
            (0x8b31, b"#version 330\nlayout(location=0) in vec3 p; layout(location=2) in vec2 texcoord; out vec2 uv; layout(location=3) in mat4 model; uniform int mode; void main(){uv=texcoord; vec4 w=model*vec4(p,1); gl_Position=(mode==1||mode==3)?vec4(w.x*0.08,w.z*0.08,0,1):w;}"),
            (0x8b30, b"#version 330\nin vec2 uv; uniform int mode; uniform sampler2D base_map; out vec4 color; void main(){color=(mode==2||mode==3)?texture(base_map,uv):vec4(1,0,0,1);}"),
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
        let mut instances = unsafe { GlInstanceDevice::new(api, 1 << 20) };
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
        // Exercise saved scene streaming, mesh sync, instance upload and drawing.
        let mut scene = Scene::default();
        let field = HeightField::flat(65, 65, 1., 4.)?;
        let terrain = scene.add_asset(MeshAsset::new("terrain".into(), field.to_mesh()?)?)?;
        scene.terrains.push(TerrainAsset {
            mesh: terrain,
            field,
        });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(terrain),
            material: None,
            name: "terrain".into(),
            transform: Transform::default(),
        });
        let tree = Mesh::new(
            vec![[-0.7, 0., -0.7], [0.7, 0., -0.7], [0., 0., 0.7]],
            vec![[0, 1, 2]],
        )?;
        let tree = tree
            .with_materials(vec![Material::default()], vec![0])?
            .with_textures(
                vec![[0.; 2]; 3],
                vec![Texture::new(1, 1, vec![0, 255, 0, 255])?],
                vec![Some(0)],
            )?;
        let tree = scene.add_asset(MeshAsset::new("tree".into(), tree)?)?;
        scene.vegetation_profile = Some(VegetationProfile::new(
            VegetationSettings {
                spacing: 2.,
                density: 1.,
                max_slope_degrees: 45.,
                seed: 7,
            },
            vec![VegetationSpecies {
                id: 1,
                weight: 1.,
                scale: [1., 1.],
            }],
            VegetationLod::new(5., 10., 20., 0.5, 3)?,
        )?);
        scene.vegetation_mesh_bindings.push(VegetationMeshBinding {
            species: 1,
            mesh: tree,
        });
        let mut session = gana_runtime::PlaySession::new(&scene, [0.; 3])?;
        let mut vegetation =
            unsafe { GlVegetationRenderer::new(api, draw_api, 1_000_000, 1_000_000)? };
        unsafe {
            let location = uniform_location(program, c"mode".as_ptr().cast());
            if location < 0 {
                return Err("Missing shader mode".into());
            }
            uniform_int(location, 1);
            glViewport(0, 0, 128, 128);
            glClear(0x4000);
        }
        let first = vegetation
            .render(&mut session, &[[0., 0.]], |_, _| 1., |_, _, _| Ok(()))?
            .ok_or("Missing vegetation")?;
        if first.meshes.uploaded != 1 || first.draws.triangles == 0 {
            return Err(format!("No vegetation drawn: {first:?}"));
        }
        if first.memory.mesh_bytes == 0
            || first.memory.instance_bytes == 0
            || first.memory.resident_meshes != 1
        {
            return Err(format!("Invalid vegetation memory: {:?}", first.memory));
        }
        let mut pixels = vec![0u8; 128 * 128 * 4];
        unsafe {
            glReadPixels(0, 0, 128, 128, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
        }
        if !pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[0] > 200 && p[1] < 20)
        {
            return Err("No vegetation pixels".into());
        }
        let texture_api = GlTextureApi {
            gen_textures: glGenTextures,
            delete_textures: glDeleteTextures,
            bind_texture: glBindTexture,
            tex_image_2d: glTexImage2D,
            tex_parameter_i: glTexParameteri,
            active_texture: proc!("glActiveTexture", unsafe extern "system" fn(u32)),
            get_error: glGetError,
        };
        let mut textures = unsafe { GlTextureDevice::new(texture_api, 1024) };
        unsafe {
            uniform_int(uniform_location(program, c"mode".as_ptr().cast()), 3);
            glClear(0x4000);
        }
        let mut bound = 0;
        let next = vegetation
            .render_textured(
                &mut session,
                &[[0., 0.]],
                |_, _| 1.,
                &mut textures,
                |_, _, keys| {
                    if keys.base.is_none() {
                        return Err("Missing vegetation texture".into());
                    }
                    bound += 1;
                    Ok(())
                },
            )?
            .ok_or("Missing vegetation")?;
        if bound == 0 {
            return Err("Invalid vegetation binding".into());
        }
        unsafe {
            glReadPixels(0, 0, 128, 128, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
        }
        if !pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[1] > 200 && p[0] < 20)
        {
            return Err("No textured vegetation pixels".into());
        }
        if next.meshes.uploaded != 0 || next.meshes.reused == 0 {
            return Err("Vegetation mesh was not reused".into());
        }
        vegetation.release()?;
        if vegetation.memory() != Default::default() {
            return Err("Vegetation resources were not released".into());
        }
        drop(vegetation);
        let textured = Mesh::new(
            vec![[-0.6, -0.6, 0.], [0.6, -0.6, 0.], [0., 0.6, 0.]],
            vec![[0, 1, 2]],
        )?
        .with_materials(vec![Material::default()], vec![0])?
        .with_textures(
            vec![[0.; 2]; 3],
            vec![Texture::new(1, 1, vec![0, 255, 0, 255])?],
            vec![Some(0)],
        )?;
        meshes.upload(2, &MeshDrawData::from_mesh(&textured)?)?;
        let textured_batches = [RenderBatch {
            mesh: 2,
            material: None,
            mirrored: false,
            instances: vec![RenderInstance {
                object: 1,
                world: Affine::from_transform(&Transform::default()),
            }],
        }];
        let updates = InstanceUploadTracker::default().update(&textured_batches);
        submit_instance_updates(
            &mut instances,
            &pack_instance_updates(&textured_batches, &updates)?,
        )?;
        unsafe {
            uniform_int(uniform_location(program, c"mode".as_ptr().cast()), 2);
            glClear(0x4000);
        }
        draw.draw_batches(
            &meshes,
            &instances,
            &textured_batches,
            |_, range, material| {
                textures.bind_surface(
                    &textured,
                    gana_runtime::resolve_render_surface(&textured, range.material, material),
                )?;
                Ok(())
            },
        )?;
        let mut pixel = [0u8; 4];
        unsafe {
            glReadPixels(64, 64, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast());
        }
        if pixel[1] < 200 || pixel[0] > 20 || pixel[2] > 20 {
            return Err(format!("Material texture readback failed: {pixel:?}"));
        }
        textures.unbind_surface()?;
        let material_api = GlMaterialApi {
            textures: texture_api,
            create_shader,
            shader_source,
            compile_shader: compile,
            shader_iv: shader_status,
            shader_log: proc!(
                "glGetShaderInfoLog",
                unsafe extern "system" fn(u32, i32, *mut i32, *mut u8)
            ),
            delete_shader,
            create_program,
            attach_shader: attach,
            link_program: link,
            program_iv: program_status,
            program_log: proc!(
                "glGetProgramInfoLog",
                unsafe extern "system" fn(u32, i32, *mut i32, *mut u8)
            ),
            delete_program,
            use_program,
            uniform_location,
            uniform_1i: uniform_int,
            uniform_1f: proc!("glUniform1f", unsafe extern "system" fn(i32, f32)),
            uniform_3fv: proc!(
                "glUniform3fv",
                unsafe extern "system" fn(i32, i32, *const f32)
            ),
            uniform_4fv: proc!(
                "glUniform4fv",
                unsafe extern "system" fn(i32, i32, *const f32)
            ),
            uniform_matrix_4fv: proc!(
                "glUniformMatrix4fv",
                unsafe extern "system" fn(i32, i32, u8, *const f32)
            ),
            get_error: glGetError,
        };
        let material_program = unsafe { GlMaterialProgram::new(material_api)? };
        let frame = MaterialFrame {
            view_projection: [
                1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
            ],
            eye: [0., 0., 3.],
            light_direction: [0., 0., 1.],
            light_color: [2.; 3],
            ambient_color: [0.1; 3],
            sky_color: [1.; 3],
            ground_color: [1.; 3],
            environment_reflection: 0.,
            cloud_coverage: 0.,
            fog: Default::default(),
            surface_wetness: 0.,
            local_lights: Default::default(),
        };
        let surface = gana_runtime::resolve_render_surface(&textured, Some(0), None);
        if material_program
            .bind_surface(surface, Default::default())
            .is_ok()
        {
            return Err("Material accepted without frame uniforms".into());
        }
        material_program.bind_frame(&frame)?;
        let invalid = MaterialFrame {
            light_direction: [0.; 3],
            ..frame
        };
        if material_program.bind_frame(&invalid).is_ok() {
            return Err("Invalid light accepted".into());
        }
        if material_program
            .bind_surface(surface, Default::default())
            .is_ok()
        {
            return Err("Invalid frame left stale material state".into());
        }
        material_program.bind_frame(&frame)?;
        unsafe {
            glClear(0x4000);
        }
        draw.draw_batches(
            &meshes,
            &instances,
            &textured_batches,
            |_, range, material| {
                let surface =
                    gana_runtime::resolve_render_surface(&textured, range.material, material);
                let keys = textures.bind_surface(&textured, surface)?;
                material_program.bind_surface(surface, keys)
            },
        )?;
        let mut lit = [0u8; 4];
        unsafe {
            glReadPixels(64, 64, 1, 1, 0x1908, 0x1401, lit.as_mut_ptr().cast());
        }
        if u16::from(lit[1]) < u16::from(lit[0]) + 50 {
            return Err(format!("PBR material readback failed: {lit:?}"));
        }
        let fogged = MaterialFrame {
            fog: gana_core::FogSettings {
                color: [1., 0., 0.],
                density: 1.,
                base_height: 0.,
                falloff: 0.,
            },
            ..frame
        };
        material_program.bind_frame(&fogged)?;
        unsafe {
            glClear(0x4000);
        }
        draw.draw_batches(
            &meshes,
            &instances,
            &textured_batches,
            |_, range, material| {
                let surface =
                    gana_runtime::resolve_render_surface(&textured, range.material, material);
                let keys = textures.bind_surface(&textured, surface)?;
                material_program.bind_surface(surface, keys)
            },
        )?;
        let mut fog_pixel = [0u8; 4];
        unsafe {
            glReadPixels(64, 64, 1, 1, 0x1908, 0x1401, fog_pixel.as_mut_ptr().cast());
        }
        if fog_pixel[0] < 200 || fog_pixel[1] > 50 {
            return Err(format!("Height fog readback failed: {fog_pixel:?}"));
        }
        material_program.bind_frame(&frame)?;
        // Exercise virtual fallback and bilinear filtering across the UV wrap seam.
        let sub_image = proc!("glTexSubImage2D", gana_runtime::GlTexSubImage2D);
        let mut max_side = 0;
        unsafe {
            glGetIntegerv(0x0d33, &mut max_side);
        }
        let mut atlas = unsafe {
            gana_runtime::GlVirtualAtlas::new(
                texture_api,
                sub_image,
                32,
                5,
                3,
                max_side as u32,
                gana_core::TextureUsage::Color,
            )?
        };
        let mut virtual_stream =
            gana_runtime::VirtualTextureStreamer::new(5).ok_or("Invalid virtual slots")?;
        if !virtual_stream.register(
            1,
            std::sync::Arc::new(TestVirtualSource(gana_core::TextureUsage::Color)),
        ) {
            return Err("Virtual source registration failed".into());
        }
        virtual_stream.begin_frame();
        for upload in virtual_stream.update(1) {
            atlas.install(&upload)?;
        }
        let mut draw_virtual = |atlas: &mut gana_runtime::GlVirtualAtlas,
                                stream: &gana_runtime::VirtualTextureStreamer,
                                map: gana_runtime::VirtualMaterialMap|
         -> Result<[u8; 4], String> {
            let table = stream.page_table(1, 64)?;
            atlas.set_table(&table)?;
            unsafe {
                glClear(0x4000);
            }
            draw.draw_batches(
                &meshes,
                &instances,
                &textured_batches,
                |_, range, material| {
                    let mut surface =
                        gana_runtime::resolve_render_surface(&textured, range.material, material);
                    if map == gana_runtime::VirtualMaterialMap::Emissive {
                        surface.material.emissive = [1.; 3];
                    }
                    let keys = textures.bind_surface(&textured, surface)?;
                    material_program.bind_surface(surface, keys)?;
                    atlas.bind_map(1, map)?;
                    material_program.bind_virtual_map(map, table.info, atlas.columns())
                },
            )?;
            let mut pixel = [0u8; 4];
            unsafe {
                glReadPixels(64, 64, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast());
            }
            Ok(pixel)
        };
        let fallback = draw_virtual(
            &mut atlas,
            &virtual_stream,
            gana_runtime::VirtualMaterialMap::BaseColor,
        )?;
        if fallback[0] < 80 || u16::from(fallback[0]) < u16::from(fallback[1]) + 50 {
            return Err(format!("Virtual fallback failed: {fallback:?}"));
        }

        for y in 0..2 {
            for x in 0..2 {
                virtual_stream.request(
                    gana_runtime::TexturePage {
                        texture: 1,
                        mip: 0,
                        x,
                        y,
                    },
                    1.,
                );
            }
        }
        for upload in virtual_stream.update(4) {
            atlas.install(&upload)?;
        }
        let filtered = draw_virtual(
            &mut atlas,
            &virtual_stream,
            gana_runtime::VirtualMaterialMap::BaseColor,
        )?;
        if filtered[1] < 35 || filtered[2] < 35 || filtered[0] > 50 {
            return Err(format!("Virtual page seam filtering failed: {filtered:?}"));
        }
        material_program.bind_frame(&MaterialFrame {
            light_color: [0.; 3],
            ambient_color: [0.; 3],
            ..frame
        })?;
        let emission = draw_virtual(
            &mut atlas,
            &virtual_stream,
            gana_runtime::VirtualMaterialMap::Emissive,
        )?;
        if emission[0] > 50 || emission[1] < 35 || emission[2] < 35 {
            return Err(format!("Virtual emissive filtering failed: {emission:?}"));
        }
        if atlas
            .bind_map(1, gana_runtime::VirtualMaterialMap::Normal)
            .is_ok()
        {
            return Err("Color atlas accepted a normal channel".into());
        }
        for (usage, maps) in [
            (
                gana_core::TextureUsage::Normal,
                &[gana_runtime::VirtualMaterialMap::Normal][..],
            ),
            (
                gana_core::TextureUsage::Data,
                &[
                    gana_runtime::VirtualMaterialMap::MetallicRoughness,
                    gana_runtime::VirtualMaterialMap::Occlusion,
                ][..],
            ),
        ] {
            let mut channel_atlas = unsafe {
                gana_runtime::GlVirtualAtlas::new(
                    texture_api,
                    sub_image,
                    32,
                    5,
                    3,
                    max_side as u32,
                    usage,
                )?
            };
            let mut stream =
                gana_runtime::VirtualTextureStreamer::new(5).ok_or("Invalid virtual slots")?;
            if !stream.register(1, std::sync::Arc::new(TestVirtualSource(usage))) {
                return Err("Virtual channel registration failed".into());
            }
            stream.begin_frame();
            for upload in stream.update(1) {
                channel_atlas.install(&upload)?;
            }
            for y in 0..2 {
                for x in 0..2 {
                    stream.request(
                        gana_runtime::TexturePage {
                            texture: 1,
                            mip: 0,
                            x,
                            y,
                        },
                        1.,
                    );
                }
            }
            for upload in stream.update(4) {
                channel_atlas.install(&upload)?;
            }
            for &map in maps {
                if map == gana_runtime::VirtualMaterialMap::Occlusion {
                    material_program.bind_frame(&MaterialFrame {
                        ambient_color: [1.; 3],
                        light_color: [0.; 3],
                        ..frame
                    })?;
                }
                let pixel = draw_virtual(&mut channel_atlas, &stream, map)?;
                if map == gana_runtime::VirtualMaterialMap::Occlusion
                    && pixel[..3].iter().any(|&c| c > 20)
                {
                    return Err(format!("Virtual occlusion filtering failed: {pixel:?}"));
                }
            }
        }
        // Bind all five channels in one draw. The base uses fine green and blue
        // pages while emission uses the red root from a separate atlas.
        let make_root = |usage| -> Result<
            (
                gana_runtime::GlVirtualAtlas,
                gana_runtime::VirtualTextureInfo,
            ),
            String,
        > {
            let mut channel = unsafe {
                gana_runtime::GlVirtualAtlas::new(
                    texture_api,
                    sub_image,
                    32,
                    5,
                    3,
                    max_side as u32,
                    usage,
                )?
            };
            let mut stream =
                gana_runtime::VirtualTextureStreamer::new(5).ok_or("Invalid virtual slots")?;
            if !stream.register(1, std::sync::Arc::new(TestVirtualSource(usage))) {
                return Err("Virtual channel registration failed".into());
            }
            stream.begin_frame();
            for upload in stream.update(1) {
                channel.install(&upload)?;
            }
            let table = stream.page_table(1, 64)?;
            channel.set_table(&table)?;
            Ok((channel, table.info))
        };
        let (emissive_atlas, emissive_info) = make_root(gana_core::TextureUsage::Color)?;
        let (normal_atlas, normal_info) = make_root(gana_core::TextureUsage::Normal)?;
        let (data_atlas, data_info) = make_root(gana_core::TextureUsage::Data)?;
        let base_table = virtual_stream.page_table(1, 64)?;
        atlas.set_table(&base_table)?;
        material_program.bind_frame(&MaterialFrame {
            light_color: [0.; 3],
            ambient_color: [1.; 3],
            ..frame
        })?;
        unsafe {
            glClear(0x4000);
        }
        draw.draw_batches(
            &meshes,
            &instances,
            &textured_batches,
            |_, range, material| {
                let mut surface =
                    gana_runtime::resolve_render_surface(&textured, range.material, material);
                surface.material.emissive = [1.; 3];
                let keys = textures.bind_surface(&textured, surface)?;
                material_program.bind_surface(surface, keys)?;
                for (map, channel, info) in [
                    (
                        gana_runtime::VirtualMaterialMap::BaseColor,
                        &atlas,
                        base_table.info,
                    ),
                    (
                        gana_runtime::VirtualMaterialMap::Normal,
                        &normal_atlas,
                        normal_info,
                    ),
                    (
                        gana_runtime::VirtualMaterialMap::MetallicRoughness,
                        &data_atlas,
                        data_info,
                    ),
                    (
                        gana_runtime::VirtualMaterialMap::Emissive,
                        &emissive_atlas,
                        emissive_info,
                    ),
                    (
                        gana_runtime::VirtualMaterialMap::Occlusion,
                        &data_atlas,
                        data_info,
                    ),
                ] {
                    channel.bind_map(1, map)?;
                    material_program.bind_virtual_map(map, info, channel.columns())?;
                }
                Ok(())
            },
        )?;
        let mut combined = [0u8; 4];
        unsafe {
            glReadPixels(64, 64, 1, 1, 0x1908, 0x1401, combined.as_mut_ptr().cast());
        }
        if combined[0] < 200 || combined[1] < 35 || combined[2] < 35 {
            return Err(format!(
                "Simultaneous virtual material channels failed: {combined:?}"
            ));
        }
        material_program.bind_frame(&frame)?;
        // Exercise persistent scene bindings through the actual scene renderer.
        {
            let mut scene = Scene::default();
            let id =
                scene.add_asset(MeshAsset::new("virtual triangle".into(), textured.clone())?)?;
            scene.set_virtual_texture_binding(gana_core::VirtualTextureBinding {
                mesh: id,
                material: 0,
                channel: gana_core::MaterialTextureChannel::BaseColor,
                manifest: "textures/test.gvt".into(),
            })?;
            let mut registrations = gana_runtime::SceneVirtualTextures::new(&scene, 5, 2, |_| {
                Ok(std::sync::Arc::new(TestVirtualSource(
                    gana_core::TextureUsage::Color,
                )))
            })?;
            let mut scene_atlas = unsafe {
                gana_runtime::GlVirtualAtlas::new(
                    texture_api,
                    sub_image,
                    32,
                    5,
                    3,
                    max_side as u32,
                    gana_core::TextureUsage::Color,
                )?
            };
            registrations.schedule(1)?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                let uploads = registrations.poll(1);
                if let Some(upload) = uploads.first() {
                    scene_atlas.install(upload)?;
                    break;
                }
                if std::time::Instant::now() >= deadline {
                    return Err("Virtual scene root did not load".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            scene_atlas.set_table(&registrations.page_table(1, 64)?)?;
            let mut bind_atlas = |texture, channel| {
                scene_atlas.bind_map(texture, channel)?;
                Ok(scene_atlas.columns())
            };
            // The embedded green base must not be uploaded for a virtual channel.
            let mut fallback_textures = unsafe { GlTextureDevice::new(texture_api, 0) };
            let mut surfaces = gana_runtime::GlVirtualSurfaceBindings {
                textures: &mut fallback_textures,
                scene_textures: &registrations,
                bind_atlas: &mut bind_atlas,
            };
            let mut renderer =
                unsafe { gana_runtime::GlSceneRenderer::new(api, draw_api, 1_000_000, 1_000_000)? };
            let batches = [RenderBatch {
                mesh: id,
                ..textured_batches[0].clone()
            }];
            unsafe {
                glClear(0x4000);
            }
            renderer.render_virtual(&scene, &batches, &mut surfaces, &material_program, &frame)?;
            let mut pixel = [0u8; 4];
            unsafe {
                glReadPixels(64, 64, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast());
            }
            if pixel[0] < 80 || u16::from(pixel[0]) < u16::from(pixel[1]) + 50 {
                return Err(format!("Scene virtual binding readback failed: {pixel:?}"));
            }
            scene.virtual_texture_bindings.clear();
            if renderer
                .render_virtual(&scene, &batches, &mut surfaces, &material_program, &frame)
                .is_ok()
            {
                return Err("Stale virtual scene registration was accepted".into());
            }
        }
        // Two different textures share one physical atlas and retain separate tables.
        {
            let mesh = Mesh::new(
                vec![[-0.6, -0.6, 0.], [0.6, -0.6, 0.], [0., 0.6, 0.]],
                vec![[0, 1, 2]],
            )?
            .with_materials(
                vec![Material {
                    emissive: [1.; 3],
                    ..Default::default()
                }],
                vec![0],
            )?;
            let mut scene = Scene::default();
            let id = scene.add_asset(MeshAsset::new("streamed triangle".into(), mesh)?)?;
            for (channel, manifest) in [
                (
                    gana_core::MaterialTextureChannel::BaseColor,
                    "base/pages.gvt",
                ),
                (
                    gana_core::MaterialTextureChannel::Emissive,
                    "emission/pages.gvt",
                ),
            ] {
                scene.set_virtual_texture_binding(gana_core::VirtualTextureBinding {
                    mesh: id,
                    material: 0,
                    channel,
                    manifest: manifest.into(),
                })?;
            }
            let config = gana_runtime::GlVirtualTextureConfig {
                slots: 32,
                max_texture_side: max_side as u32,
                ..Default::default()
            };
            let mut streaming = unsafe {
                gana_runtime::GlSceneVirtualTextures::new(
                    texture_api,
                    sub_image,
                    config,
                    &scene,
                    |path| {
                        let color = if path.starts_with("base/") {
                            [255, 0, 0, 255]
                        } else {
                            [0, 255, 0, 255]
                        };
                        Ok(std::sync::Arc::new(SolidVirtualSource(color)))
                    },
                )?
            };
            streaming.set_profiling(true);
            let batches = [RenderBatch {
                mesh: id,
                ..textured_batches[0].clone()
            }];
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                let stats = streaming.prepare_frame(
                    &scene,
                    &scene,
                    &batches,
                    frame.view_projection,
                    [128, 128],
                )?;
                if stats.uploaded > 0 {
                    if stats.prepare_cpu_ns.is_none()
                        || stats.page_bytes != stats.uploaded * 32 * 32 * 4
                        || stats.table_bytes == 0
                        || stats.table_regions < stats.tables_uploaded
                    {
                        return Err(format!("Invalid virtual texture frame metrics: {stats:?}"));
                    }
                    break;
                }
                if std::time::Instant::now() >= deadline {
                    return Err("Virtual fine pages did not stream".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            // Compare the actual incrementally updated GPU tables with the
            // reference full-table builder for both material channels.
            for (id, channel) in [
                (1, gana_runtime::VirtualMaterialMap::BaseColor),
                (2, gana_runtime::VirtualMaterialMap::Emissive),
            ] {
                let reference = streaming.registry().page_table(id, 1024)?;
                streaming.bind(id, channel)?;
                let mut actual = vec![0u8; reference.pixels.len()];
                unsafe {
                    (texture_api.active_texture)(0x84c0 + 10 + channel.index() as u32);
                    glGetTexImage(0x0de1, 0, 0x1908, 0x1401, actual.as_mut_ptr().cast());
                    (texture_api.active_texture)(0x84c0);
                }
                if actual != reference.pixels {
                    return Err(format!(
                        "Incremental GPU page table mismatch for texture {id}"
                    ));
                }
            }
            material_program.bind_frame(&MaterialFrame {
                light_color: [0.; 3],
                ambient_color: [1.; 3],
                ..frame
            })?;
            let mut bind = |texture, channel| streaming.bind(texture, channel);
            let mut surfaces = gana_runtime::GlVirtualSurfaceBindings {
                textures: &mut textures,
                scene_textures: streaming.registry(),
                bind_atlas: &mut bind,
            };
            let mut renderer =
                unsafe { gana_runtime::GlSceneRenderer::new(api, draw_api, 1_000_000, 1_000_000)? };
            unsafe {
                glClear(0x4000);
            }
            renderer.render_virtual(&scene, &batches, &mut surfaces, &material_program, &frame)?;
            let mut pixel = [0u8; 4];
            unsafe {
                glReadPixels(64, 64, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast());
            }
            if pixel[0] < 80 || pixel[1] < 150 || pixel[2] > 30 {
                return Err(format!("Shared virtual atlas readback failed: {pixel:?}"));
            }
            material_program.bind_frame(&frame)?;
        }
        drop(atlas);
        let plain = gana_runtime::RenderSurface {
            material: Material {
                base_color: [1.; 4],
                roughness: 1.,
                metallic: 0.,
                ..Default::default()
            },
            base: None,
            ..surface
        };
        let mut environment = MaterialFrame {
            light_color: [0.; 3],
            ambient_color: [1.; 3],
            sky_color: [1., 0., 0.],
            ground_color: [1., 0., 0.],
            environment_reflection: 0.,
            ..frame
        };
        for (rgb, channel) in [([1., 0., 0.], 0usize), ([0., 0., 1.], 2usize)] {
            environment.sky_color = rgb;
            environment.ground_color = rgb;
            material_program.bind_frame(&environment)?;
            unsafe {
                glClear(0x4000);
            }
            draw.draw_batches(&meshes, &instances, &textured_batches, |_, _, _| {
                let keys = textures.bind_surface(&textured, plain)?;
                material_program.bind_surface(plain, keys)
            })?;
            let mut pixel = [0u8; 4];
            unsafe {
                glReadPixels(64, 64, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast());
            }
            if pixel[channel] < 150 || pixel[1] > 20 {
                return Err(format!("Environment color failed: {pixel:?}"));
            }
        }
        let metal = gana_runtime::RenderSurface {
            material: Material {
                metallic: 1.,
                roughness: 0.05,
                ..plain.material
            },
            ..plain
        };
        let mut reflection_pixels = Vec::new();
        for strength in [0., 1.] {
            environment.sky_color = [1.; 3];
            environment.ground_color = [1.; 3];
            environment.environment_reflection = strength;
            material_program.bind_frame(&environment)?;
            unsafe {
                glClear(0x4000);
            }
            draw.draw_batches(&meshes, &instances, &textured_batches, |_, _, _| {
                let keys = textures.bind_surface(&textured, metal)?;
                material_program.bind_surface(metal, keys)
            })?;
            let mut pixel = [0u8; 4];
            unsafe {
                glReadPixels(64, 64, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast());
            }
            reflection_pixels.push(pixel[0]);
        }
        if reflection_pixels[1] <= reflection_pixels[0] + 20 {
            return Err("Environment reflection did not affect metal".into());
        }
        let hdr_api = gana_runtime::GlHdrTargetApi {
            gen_framebuffers: proc!(
                "glGenFramebuffers",
                unsafe extern "system" fn(i32, *mut u32)
            ),
            delete_framebuffers: proc!(
                "glDeleteFramebuffers",
                unsafe extern "system" fn(i32, *const u32)
            ),
            bind_framebuffer: proc!("glBindFramebuffer", unsafe extern "system" fn(u32, u32)),
            framebuffer_texture_2d: proc!(
                "glFramebufferTexture2D",
                unsafe extern "system" fn(u32, u32, u32, u32, i32)
            ),
            check_framebuffer_status: proc!(
                "glCheckFramebufferStatus",
                unsafe extern "system" fn(u32) -> u32
            ),
            gen_renderbuffers: proc!(
                "glGenRenderbuffers",
                unsafe extern "system" fn(i32, *mut u32)
            ),
            delete_renderbuffers: proc!(
                "glDeleteRenderbuffers",
                unsafe extern "system" fn(i32, *const u32)
            ),
            bind_renderbuffer: proc!("glBindRenderbuffer", unsafe extern "system" fn(u32, u32)),
            renderbuffer_storage: proc!(
                "glRenderbufferStorage",
                unsafe extern "system" fn(u32, u32, i32, i32)
            ),
            framebuffer_renderbuffer: proc!(
                "glFramebufferRenderbuffer",
                unsafe extern "system" fn(u32, u32, u32, u32)
            ),
            gen_textures: glGenTextures,
            delete_textures: glDeleteTextures,
            bind_texture: glBindTexture,
            tex_image_2d: glTexImage2D,
            tex_parameter_i: glTexParameteri,
            viewport: glViewport,
            get_error: glGetError,
        };
        let filter_api = gana_runtime::GlToneMapApi {
            program: material_api,
            gen_vertex_arrays: proc!(
                "glGenVertexArrays",
                unsafe extern "system" fn(i32, *mut u32)
            ),
            delete_vertex_arrays: proc!(
                "glDeleteVertexArrays",
                unsafe extern "system" fn(i32, *const u32)
            ),
            bind_vertex_array: proc!("glBindVertexArray", unsafe extern "system" fn(u32)),
            active_texture: proc!("glActiveTexture", unsafe extern "system" fn(u32)),
            bind_texture: glBindTexture,
            draw_arrays: glDrawArrays,
            is_enabled: glIsEnabled,
            enable: glEnable,
            disable: glDisable,
            get_integer_v: glGetIntegerv,
            get_boolean_v: glGetBooleanv,
            color_mask: glColorMask,
        };
        let probe = std::rc::Rc::new(unsafe {
            gana_runtime::GlReflectionProbe::new(
                hdr_api,
                gana_runtime::ReflectionProbeSettings {
                    center: [0.; 3],
                    half_extents: [10.; 3],
                    face_size: 64,
                    clip: [0.1, 100.],
                },
                64 * 64 * 6 * 24,
                filter_api.into(),
            )?
        });
        probe.capture(
            [128; 2],
            || {
                unsafe {
                    glClearColor(0., 0., 0., 1.);
                    glClear(0x4100);
                }
                Ok(())
            },
            |face, _| {
                let emission = if face == 4 {
                    [1., 0., 0.]
                } else {
                    [0., 0., 1.]
                };
                let source = gana_runtime::RenderSurface {
                    material: Material {
                        emissive: emission,
                        ..plain.material
                    },
                    ..plain
                };
                material_program.bind_frame(&MaterialFrame {
                    light_color: [0.; 3],
                    ambient_color: [0.; 3],
                    environment_reflection: 0.,
                    ..frame
                })?;
                draw.draw_batches(&meshes, &instances, &textured_batches, |_, _, _| {
                    let keys = textures.bind_surface(&textured, source)?;
                    material_program.bind_surface(source, keys)
                })?;
                Ok(())
            },
        )?;
        material_program.set_reflection_probe(Some(probe.clone()))?;
        material_program.bind_frame(&MaterialFrame {
            light_color: [0.; 3],
            ambient_color: [0.; 3],
            environment_reflection: 1.,
            ..frame
        })?;
        unsafe {
            glClear(0x4100);
        }
        draw.draw_batches(&meshes, &instances, &textured_batches, |_, _, _| {
            let keys = textures.bind_surface(&textured, metal)?;
            material_program.bind_surface(metal, keys)
        })?;
        let mut reflected = [0u8; 4];
        unsafe {
            glReadPixels(64, 64, 1, 1, 0x1908, 0x1401, reflected.as_mut_ptr().cast());
        }
        if reflected[0] < 100 || reflected[2] > 30 {
            return Err(format!(
                "Scene reflection probe readback failed: {reflected:?}"
            ));
        }
        let rough_metal = gana_runtime::RenderSurface {
            material: Material {
                roughness: 1.,
                ..metal.material
            },
            ..metal
        };
        unsafe {
            glClear(0x4100);
        }
        draw.draw_batches(&meshes, &instances, &textured_batches, |_, _, _| {
            let keys = textures.bind_surface(&textured, rough_metal)?;
            material_program.bind_surface(rough_metal, keys)
        })?;
        let mut blurred = [0u8; 4];
        unsafe {
            glReadPixels(64, 64, 1, 1, 0x1908, 0x1401, blurred.as_mut_ptr().cast());
        }
        if blurred[0] >= reflected[0] || blurred[2] > 30 {
            return Err(format!(
                "Rough reflection did not filter the face: {reflected:?}, {blurred:?}"
            ));
        }
        // Capture a real scene through the same renderer used by the player.
        let mut probe_scene = Scene::default();
        let mesh_id =
            probe_scene.add_asset(MeshAsset::new("reflector".into(), textured.clone())?)?;
        probe_scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh_id),
            name: "reflector".into(),
            material: Some(Material {
                base_color: [0., 0., 0., 1.],
                emissive: [0., 0., 1.],
                ..Default::default()
            }),
            transform: Transform {
                position: [0., 0., 1.],
                rotation: [0., 180., 0.],
                ..Default::default()
            },
        });
        let mut probe_renderer =
            unsafe { gana_runtime::GlSceneRenderer::new(api, draw_api, 1_000_000, 1_000_000)? };
        probe.capture_scene(
            [128; 2],
            || {
                unsafe {
                    glClearColor(0., 0., 0., 1.);
                    glClear(0x4100);
                }
                Ok(())
            },
            |_| Ok(()),
            gana_runtime::GlReflectionScene {
                scene: &probe_scene,
                renderer: &mut probe_renderer,
                textures: &mut textures,
                program: &material_program,
                max_instances: 100,
            },
        )?;
        material_program.bind_frame(&MaterialFrame {
            light_color: [0.; 3],
            ambient_color: [0.; 3],
            environment_reflection: 1.,
            ..frame
        })?;
        unsafe {
            glClear(0x4100);
        }
        draw.draw_batches(&meshes, &instances, &textured_batches, |_, _, _| {
            let keys = textures.bind_surface(&textured, metal)?;
            material_program.bind_surface(metal, keys)
        })?;
        unsafe {
            glReadPixels(64, 64, 1, 1, 0x1908, 0x1401, reflected.as_mut_ptr().cast());
        }
        if reflected[2] < 100 || reflected[0] > 30 {
            return Err(format!("Rendered scene reflection failed: {reflected:?}"));
        }
        if probe
            .capture([128; 2], || Ok(()), |_, _| Err("capture failed".into()))
            .is_ok()
            || probe.texture().is_some()
        {
            return Err("Failed reflection capture remained available".into());
        }
        material_program.set_reflection_probe(None)?;
        drop(probe);
        let point = gana_core::PointLight {
            position: [0., 0., 2.],
            radius: 5.,
            color: [1., 0., 0.],
            intensity: 10.,
        };
        let spot = gana_core::SpotLight {
            point: gana_core::PointLight {
                color: [0., 0., 1.],
                ..point
            },
            direction: [0., 0., -1.],
            ..Default::default()
        };
        let dark = MaterialFrame {
            light_color: [0.; 3],
            ambient_color: [0.; 3],
            ..frame
        };
        for (points, spots, expect_red, expect_blue) in [
            (vec![point], vec![spot], true, true),
            (
                vec![gana_core::PointLight {
                    radius: 0.5,
                    ..point
                }],
                vec![gana_core::SpotLight {
                    direction: [0., 0., 1.],
                    ..spot
                }],
                false,
                false,
            ),
            (vec![], vec![], false, false),
        ] {
            let local_lights = gana_runtime::MaterialLocalLights::new(&points, &spots)?;
            material_program.bind_frame(&MaterialFrame {
                local_lights,
                ..dark
            })?;
            unsafe {
                glClear(0x4000);
            }
            draw.draw_batches(&meshes, &instances, &textured_batches, |_, _, _| {
                let keys = textures.bind_surface(&textured, plain)?;
                material_program.bind_surface(plain, keys)
            })?;
            let mut pixel = [0u8; 4];
            unsafe {
                glReadPixels(64, 64, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast());
            }
            if (pixel[0] > 30) != expect_red || (pixel[2] > 30) != expect_blue {
                return Err(format!("Local light readback failed: {pixel:?}"));
            }
        }
        let mut vegetation =
            unsafe { GlVegetationRenderer::new(api, draw_api, 1_000_000, 1_000_000)? };
        let vegetation_frame = MaterialFrame {
            view_projection: [
                0.08, 0., 0., 0., 0., 0., 0., 0., 0., 0.08, 0., 0., 0., 0., 0., 1.,
            ],
            eye: [0., -10., 0.],
            light_direction: [0., -1., 0.],
            light_color: [2.; 3],
            ambient_color: [0.2; 3],
            sky_color: [1.; 3],
            ground_color: [1.; 3],
            environment_reflection: 0.,
            cloud_coverage: 0.,
            fog: Default::default(),
            surface_wetness: 0.,
            local_lights: Default::default(),
        };
        unsafe {
            glClear(0x4000);
        }
        let lit_frame = vegetation
            .render_lit(
                &mut session,
                &[[0., 0.]],
                |_, _| 1.,
                &mut textures,
                &material_program,
                &vegetation_frame,
            )?
            .ok_or("Missing lit vegetation")?;
        unsafe {
            glReadPixels(0, 0, 128, 128, 0x1908, 0x1401, pixels.as_mut_ptr().cast());
        }
        if lit_frame.draws.triangles == 0
            || !pixels
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| u16::from(p[1]) > u16::from(p[0]) + 50)
        {
            return Err("No lit vegetation pixels".into());
        }
        let mixed = Mesh::new(
            vec![[-1., -1., 0.], [1., -1., 0.], [0., 1., 0.]],
            vec![[0, 1, 2], [0, 1, 2]],
        )?
        .with_materials(
            vec![
                Material {
                    base_color: [0., 0., 0., 1.],
                    emissive: [1., 0., 0.],
                    ..Default::default()
                },
                Material {
                    base_color: [0., 0., 0., 0.5],
                    emissive: [0., 1., 0.],
                    ..Default::default()
                },
            ],
            vec![0, 1],
        )?;
        let mixed = scene.add_asset(MeshAsset::new("mixed".into(), mixed)?)?;
        let mut ordered =
            unsafe { gana_runtime::GlSceneRenderer::new(api, draw_api, 1_000_000, 1_000_000)? };
        let plan = gana_runtime::plan_render_passes(
            &scene,
            vec![RenderBatch {
                mesh: mixed,
                material: None,
                mirrored: false,
                instances: vec![RenderInstance {
                    object: 1,
                    world: Affine::default(),
                }],
            }],
            frame.eye,
            [0., 0., -1.],
        )?;
        let mut passes = Vec::new();
        unsafe {
            glDisable(0x0BE2);
            glDisable(0x0B71);
            glDepthMask(1);
            glClear(0x4000);
        }
        let dark_frame = MaterialFrame {
            light_color: [0.; 3],
            ambient_color: [0.; 3],
            environment_reflection: 0.,
            ..frame
        };
        let (opaque, transparent) = ordered.render_ordered(
            &scene,
            &plan,
            &mut textures,
            &material_program,
            &dark_frame,
            |pass| {
                passes.push(pass);
                unsafe {
                    match pass {
                        gana_runtime::GlScenePass::Opaque => {
                            glDisable(0x0BE2);
                            glDepthMask(1);
                        }
                        gana_runtime::GlScenePass::Transparent => {
                            glEnable(0x0BE2);
                            glBlendFunc(0x0302, 0x0303);
                            glDepthMask(0);
                        }
                        gana_runtime::GlScenePass::Restore => {
                            glDisable(0x0BE2);
                            glBlendFunc(1, 0);
                            glDepthMask(1);
                        }
                    }
                }
                Ok(())
            },
        )?;
        if opaque.draws.triangles != 1
            || transparent.draws.triangles != 1
            || passes
                != [
                    gana_runtime::GlScenePass::Opaque,
                    gana_runtime::GlScenePass::Transparent,
                    gana_runtime::GlScenePass::Restore,
                ]
        {
            return Err("Ordered scene passes failed".into());
        }
        let mut blended = [0u8; 4];
        unsafe {
            glReadPixels(64, 64, 1, 1, 0x1908, 0x1401, blended.as_mut_ptr().cast());
        }
        if !(90..=170).contains(&blended[0]) || !(90..=170).contains(&blended[1]) || blended[2] > 20
        {
            return Err(format!("Mixed material blending failed: {blended:?}"));
        }
        let capture = gana_runtime::GlTransferCapture::start()?;
        ordered.render_ordered(
            &scene,
            &plan,
            &mut textures,
            &material_program,
            &dark_frame,
            |_| Ok(()),
        )?;
        let repeated = capture.finish();
        if repeated.bytes[gana_runtime::GlTransferKind::Instance as usize] != 0 {
            return Err(format!(
                "Unchanged ordered passes reuploaded instances: {repeated:?}"
            ));
        }
        let mut restored = false;
        let failed = ordered.render_ordered(
            &scene,
            &plan,
            &mut textures,
            &material_program,
            &frame,
            |pass| {
                if pass == gana_runtime::GlScenePass::Opaque {
                    return Err("Test state failure".into());
                }
                if pass == gana_runtime::GlScenePass::Restore {
                    restored = true;
                }
                Ok(())
            },
        );
        if failed.is_ok() || !restored {
            return Err("Ordered scene state was not restored".into());
        }
        ordered.release()?;
        drop(ordered);
        // A translated caster covers the receiver in light space. Compare the
        // same receiver with and without the sampled depth map.
        let shadow_api = gana_runtime::GlShadowApi {
            gen_framebuffers: proc!(
                "glGenFramebuffers",
                unsafe extern "system" fn(i32, *mut u32)
            ),
            delete_framebuffers: proc!(
                "glDeleteFramebuffers",
                unsafe extern "system" fn(i32, *const u32)
            ),
            bind_framebuffer: proc!("glBindFramebuffer", unsafe extern "system" fn(u32, u32)),
            framebuffer_texture_2d: proc!(
                "glFramebufferTexture2D",
                unsafe extern "system" fn(u32, u32, u32, u32, i32)
            ),
            check_framebuffer_status: proc!(
                "glCheckFramebufferStatus",
                unsafe extern "system" fn(u32) -> u32
            ),
            draw_buffer: glDrawBuffer,
            read_buffer: glReadBuffer,
            get_integer: glGetIntegerv,
            get_boolean: glGetBooleanv,
            is_enabled: glIsEnabled,
            enable: glEnable,
            disable: glDisable,
            depth_mask: glDepthMask,
            viewport: glViewport,
            scissor: glScissor,
            clear: glClear,
        };
        let shadow_target =
            unsafe { gana_runtime::GlDirectionalShadow::new(shadow_api, texture_api, 512)? };
        let depth = unsafe { GlMaterialProgram::new_depth(material_api)? };
        let shadow = gana_runtime::DirectionalShadow {
            clip: [
                1., 0., 0., 0., 0., 1., 0., 0., 0., 0., -1., 0., 0., 0., 0., 1.,
            ],
            cascades: None,
        };
        let caster = [RenderBatch {
            instances: vec![RenderInstance {
                object: 1,
                world: Affine::from_transform(&Transform {
                    position: [0., 0., 0.5],
                    ..Default::default()
                }),
            }],
            mesh: 2,
            material: None,
            mirrored: false,
        }];
        let mut tracker = InstanceUploadTracker::default();
        let updates = tracker.update(&caster);
        submit_instance_updates(&mut instances, &pack_instance_updates(&caster, &updates)?)?;
        shadow_target.render(|| {
            depth.bind_frame(&MaterialFrame {
                view_projection: shadow.clip,
                ..frame
            })?;
            if depth
                .bind_virtual_map(
                    gana_runtime::VirtualMaterialMap::Normal,
                    gana_runtime::VirtualTextureInfo {
                        width: 64,
                        height: 64,
                        tile: 32,
                    },
                    3,
                )
                .is_ok()
            {
                return Err("Depth accepted a non-base virtual channel".into());
            }
            draw.draw_batches(&meshes, &instances, &caster, |_, range, material| {
                let surface =
                    gana_runtime::resolve_render_surface(&textured, range.material, material);
                depth.bind_surface(surface, textures.bind_surface(&textured, surface)?)
            })?;
            depth.unbind();
            textures.unbind_surface()
        })?;
        let updates = tracker.update(&textured_batches);
        submit_instance_updates(
            &mut instances,
            &pack_instance_updates(&textured_batches, &updates)?,
        )?;
        shadow_target.bind_sampling();
        let mut samples = [[0u8; 4]; 2];
        for (i, binding) in [None, Some(shadow)].into_iter().enumerate() {
            material_program.set_directional_shadow(binding);
            material_program.bind_frame(&frame)?;
            unsafe {
                glClear(0x4000);
            }
            draw.draw_batches(
                &meshes,
                &instances,
                &textured_batches,
                |_, range, material| {
                    let surface =
                        gana_runtime::resolve_render_surface(&textured, range.material, material);
                    material_program
                        .bind_surface(surface, textures.bind_surface(&textured, surface)?)
                },
            )?;
            unsafe {
                glReadPixels(64, 64, 1, 1, 0x1908, 0x1401, samples[i].as_mut_ptr().cast());
            }
        }
        if samples[0][1] < samples[1][1].saturating_add(30) {
            return Err(format!("Directional shadow readback failed: {samples:?}"));
        }
        // Distinct atlas tiles must be selected by distance without sampling
        // their neighbors. Leave the middle tile clear.
        let updates = tracker.update(&caster);
        submit_instance_updates(&mut instances, &pack_instance_updates(&caster, &updates)?)?;
        let atlas = unsafe {
            gana_runtime::GlDirectionalShadow::new_cascaded(shadow_api, texture_api, 512)?
        };
        atlas.render_tiles(|tile| {
            if tile == 1 {
                return Ok(());
            }
            depth.bind_frame(&MaterialFrame {
                view_projection: shadow.clip,
                ..frame
            })?;
            draw.draw_batches(&meshes, &instances, &caster, |_, range, material| {
                let surface =
                    gana_runtime::resolve_render_surface(&textured, range.material, material);
                depth.bind_surface(surface, textures.bind_surface(&textured, surface)?)
            })?;
            depth.unbind();
            textures.unbind_surface()
        })?;
        atlas.bind_sampling();
        let updates = tracker.update(&textured_batches);
        submit_instance_updates(
            &mut instances,
            &pack_instance_updates(&textured_batches, &updates)?,
        )?;
        let cascades = gana_runtime::DirectionalShadow {
            cascades: Some(gana_runtime::DirectionalShadowCascades {
                clips: [shadow.clip; 3],
                splits: [4., 8., 12.],
            }),
            ..shadow
        };
        let mut cascade_samples = [[[0u8; 4]; 2]; 5];
        for (i, distance) in [3., 3.8, 6., 10., 13.].into_iter().enumerate() {
            let view = MaterialFrame {
                eye: [0., 0., distance],
                ..frame
            };
            for (j, binding) in [None, Some(cascades)].into_iter().enumerate() {
                material_program.set_directional_shadow(binding);
                material_program.bind_frame(&view)?;
                unsafe {
                    glClear(0x4000);
                }
                draw.draw_batches(
                    &meshes,
                    &instances,
                    &textured_batches,
                    |_, range, material| {
                        let surface = gana_runtime::resolve_render_surface(
                            &textured,
                            range.material,
                            material,
                        );
                        material_program
                            .bind_surface(surface, textures.bind_surface(&textured, surface)?)
                    },
                )?;
                unsafe {
                    glReadPixels(
                        64,
                        64,
                        1,
                        1,
                        0x1908,
                        0x1401,
                        cascade_samples[i][j].as_mut_ptr().cast(),
                    );
                }
            }
        }
        if [0, 3]
            .into_iter()
            .any(|i| cascade_samples[i][0][1] < cascade_samples[i][1][1].saturating_add(30))
            || [2, 4]
                .into_iter()
                .any(|i| cascade_samples[i][0][1].abs_diff(cascade_samples[i][1][1]) > 2)
        {
            return Err(format!(
                "Shadow cascade atlas selection failed: {cascade_samples:?}"
            ));
        }
        let blended = cascade_samples[1][1][1];
        let shadowed = cascade_samples[0][1][1];
        if blended <= shadowed + 3 || blended >= cascade_samples[0][0][1].saturating_sub(3) {
            return Err(format!("Shadow cascade blend failed: {cascade_samples:?}"));
        }
        // Clearing one tile must preserve the other tiles and restore scissor state.
        unsafe {
            glScissor(2, 3, 7, 9);
            glEnable(0x0c11);
        }
        atlas.render_selected_tiles(Some(&[true, false, false]), |tile| {
            if tile != 0 {
                return Err("Unexpected shadow tile".into());
            }
            Ok(())
        })?;
        if atlas
            .render_selected_tiles(Some(&[true, false, false]), |_| {
                Err("test draw failure".into())
            })
            .is_ok()
        {
            return Err("Shadow draw failure was swallowed".into());
        }
        let mut scissor = [0; 4];
        unsafe {
            glGetIntegerv(0x0c10, scissor.as_mut_ptr());
        }
        if scissor != [2, 3, 7, 9] || unsafe { glIsEnabled(0x0c11) } == 0 {
            return Err(format!(
                "Shadow scissor state was not restored: {scissor:?}"
            ));
        }
        unsafe {
            glDisable(0x0c11);
        }
        atlas.bind_sampling();
        let mut retained = [[0u8; 4]; 2];
        for (i, distance) in [3., 10.].into_iter().enumerate() {
            material_program.set_directional_shadow(Some(cascades));
            material_program.bind_frame(&MaterialFrame {
                eye: [0., 0., distance],
                ..frame
            })?;
            unsafe {
                glClear(0x4000);
            }
            draw.draw_batches(
                &meshes,
                &instances,
                &textured_batches,
                |_, range, material| {
                    let surface =
                        gana_runtime::resolve_render_surface(&textured, range.material, material);
                    material_program
                        .bind_surface(surface, textures.bind_surface(&textured, surface)?)
                },
            )?;
            unsafe {
                glReadPixels(
                    64,
                    64,
                    1,
                    1,
                    0x1908,
                    0x1401,
                    retained[i].as_mut_ptr().cast(),
                );
            }
        }
        if retained[0][1] < retained[1][1].saturating_add(30) {
            return Err(format!("Partial shadow clear failed: {retained:?}"));
        }
        if atlas
            .render_selected_tiles(Some(&[true]), |_| Ok(()))
            .is_ok()
        {
            return Err("Invalid shadow tile selection was accepted".into());
        }
        if std::env::args().any(|arg| arg == "--shadow-benchmark") {
            // Fixed synthetic geometry and identical projections isolate submission
            // and depth rendering costs. glFinish includes CPU and GPU time.
            let mut batch = caster[0].clone();
            batch.instances = (0..1024)
                .map(|i| RenderInstance {
                    object: i + 1,
                    world: Affine::from_transform(&Transform {
                        position: [
                            (i % 32) as f32 / 16. - 0.96875,
                            (i / 32) as f32 / 16. - 0.96875,
                            0.5,
                        ],
                        scale: [0.025, 0.025, 1.],
                        ..Default::default()
                    }),
                })
                .collect();
            let batches = [batch];
            let updates = tracker.update(&batches);
            submit_instance_updates(&mut instances, &pack_instance_updates(&batches, &updates)?)?;
            let mut times = [Vec::new(), Vec::new()];
            for iteration in 0..12 {
                for mode in if iteration % 2 == 0 { [0, 1] } else { [1, 0] } {
                    let mut render = || {
                        depth.bind_frame(&MaterialFrame {
                            view_projection: shadow.clip,
                            ..frame
                        })?;
                        draw.draw_batches(&meshes, &instances, &batches, |_, range, material| {
                            let surface = gana_runtime::resolve_render_surface(
                                &textured,
                                range.material,
                                material,
                            );
                            depth.bind_surface(surface, textures.bind_surface(&textured, surface)?)
                        })?;
                        depth.unbind();
                        textures.unbind_surface()
                    };
                    unsafe {
                        glFinish();
                    }
                    let start = std::time::Instant::now();
                    if mode == 0 {
                        shadow_target.render(render)?;
                    } else {
                        atlas.render_tiles(|_| render())?;
                    }
                    unsafe {
                        glFinish();
                    }
                    if iteration >= 2 {
                        times[mode].push(start.elapsed().as_secs_f64() * 1000.);
                    }
                }
            }
            for (mode, samples) in times.iter_mut().enumerate() {
                samples.sort_by(f64::total_cmp);
                println!("Synthetic shadow {} tile(s), 1024 instances, synchronized CPU and GPU median {:.3} ms, max {:.3} ms", if mode == 0 { 1 } else { 3 }, samples[5], samples[9]);
            }
            let updates = tracker.update(&textured_batches);
            submit_instance_updates(
                &mut instances,
                &pack_instance_updates(&textured_batches, &updates)?,
            )?;
        }
        material_program.set_directional_shadow(None);
        // Simulation time drives water consistently across draws and long sessions.
        let water_waves = gana_core::WaterWaves::new(vec![gana_core::WaterWave {
            direction: [1., 0.],
            amplitude: 0.15,
            wavelength: 1.,
            speed: 1.,
            phase: 0.,
        }])?;
        let empty_waves = gana_core::WaterWaves::new(vec![])?;
        let water_frame = MaterialFrame {
            eye: [0., 2., 3.],
            light_direction: [0., 1., 1.],
            ..frame
        };
        let mut water_samples = [[0u8; 4]; 5];
        for (i, time) in [0., 0., 0.25, 1e9, 1e9 + 0.25].into_iter().enumerate() {
            material_program.set_water_state(time, &water_waves)?;
            material_program.bind_frame(&water_frame)?;
            unsafe {
                glClear(0x4000);
            }
            draw.draw_batches(
                &meshes,
                &instances,
                &textured_batches,
                |_, range, material| {
                    let surface =
                        gana_runtime::resolve_render_surface(&textured, range.material, material);
                    material_program
                        .bind_surface(surface, textures.bind_surface(&textured, surface)?)?;
                    material_program.bind_water(&empty_waves, 0.)
                },
            )?;
            unsafe {
                glReadPixels(
                    64,
                    64,
                    1,
                    1,
                    0x1908,
                    0x1401,
                    water_samples[i].as_mut_ptr().cast(),
                );
            }
        }
        let difference = |a: [u8; 4], b: [u8; 4]| {
            a.into_iter()
                .zip(b)
                .map(|(x, y)| x.abs_diff(y))
                .max()
                .unwrap()
        };
        if difference(water_samples[0], water_samples[1]) > 1
            || difference(water_samples[0], water_samples[3]) > 2
            || difference(water_samples[2], water_samples[4]) > 2
            || difference(water_samples[0], water_samples[2]) < 3
        {
            return Err(format!(
                "Water simulation phase readback failed: {water_samples:?}"
            ));
        }
        if material_program
            .set_water_state(f64::NAN, &water_waves)
            .is_ok()
        {
            return Err("Invalid water time was accepted".into());
        }
        // The same water pixel must transmit part of the existing framebuffer.
        // This checks the shader's alpha through real blending, independent of
        // whether the window format has an alpha channel.
        material_program.set_water_state(0., &water_waves)?;
        material_program.bind_frame(&water_frame)?;
        let mut transmitted = [[0u8; 4]; 2];
        for (i, background) in [0., 1.].into_iter().enumerate() {
            unsafe {
                glClearColor(background, 0., 0., 1.);
                glClear(0x4000);
                glEnable(0x0be2);
                glBlendFunc(0x0302, 0x0303);
            }
            draw.draw_batches(
                &meshes,
                &instances,
                &textured_batches,
                |_, range, material| {
                    let surface =
                        gana_runtime::resolve_render_surface(&textured, range.material, material);
                    material_program
                        .bind_surface(surface, textures.bind_surface(&textured, surface)?)?;
                    material_program.bind_water(&empty_waves, 0.)
                },
            )?;
            unsafe {
                glReadPixels(
                    64,
                    64,
                    1,
                    1,
                    0x1908,
                    0x1401,
                    transmitted[i].as_mut_ptr().cast(),
                );
            }
        }
        unsafe {
            glDisable(0x0be2);
            glClearColor(0., 0., 0., 1.);
        }
        let red_transmission = i16::from(transmitted[1][0]) - i16::from(transmitted[0][0]);
        if !(20..=200).contains(&red_transmission) {
            return Err(format!(
                "Water transmission readback failed: {transmitted:?}"
            ));
        }
        material_program.clear_water_state();
        let cutout = Mesh::new(
            vec![[-0.6, -0.6, 0.], [0.6, -0.6, 0.], [0., 0.6, 0.]],
            vec![[0, 1, 2]],
        )?
        .with_materials(vec![Material::default()], vec![0])?
        .with_textures(
            vec![[0.; 2]; 3],
            vec![Texture::new(1, 1, vec![0, 255, 0, 0])?],
            vec![Some(0)],
        )?;
        meshes.upload(3, &MeshDrawData::from_mesh(&cutout)?)?;
        let transparent_caster = [RenderBatch {
            mesh: 3,
            material: None,
            mirrored: false,
            instances: vec![RenderInstance {
                object: 1,
                world: Affine::from_transform(&Transform {
                    position: [0., 0., 0.5],
                    ..Default::default()
                }),
            }],
        }];
        let updates = tracker.update(&transparent_caster);
        submit_instance_updates(
            &mut instances,
            &pack_instance_updates(&transparent_caster, &updates)?,
        )?;
        shadow_target.render(|| {
            depth.bind_frame(&MaterialFrame {
                view_projection: shadow.clip,
                ..frame
            })?;
            draw.draw_batches(
                &meshes,
                &instances,
                &transparent_caster,
                |_, range, material| {
                    let surface =
                        gana_runtime::resolve_render_surface(&cutout, range.material, material);
                    depth.bind_surface(surface, textures.bind_surface(&cutout, surface)?)
                },
            )?;
            depth.unbind();
            textures.unbind_surface()
        })?;
        let updates = tracker.update(&textured_batches);
        submit_instance_updates(
            &mut instances,
            &pack_instance_updates(&textured_batches, &updates)?,
        )?;
        shadow_target.bind_sampling();
        material_program.bind_frame(&frame)?;
        unsafe {
            glClear(0x4000);
        }
        draw.draw_batches(
            &meshes,
            &instances,
            &textured_batches,
            |_, range, material| {
                let surface =
                    gana_runtime::resolve_render_surface(&textured, range.material, material);
                material_program.bind_surface(surface, textures.bind_surface(&textured, surface)?)
            },
        )?;
        let mut cutout_sample = [0u8; 4];
        unsafe {
            glReadPixels(
                64,
                64,
                1,
                1,
                0x1908,
                0x1401,
                cutout_sample.as_mut_ptr().cast(),
            );
        }
        if cutout_sample[1].abs_diff(samples[0][1]) > 3 {
            return Err(format!(
                "Transparent caster still shadows receiver: {cutout_sample:?}"
            ));
        }
        material_program.set_directional_shadow(None);
        drop(depth);
        drop(shadow_target);
        vegetation.release()?;
        drop(vegetation);
        material_program.unbind();
        textures.unbind_surface()?;
        drop(material_program);
        water_capture_smoke(api, draw_api, texture_api, material_api)?;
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
