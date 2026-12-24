//! Instanced indexed drawing using a caller-bound shader.
use crate::{GlInstanceDevice, GlMeshDevice, InstanceBufferKey, MeshDrawRange, RenderBatch};
use gana_core::Material;
use std::{ffi::c_void, marker::PhantomData, rc::Rc};

const ARRAY_BUFFER: u32 = 0x8892;
const ELEMENT_BUFFER: u32 = 0x8893;
const FLOAT: u32 = 0x1406;
const UNSIGNED_INT: u32 = 0x1405;
const TRIANGLES: u32 = 4;
const CW: u32 = 0x0900;
const CCW: u32 = 0x0901;

/// OpenGL 3.3 entry points from the same context as both buffer devices.
#[derive(Clone, Copy)]
pub struct GlDrawApi {
    pub gen_vertex_arrays: unsafe extern "system" fn(i32, *mut u32),
    pub delete_vertex_arrays: unsafe extern "system" fn(i32, *const u32),
    pub bind_vertex_array: unsafe extern "system" fn(u32),
    pub bind_buffer: unsafe extern "system" fn(u32, u32),
    pub vertex_attrib_pointer: unsafe extern "system" fn(u32, i32, u32, u8, i32, *const c_void),
    pub enable_vertex_attrib_array: unsafe extern "system" fn(u32),
    pub vertex_attrib_divisor: unsafe extern "system" fn(u32, u32),
    pub draw_elements_instanced: unsafe extern "system" fn(u32, i32, u32, *const c_void, i32),
    pub front_face: unsafe extern "system" fn(u32),
    pub get_error: unsafe extern "system" fn() -> u32,
}

/// Work actually submitted, including repeated instances across material ranges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlDrawStats {
    pub draw_calls: usize,
    pub submitted_instances: usize,
    pub triangles: usize,
}

/// Reuses a VAO while the mesh and instance buffer names remain unchanged.
/// The caller binds the shader and material before each range. Draw leaves VAO
/// and array buffer unbound and front-face winding counterclockwise.
pub struct GlInstancedDraw {
    api: GlDrawApi,
    vao: u32,
    configured: Option<(u64, u64)>,
    _thread: PhantomData<Rc<()>>,
}

impl GlInstancedDraw {
    /// # Safety
    /// The supplied functions must belong to the context kept current on this
    /// thread for every operation and destruction.
    pub unsafe fn new(api: GlDrawApi) -> Result<Self, String> {
        let mut vao = 0;
        unsafe {
            (api.gen_vertex_arrays)(1, &mut vao);
        }
        if vao == 0 {
            return Err("OpenGL failed to create vertex array".into());
        }
        let error = unsafe { (api.get_error)() };
        if error != 0 {
            unsafe {
                (api.delete_vertex_arrays)(1, &vao);
            }
            return Err(format!("OpenGL vertex array error 0x{error:04x}"));
        }
        Ok(Self {
            api,
            vao,
            configured: None,
            _thread: PhantomData,
        })
    }

    /// Draw all material ranges for the supplied batches. Missing resources and
    /// invalid counts are checked before any callback or draw. A callback or
    /// driver failure may occur after earlier ranges have been submitted.
    pub fn draw_batches(
        &mut self,
        meshes: &GlMeshDevice,
        instances: &GlInstanceDevice,
        batches: &[RenderBatch],
        bind_material: impl FnMut(
            InstanceBufferKey,
            &MeshDrawRange,
            Option<Material>,
        ) -> Result<(), String>,
    ) -> Result<GlDrawStats, String> {
        self.draw_batches_filtered(meshes, instances, batches, |_, _, _| true, bind_material)
    }

    /// Submit only selected material ranges. Instance buffers retain batch order.
    pub fn draw_batches_filtered(
        &mut self,
        meshes: &GlMeshDevice,
        instances: &GlInstanceDevice,
        batches: &[RenderBatch],
        mut include: impl FnMut(InstanceBufferKey, &MeshDrawRange, Option<Material>) -> bool,
        mut bind_material: impl FnMut(
            InstanceBufferKey,
            &MeshDrawRange,
            Option<Material>,
        ) -> Result<(), String>,
    ) -> Result<GlDrawStats, String> {
        let mut commands = Vec::new();
        let mut stats = GlDrawStats::default();
        for (key, batch) in crate::render_batches::keyed_batches(batches) {
            let count = batch.instances.len();
            if count == 0 {
                continue;
            }
            let (_, _, ranges) = meshes.buffers(key.mesh).ok_or("Missing mesh buffers")?;
            let length = instances.length(key).ok_or("Missing instance buffer")?;
            if count > length || count > i32::MAX as usize {
                return Err("Instance draw exceeds buffer or GL limit".into());
            }
            for (index, range) in ranges.iter().enumerate() {
                if range.index_count > i32::MAX as usize {
                    return Err("Index count overflow".into());
                }
                if range.index_count == 0 || !include(key, range, batch.material) {
                    continue;
                }
                stats.draw_calls = stats
                    .draw_calls
                    .checked_add(1)
                    .ok_or("Draw count overflow")?;
                stats.submitted_instances = stats
                    .submitted_instances
                    .checked_add(count)
                    .ok_or("Instance count overflow")?;
                stats.triangles = stats
                    .triangles
                    .checked_add(
                        (range.index_count / 3)
                            .checked_mul(count)
                            .ok_or("Triangle count overflow")?,
                    )
                    .ok_or("Triangle count overflow")?;
                commands.push((key, index, count, batch.material));
            }
        }
        for (key, index, count, material) in commands {
            let (_, _, ranges) = meshes.buffers(key.mesh).ok_or("Missing mesh buffers")?;
            bind_material(key, &ranges[index], material)?;
            self.draw(meshes, instances, key, index, count)?;
        }
        Ok(stats)
    }

    pub fn draw(
        &mut self,
        meshes: &GlMeshDevice,
        instances: &GlInstanceDevice,
        key: InstanceBufferKey,
        range: usize,
        count: usize,
    ) -> Result<(), String> {
        let (vertex, index, ranges) = meshes.buffers(key.mesh).ok_or("Missing mesh buffers")?;
        let range = ranges.get(range).ok_or("Missing mesh draw range")?;
        let instance = instances.buffer(key).ok_or("Missing instance buffer")?;
        let length = instances.length(key).ok_or("Missing instance length")?;
        if count > length {
            return Err("Instance draw exceeds buffer".into());
        }
        let count = i32::try_from(count).map_err(|_| "Instance count overflow")?;
        let indices = i32::try_from(range.index_count).map_err(|_| "Index count overflow")?;
        let offset = range
            .first_index
            .checked_mul(std::mem::size_of::<u32>())
            .ok_or("Index offset overflow")?;
        if count == 0 || indices == 0 {
            return Ok(());
        }
        let error = unsafe { (self.api.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        unsafe {
            (self.api.bind_vertex_array)(self.vao);
        }
        let revisions = (
            meshes.revision(key.mesh).ok_or("Missing mesh revision")?,
            instances.revision(key).ok_or("Missing instance revision")?,
        );
        if self.configured != Some(revisions) {
            unsafe {
                (self.api.bind_buffer)(ARRAY_BUFFER, vertex);
                for (location, size, offset) in [(0, 3, 0), (1, 3, 12), (2, 2, 24)] {
                    (self.api.vertex_attrib_pointer)(
                        location,
                        size,
                        FLOAT,
                        0,
                        32,
                        offset as *const c_void,
                    );
                    (self.api.enable_vertex_attrib_array)(location);
                    (self.api.vertex_attrib_divisor)(location, 0);
                }
                (self.api.bind_buffer)(ELEMENT_BUFFER, index);
                (self.api.bind_buffer)(ARRAY_BUFFER, instance);
                for (location, size, offset) in [
                    (3, 4, 0),
                    (4, 4, 16),
                    (5, 4, 32),
                    (6, 4, 48),
                    (7, 3, 64),
                    (8, 3, 76),
                    (9, 3, 88),
                ] {
                    (self.api.vertex_attrib_pointer)(
                        location,
                        size,
                        FLOAT,
                        0,
                        100,
                        offset as *const c_void,
                    );
                    (self.api.enable_vertex_attrib_array)(location);
                    (self.api.vertex_attrib_divisor)(location, 1);
                }
                (self.api.bind_buffer)(ARRAY_BUFFER, 0);
            }
            let error = unsafe { (self.api.get_error)() };
            if error != 0 {
                self.configured = None;
                unsafe {
                    (self.api.bind_vertex_array)(0);
                }
                return Err(format!("OpenGL vertex layout error 0x{error:04x}"));
            }
            self.configured = Some(revisions);
        }
        unsafe {
            (self.api.front_face)(if key.mirrored { CW } else { CCW });
            (self.api.draw_elements_instanced)(
                TRIANGLES,
                indices,
                UNSIGNED_INT,
                offset as *const c_void,
                count,
            );
            (self.api.front_face)(CCW);
            (self.api.bind_vertex_array)(0);
        }
        let error = unsafe { (self.api.get_error)() };
        if error == 0 {
            Ok(())
        } else {
            Err(format!("OpenGL instanced draw error 0x{error:04x}"))
        }
    }
}

impl Drop for GlInstancedDraw {
    fn drop(&mut self) {
        unsafe {
            (self.api.delete_vertex_arrays)(1, &self.vao);
        }
    }
}
