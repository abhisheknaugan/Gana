use crate::{Material, NormalTexture, Scene, SurfaceTextures, Texture};
use std::{
    collections::HashSet,
    sync::{Arc, OnceLock},
};

/// Default section targets for importers that partition geometry.
pub const MAX_VERTICES: usize = 200_000;
pub const MAX_TRIANGLES: usize = 300_000;

/// Static triangle geometry in Gana's coordinate system.
#[derive(Clone, Debug)]
pub struct Mesh {
    vertices: Arc<[[f32; 3]]>,
    triangles: Arc<[[u32; 3]]>,
    geometry_hash: OnceLock<u64>,
    content_hash: OnceLock<u64>,
    bounds: [[f32; 3]; 2],
    shades: OnceLock<Arc<[f32]>>,
    face_normals: Arc<[[f32; 3]]>,
    vertex_normals: Arc<[[f32; 3]]>,
    terrain_grid: Option<crate::terrain::TerrainHeightSnapshot>,
    materials: Vec<Material>,
    triangle_materials: Arc<[u32]>,
    terrain_uniform_slots: bool,
    used_material_slots: Vec<u32>,
    texcoords: Arc<[[f32; 2]]>,
    terrain_uv_layered: Option<bool>,
    textures: Vec<Texture>,
    material_textures: Vec<Option<u32>>,
    normal_textures: Vec<Option<NormalTexture>>,
    metallic_roughness_textures: Vec<Option<u32>>,
    surface_textures: Vec<SurfaceTextures>,
}

/// Retains the immutable inputs used by an indexed vertex buffer.
#[derive(Clone)]
pub struct MeshVertexStream {
    vertices: Arc<[[f32; 3]]>,
    normals: Arc<[[f32; 3]]>,
    uv: Arc<[[f32; 2]]>,
    triangles: Arc<[[u32; 3]]>,
}

impl MeshVertexStream {
    /// Identity is valid while this stream or the originating mesh is alive.
    pub fn identity(&self) -> [usize; 4] {
        [
            self.vertices.as_ptr() as usize,
            self.normals.as_ptr() as usize,
            self.uv.as_ptr() as usize,
            self.triangles.as_ptr() as usize,
        ]
    }
}

// Provenance is a cache hint and does not affect mesh value equality.
impl PartialEq for Mesh {
    fn eq(&self, other: &Self) -> bool {
        self.vertices == other.vertices
            && self.triangles == other.triangles
            && self.bounds == other.bounds
            && self.shades() == other.shades()
            && self.face_normals == other.face_normals
            && self.vertex_normals == other.vertex_normals
            && self.materials == other.materials
            && self.triangle_materials == other.triangle_materials
            && self.used_material_slots == other.used_material_slots
            && self.texcoords == other.texcoords
            && self.textures == other.textures
            && self.material_textures == other.material_textures
            && self.normal_textures == other.normal_textures
            && self.metallic_roughness_textures == other.metallic_roughness_textures
            && self.surface_textures == other.surface_textures
    }
}

impl Mesh {
    pub fn vertex_stream(&self) -> MeshVertexStream {
        MeshVertexStream {
            vertices: self.vertices.clone(),
            normals: self.vertex_normals.clone(),
            uv: self.texcoords.clone(),
            triangles: self.triangles.clone(),
        }
    }

    /// Share geometry and lighting data without retaining the source surface.
    pub(crate) fn geometry_only(&self) -> Self {
        Self {
            vertices: self.vertices.clone(),
            triangles: self.triangles.clone(),
            geometry_hash: self.geometry_hash.clone(),
            content_hash: OnceLock::new(),
            bounds: self.bounds,
            shades: self.shades.clone(),
            face_normals: self.face_normals.clone(),
            vertex_normals: self.vertex_normals.clone(),
            terrain_grid: self.terrain_grid.clone(),
            materials: Vec::new(),
            triangle_materials: Arc::from([]),
            terrain_uniform_slots: false,
            used_material_slots: Vec::new(),
            texcoords: Arc::from([]),
            terrain_uv_layered: None,
            textures: Vec::new(),
            material_textures: Vec::new(),
            normal_textures: Vec::new(),
            metallic_roughness_textures: Vec::new(),
            surface_textures: Vec::new(),
        }
    }

    pub(crate) fn with_terrain_grid(mut self, grid: crate::terrain::TerrainHeightSnapshot) -> Self {
        self.terrain_grid = Some(grid);
        self
    }

    pub(crate) fn matches_terrain_grid(&self, field: &crate::HeightField) -> bool {
        self.terrain_grid
            .as_ref()
            .is_some_and(|grid| grid.matches_field(field))
    }

    pub(crate) fn account_heap(&self, heap: &mut crate::memory::HeapEstimate) {
        fn shared_slice<T>(heap: &mut crate::memory::HeapEstimate, data: &Arc<[T]>) {
            heap.shared(data.as_ptr() as usize, std::mem::size_of_val(&**data));
        }
        shared_slice(heap, &self.vertices);
        shared_slice(heap, &self.triangles);
        if let Some(shades) = self.shades.get() {
            shared_slice(heap, shades);
        }
        shared_slice(heap, &self.face_normals);
        shared_slice(heap, &self.vertex_normals);
        if let Some(grid) = &self.terrain_grid {
            grid.account_heap(heap);
        }
        heap.vec(&self.materials);
        shared_slice(heap, &self.triangle_materials);
        heap.vec(&self.used_material_slots);
        shared_slice(heap, &self.texcoords);
        heap.vec(&self.textures);
        for texture in &self.textures {
            texture.account_heap(heap);
        }
        heap.vec(&self.material_textures);
        heap.vec(&self.normal_textures);
        heap.vec(&self.metallic_roughness_textures);
        heap.vec(&self.surface_textures);
    }

    /// Supply area-weighted normals for vertices without imported normals.
    pub fn smooth_normals(&self) -> Vec<[f32; 3]> {
        let mut normals = vec![[0.; 3]; self.vertices.len()];
        for triangle in self.triangles.iter() {
            let [a, b, c] = triangle.map(|i| self.vertices[i as usize]);
            let u: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
            let v: [f32; 3] = std::array::from_fn(|i| c[i] - a[i]);
            let n = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            for &index in triangle {
                for (axis, value) in n.iter().enumerate() {
                    normals[index as usize][axis] += value;
                }
            }
        }
        for (i, n) in normals.iter_mut().enumerate() {
            if let Some(imported) = self.vertex_normals.get(i).filter(|n| **n != [0.; 3]) {
                *n = *imported;
            } else {
                let length = n.iter().map(|v| v * v).sum::<f32>().sqrt();
                *n = if length.is_finite() && length > 1e-10 {
                    n.map(|v| v / length)
                } else {
                    [0., 1., 0.]
                };
            }
        }
        normals
    }

    /// Build a posed copy while retaining the source surface and material data.
    pub fn deformed(
        &self,
        positions: Vec<[f32; 3]>,
        normals: Vec<[f32; 3]>,
    ) -> Result<Self, String> {
        if positions.len() != self.vertices.len() || normals.len() != positions.len() {
            return Err("Deformed mesh vertex count mismatch".into());
        }
        if !positions.iter().flatten().all(|v| v.is_finite()) {
            return Err("Mesh contains invalid positions or indices".into());
        }
        let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
        for p in &positions {
            for axis in 0..3 {
                bounds[0][axis] = bounds[0][axis].min(p[axis]);
                bounds[1][axis] = bounds[1][axis].max(p[axis]);
            }
        }
        let mut result = self.clone();
        result.vertices = positions.into();
        result.bounds = bounds;
        result.geometry_hash = OnceLock::new();
        result.content_hash = OnceLock::new();
        result.shades = OnceLock::new();
        result.face_normals = Arc::from([]);
        result.terrain_grid = None;
        result.terrain_uv_layered = None;
        result.terrain_uniform_slots = false;
        result.with_vertex_normals(normals)
    }

    pub fn new(vertices: Vec<[f32; 3]>, triangles: Vec<[u32; 3]>) -> Result<Self, String> {
        Self::build(vertices, triangles.into(), None)
    }

    /// Construct a mesh with supplied vertex normals without allocating face normals
    /// when every vertex has a normal. Zero entries retain the face-normal fallback.
    pub fn new_with_vertex_normals(
        vertices: Vec<[f32; 3]>,
        triangles: Vec<[u32; 3]>,
        normals: Vec<[f32; 3]>,
    ) -> Result<Self, String> {
        Self::build(vertices, triangles.into(), Some(normals))
    }

    fn build(
        vertices: Vec<[f32; 3]>,
        triangles: Arc<[[u32; 3]]>,
        normals: Option<Vec<[f32; 3]>>,
    ) -> Result<Self, String> {
        if vertices.is_empty() || triangles.is_empty() || u32::try_from(vertices.len()).is_err() {
            return Err("Mesh is empty or exceeds the 32-bit vertex index range".into());
        }
        if !vertices.iter().flatten().all(|x| x.is_finite())
            || triangles
                .iter()
                .flatten()
                .any(|&i| i as usize >= vertices.len())
        {
            return Err("Mesh contains invalid positions or indices".into());
        }
        let mut bounds = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
        for v in &vertices {
            for a in 0..3 {
                bounds[0][a] = bounds[0][a].min(v[a]);
                bounds[1][a] = bounds[1][a].max(v[a]);
            }
        }
        let needs_faces = normals.as_ref().is_none_or(|n| n.contains(&[0.; 3]));
        let mut shades = Vec::with_capacity(triangles.len());
        let mut face_normals = if needs_faces {
            Vec::with_capacity(triangles.len())
        } else {
            Vec::new()
        };
        for t in triangles.iter() {
            let (shade, normal) = Self::face_shading(&vertices, t, needs_faces);
            if needs_faces {
                face_normals.push(normal);
            }
            shades.push(shade);
        }
        let mesh = Self {
            geometry_hash: OnceLock::from(Self::hash_geometry(&vertices, &triangles)),
            content_hash: OnceLock::new(),
            vertices: vertices.into(),
            triangles,
            bounds,
            shades: OnceLock::from(Arc::<[f32]>::from(shades)),
            face_normals: face_normals.into(),
            vertex_normals: Arc::from([]),
            terrain_grid: None,
            materials: Vec::new(),
            triangle_materials: Arc::from([]),
            terrain_uniform_slots: false,
            used_material_slots: Vec::new(),
            texcoords: Arc::from([]),
            terrain_uv_layered: None,
            textures: Vec::new(),
            material_textures: Vec::new(),
            normal_textures: Vec::new(),
            metallic_roughness_textures: Vec::new(),
            surface_textures: Vec::new(),
        };
        match normals {
            Some(normals) => mesh.with_vertex_normals(normals),
            None => Ok(mesh),
        }
    }

    fn face_shading(
        vertices: &[[f32; 3]],
        triangle: &[u32; 3],
        needs_normal: bool,
    ) -> (f32, [f32; 3]) {
        let [a, b, c] = triangle.map(|i| vertices[i as usize]);
        let u = std::array::from_fn::<_, 3, _>(|i| b[i] - a[i]);
        let v = std::array::from_fn::<_, 3, _>(|i| c[i] - a[i]);
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let length = (n.iter().map(|x| x * x).sum::<f32>()).sqrt();
        if length.is_finite() && length > 1e-10 {
            (
                (0.48 + 0.28 * (n[0] * 0.3 + n[1] * 0.8 + n[2] * 0.5) / length).clamp(0.2, 0.85),
                if needs_normal {
                    n.map(|v| v / length)
                } else {
                    [0.; 3]
                },
            )
        } else {
            (0.48, [0., 1., 0.])
        }
    }
    pub fn with_materials(
        mut self,
        materials: Vec<Material>,
        slots: Vec<u32>,
    ) -> Result<Self, String> {
        if !self.textures.is_empty() {
            return Err("Set material slots before assigning textures".into());
        }
        if materials.is_empty()
            || materials.len() > 4096
            || slots.len() != self.triangles.len()
            || slots.iter().any(|&s| s as usize >= materials.len())
        {
            return Err("Invalid mesh material slots".into());
        }
        for material in &materials {
            material.validate()?;
        }
        let mut used = vec![false; materials.len()];
        for &slot in &slots {
            used[slot as usize] = true;
        }
        self.used_material_slots = used
            .iter()
            .enumerate()
            .filter_map(|(slot, &present)| present.then_some(slot as u32))
            .collect();
        self.content_hash.take();
        self.materials = materials;
        self.triangle_materials = slots.into();
        self.terrain_uniform_slots = false;
        Ok(self)
    }

    /// Assign the single material used by a terrain surface, sharing its slot
    /// layout when the source was generated for the same canonical grid.
    pub(crate) fn with_terrain_material(
        mut self,
        materials: Vec<Material>,
        field: &crate::HeightField,
        source: Option<&Self>,
    ) -> Result<Self, String> {
        if !self.matches_terrain_grid(field) || !self.textures.is_empty() || materials.len() != 1 {
            return Err("Invalid terrain material layout".into());
        }
        materials[0].validate()?;
        let slots =
            match source.filter(|m| m.matches_terrain_grid(field) && m.terrain_uniform_slots) {
                Some(source) => source.triangle_materials.clone(),
                None => vec![0; self.triangles.len()].into(),
            };
        self.content_hash.take();
        self.materials = materials;
        self.triangle_materials = slots;
        self.used_material_slots = vec![0];
        self.terrain_uniform_slots = true;
        Ok(self)
    }
    pub fn materials(&self) -> &[Material] {
        &self.materials
    }
    pub fn with_textures(
        self,
        texcoords: Vec<[f32; 2]>,
        textures: Vec<Texture>,
        material_textures: Vec<Option<u32>>,
    ) -> Result<Self, String> {
        self.with_texture_data(texcoords.into(), textures, material_textures, true)
    }

    fn with_texture_data(
        mut self,
        texcoords: Arc<[[f32; 2]]>,
        textures: Vec<Texture>,
        material_textures: Vec<Option<u32>>,
        validate_uv: bool,
    ) -> Result<Self, String> {
        if texcoords.len() != self.vertices.len()
            || (validate_uv && !texcoords.iter().flatten().all(|v| v.is_finite()))
            || textures.is_empty()
            || textures.len() > 4096
            || material_textures.len() != self.materials.len()
            || material_textures
                .iter()
                .flatten()
                .any(|&i| i as usize >= textures.len())
        {
            return Err("Invalid mesh texture data".into());
        }
        self.content_hash.take();
        self.terrain_uv_layered = None;
        self.texcoords = texcoords;
        self.textures = textures;
        self.material_textures = material_textures;
        self.normal_textures.clear();
        self.metallic_roughness_textures.clear();
        self.surface_textures.clear();
        Ok(self)
    }

    pub(crate) fn with_terrain_uv_layout(mut self, layered: bool) -> Self {
        self.terrain_uv_layered = Some(layered);
        self
    }

    pub(crate) fn can_reuse_terrain_uv(&self, field: &crate::HeightField, layered: bool) -> bool {
        self.matches_terrain_grid(field) && self.terrain_uv_layered == Some(layered)
    }

    pub(crate) fn reuse_terrain_uv(
        self,
        source: &Self,
        field: &crate::HeightField,
        layered: bool,
        textures: Vec<Texture>,
        material_textures: Vec<Option<u32>>,
    ) -> Result<Self, String> {
        if !self.matches_terrain_grid(field) || !source.can_reuse_terrain_uv(field, layered) {
            return Err("Invalid terrain UV source".into());
        }
        self.with_texture_data(source.texcoords.clone(), textures, material_textures, false)
            .map(|mesh| mesh.with_terrain_uv_layout(layered))
    }
    /// glTF linear packed texture, with roughness in green and metallic in blue.
    pub fn with_metallic_roughness_textures(
        mut self,
        slots: Vec<Option<u32>>,
    ) -> Result<Self, String> {
        if self.textures.is_empty()
            || slots.len() != self.materials.len()
            || slots
                .iter()
                .flatten()
                .any(|&i| i as usize >= self.textures.len())
        {
            return Err("Invalid metallic-roughness texture data".into());
        }
        self.content_hash.take();
        self.metallic_roughness_textures = if slots.iter().any(Option::is_some) {
            slots
        } else {
            Vec::new()
        };
        Ok(self)
    }
    pub fn with_surface_textures(mut self, slots: Vec<SurfaceTextures>) -> Result<Self, String> {
        if self.textures.is_empty()
            || slots.len() != self.materials.len()
            || slots.iter().any(|s| {
                s.emissive
                    .is_some_and(|i| i as usize >= self.textures.len())
                    || s.occlusion.is_some_and(|o| {
                        o.texture as usize >= self.textures.len()
                            || !o.strength.is_finite()
                            || !(0.0..=1.0).contains(&o.strength)
                    })
            })
        {
            return Err("Invalid surface texture data".into());
        }
        self.content_hash.take();
        self.surface_textures = if slots.iter().any(|s| *s != SurfaceTextures::default()) {
            slots
        } else {
            Vec::new()
        };
        Ok(self)
    }
    pub fn with_normal_textures(
        mut self,
        normals: Vec<Option<NormalTexture>>,
    ) -> Result<Self, String> {
        if self.textures.is_empty()
            || normals.len() != self.materials.len()
            || normals.iter().flatten().any(|n| {
                n.texture as usize >= self.textures.len()
                    || !n.scale.is_finite()
                    || !(-16.0..=16.0).contains(&n.scale)
            })
        {
            return Err("Invalid normal texture data".into());
        }
        self.content_hash.take();
        self.normal_textures = if normals.iter().any(Option::is_some) {
            normals
        } else {
            Vec::new()
        };
        Ok(self)
    }
    /// Zero entries denote vertices without an imported normal.
    pub fn with_vertex_normals(mut self, normals: Vec<[f32; 3]>) -> Result<Self, String> {
        if normals.len() != self.vertices.len()
            || normals.iter().any(|n| {
                let length_squared = n.iter().map(|v| v * v).sum::<f32>();
                !length_squared.is_finite()
                    || (length_squared != 0.0 && (length_squared - 1.0).abs() > 0.001)
            })
        {
            return Err("Invalid vertex normals".into());
        }
        self.content_hash.take();
        self.terrain_grid = None;
        self.vertex_normals = if normals.iter().any(|n| *n != [0.; 3]) {
            normals
        } else {
            Vec::new()
        }
        .into();
        self.update_face_normals();
        Ok(self)
    }
    fn update_face_normals(&mut self) {
        let needs_faces = self.vertex_normals.is_empty() || self.vertex_normals.contains(&[0.; 3]);
        if needs_faces && !self.face_normals.is_empty() {
            return;
        }
        let faces: Vec<[f32; 3]> = if !needs_faces {
            Vec::new()
        } else {
            self.triangles
                .iter()
                .map(|t| {
                    let [a, b, c] = t.map(|i| self.vertices[i as usize]);
                    let u: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
                    let v: [f32; 3] = std::array::from_fn(|i| c[i] - a[i]);
                    let n = [
                        u[1] * v[2] - u[2] * v[1],
                        u[2] * v[0] - u[0] * v[2],
                        u[0] * v[1] - u[1] * v[0],
                    ];
                    let length = n.iter().map(|x| x * x).sum::<f32>().sqrt();
                    if length.is_finite() && length > 1e-10 {
                        n.map(|v| v / length)
                    } else {
                        [0., 1., 0.]
                    }
                })
                .collect()
        };
        self.face_normals = faces.into();
    }
    pub fn vertex_normals(&self) -> &[[f32; 3]] {
        &self.vertex_normals
    }
    pub fn normal_textures(&self) -> &[Option<NormalTexture>] {
        &self.normal_textures
    }
    pub fn metallic_roughness_textures(&self) -> &[Option<u32>] {
        &self.metallic_roughness_textures
    }
    pub fn surface_textures(&self) -> &[SurfaceTextures] {
        &self.surface_textures
    }
    pub fn texcoords(&self) -> &[[f32; 2]] {
        &self.texcoords
    }
    pub fn textures(&self) -> &[Texture] {
        &self.textures
    }
    pub fn material_textures(&self) -> &[Option<u32>] {
        &self.material_textures
    }
    pub fn triangle_materials(&self) -> &[u32] {
        &self.triangle_materials
    }
    /// Sorted unique explicit material slots referenced by triangles.
    /// An empty slice denotes a mesh without explicit material slots.
    pub fn used_material_slots(&self) -> &[u32] {
        &self.used_material_slots
    }
    pub fn vertices(&self) -> &[[f32; 3]] {
        &self.vertices
    }
    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.triangles
    }
    /// Share immutable topology with consumers that retain index buffers.
    pub fn shared_triangles(&self) -> Arc<[[u32; 3]]> {
        self.triangles.clone()
    }
    pub fn bounds(&self) -> [[f32; 3]; 2] {
        self.bounds
    }
    pub fn shades(&self) -> &[f32] {
        self.shades.get_or_init(|| {
            self.triangles
                .iter()
                .map(|t| Self::face_shading(&self.vertices, t, false).0)
                .collect::<Vec<_>>()
                .into()
        })
    }
    pub fn face_normals(&self) -> &[[f32; 3]] {
        &self.face_normals
    }
    /// Intersect a ray in mesh space. The direction need not be normalized.
    pub fn ray_hit(&self, origin: [f32; 3], direction: [f32; 3]) -> Option<f32> {
        let mut near = 0.0_f32;
        let mut far = f32::INFINITY;
        for a in 0..3 {
            if direction[a].abs() < 1e-12 {
                if origin[a] < self.bounds[0][a] || origin[a] > self.bounds[1][a] {
                    return None;
                }
            } else {
                let x = (self.bounds[0][a] - origin[a]) / direction[a];
                let y = (self.bounds[1][a] - origin[a]) / direction[a];
                near = near.max(x.min(y));
                far = far.min(x.max(y));
                if far < near {
                    return None;
                }
            }
        }
        let sub = |a: [f32; 3], b: [f32; 3]| std::array::from_fn::<_, 3, _>(|i| a[i] - b[i]);
        let cross = |a: [f32; 3], b: [f32; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let dot = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f32>();
        let mut best = f32::INFINITY;
        for t in self.triangles.iter() {
            let [a, b, c] = t.map(|i| self.vertices[i as usize]);
            let e1 = sub(b, a);
            let e2 = sub(c, a);
            let p = cross(direction, e2);
            let det = dot(e1, p);
            if det.abs() < 1e-10 {
                continue;
            }
            let s = sub(origin, a);
            let u = dot(s, p) / det;
            if !(0.0..=1.0).contains(&u) {
                continue;
            }
            let q = cross(s, e1);
            let v = dot(direction, q) / det;
            if v < 0. || u + v > 1. {
                continue;
            }
            let distance = dot(e2, q) / det;
            if distance >= 0. && distance < best {
                best = distance;
            }
        }
        best.is_finite().then_some(best)
    }
    fn hash_geometry(vertices: &[[f32; 3]], triangles: &[[u32; 3]]) -> u64 {
        let mut hash = 0xcbf29ce484222325u64;
        let mut byte = |b: u8| {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        };
        for count in [vertices.len() as u64, triangles.len() as u64] {
            for b in count.to_le_bytes() {
                byte(b);
            }
        }
        for v in vertices {
            for x in v {
                for b in x.to_bits().to_le_bytes() {
                    byte(b);
                }
            }
        }
        for t in triangles {
            for x in t {
                for b in x.to_le_bytes() {
                    byte(b);
                }
            }
        }
        hash
    }

    /// Content hash used for scene-local asset references. Collisions are checked on insertion.
    pub fn content_id(&self) -> u64 {
        *self
            .content_hash
            .get_or_init(|| self.content_id_from_geometry(self.geometry_hash()))
    }

    fn geometry_hash(&self) -> u64 {
        *self
            .geometry_hash
            .get_or_init(|| Self::hash_geometry(&self.vertices, &self.triangles))
    }

    fn content_id_from_geometry(&self, mut hash: u64) -> u64 {
        let mut byte = |b: u8| {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        };
        if !self.materials.is_empty() {
            byte(0xff);
            for b in (self.materials.len() as u64).to_le_bytes() {
                byte(b);
            }
            for material in &self.materials {
                for value in material.factors() {
                    for b in value.to_bits().to_le_bytes() {
                        byte(b);
                    }
                }
                if material.emissive != [0.; 3] {
                    byte(0xfd);
                    for value in material.emissive {
                        for b in value.to_bits().to_le_bytes() {
                            byte(b);
                        }
                    }
                }
            }
            for slot in self.triangle_materials.iter() {
                for b in slot.to_le_bytes() {
                    byte(b);
                }
            }
        }
        if !self.textures.is_empty() {
            byte(0xfe);
            for uv in self.texcoords.iter() {
                for value in uv {
                    for b in value.to_bits().to_le_bytes() {
                        byte(b);
                    }
                }
            }
            for texture in &self.textures {
                for value in [texture.width(), texture.height()] {
                    for b in value.to_le_bytes() {
                        byte(b);
                    }
                }
                for &b in texture.pixels() {
                    byte(b);
                }
            }
            for slot in &self.material_textures {
                for b in slot.unwrap_or(u32::MAX).to_le_bytes() {
                    byte(b);
                }
            }
        }
        if !self.normal_textures.is_empty() {
            byte(0xfd);
            for normal in &self.normal_textures {
                for b in normal.map_or(u32::MAX, |n| n.texture).to_le_bytes() {
                    byte(b);
                }
                for b in normal.map_or(1.0, |n| n.scale).to_bits().to_le_bytes() {
                    byte(b);
                }
            }
        }
        if !self.metallic_roughness_textures.is_empty() {
            byte(0xfb);
            for slot in &self.metallic_roughness_textures {
                for b in slot.unwrap_or(u32::MAX).to_le_bytes() {
                    byte(b);
                }
            }
        }
        if !self.surface_textures.is_empty() {
            byte(0xfa);
            for slot in &self.surface_textures {
                for b in slot.emissive.unwrap_or(u32::MAX).to_le_bytes() {
                    byte(b);
                }
                for b in slot.occlusion.map_or(u32::MAX, |o| o.texture).to_le_bytes() {
                    byte(b);
                }
                for b in slot
                    .occlusion
                    .map_or(1., |o| o.strength)
                    .to_bits()
                    .to_le_bytes()
                {
                    byte(b);
                }
            }
        }
        if !self.vertex_normals.is_empty() {
            byte(0xfc);
            for normal in self.vertex_normals.iter() {
                for value in normal {
                    for b in value.to_bits().to_le_bytes() {
                        byte(b);
                    }
                }
            }
        }
        if hash == 0 {
            1
        } else {
            hash
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshAsset {
    pub id: u64,
    pub name: String,
    pub mesh: Arc<Mesh>,
}

impl MeshAsset {
    pub fn new(name: String, mesh: Mesh) -> Result<Self, String> {
        if name.trim().is_empty() || name.len() > 1024 {
            return Err("Invalid asset name".into());
        }
        Ok(Self {
            id: mesh.content_id(),
            name,
            mesh: Arc::new(mesh),
        })
    }
}

impl Scene {
    pub fn validate_assets(&self) -> Result<(), String> {
        self.validate_sources()?;
        self.validate_lod_chains()?;
        let mut ids = HashSet::new();
        for asset in &self.assets {
            if asset.id != asset.mesh.content_id()
                || !ids.insert(asset.id)
                || asset.name.trim().is_empty()
                || asset.name.len() > 1024
            {
                return Err("Invalid or duplicate mesh asset".into());
            }
        }
        if self
            .objects
            .iter()
            .any(|o| o.mesh.is_some_and(|id| !ids.contains(&id)))
        {
            return Err("Object refers to a missing mesh asset".into());
        }
        Ok(())
    }
    pub fn add_asset(&mut self, asset: MeshAsset) -> Result<u64, String> {
        if let Some(existing) = self.assets.iter().find(|a| a.id == asset.id) {
            if existing.mesh != asset.mesh {
                return Err("Mesh asset ID collision".into());
            }
            return Ok(existing.id);
        }
        if asset.id != asset.mesh.content_id() {
            return Err("Invalid mesh asset ID".into());
        }
        let id = asset.id;
        self.assets.push(asset);
        Ok(id)
    }
    pub fn asset(&self, id: u64) -> Option<&MeshAsset> {
        self.assets.iter().find(|a| a.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deformed_mesh_defers_derived_data_and_matches_a_full_build() {
        let source = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]]).unwrap();
        let positions = vec![[0., 0., 1.], [1., 0., 0.], [0., 1., 0.]];
        for normals in [
            vec![[0., 0., 1.]; 3],
            vec![[0., 0., 1.], [0.; 3], [0., 0., 1.]],
        ] {
            let posed = source.deformed(positions.clone(), normals.clone()).unwrap();
            assert!(posed.geometry_hash.get().is_none());
            assert!(posed.shades.get().is_none());
            assert!(Arc::ptr_eq(
                &source.shared_triangles(),
                &posed.shared_triangles()
            ));
            let rebuilt =
                Mesh::new_with_vertex_normals(positions.clone(), vec![[0, 1, 2]], normals).unwrap();
            assert_eq!(posed.content_id(), rebuilt.content_id());
            assert_eq!(posed.shades(), rebuilt.shades());
            assert_eq!(posed.face_normals(), rebuilt.face_normals());
            assert_eq!(posed.bounds(), rebuilt.bounds());
        }
        assert!(source
            .deformed(vec![[f32::NAN; 3]; 3], vec![[0., 0., 1.]; 3])
            .is_err());
    }

    #[test]
    #[ignore = "manual animated mesh construction benchmark"]
    fn benchmark_deformed_mesh_derived_data() {
        use std::{hint::black_box, time::Instant};
        let source = crate::HeightField::flat(129, 129, 1., 0.)
            .unwrap()
            .to_mesh()
            .unwrap();
        let positions = source.vertices().to_vec();
        let normals = source.vertex_normals().to_vec();
        let start = Instant::now();
        for _ in 0..5 {
            black_box(
                Mesh::new_with_vertex_normals(
                    positions.clone(),
                    source.triangles().to_vec(),
                    normals.clone(),
                )
                .unwrap(),
            );
        }
        let full = start.elapsed();
        let start = Instant::now();
        for _ in 0..5 {
            black_box(source.deformed(positions.clone(), normals.clone()).unwrap());
        }
        eprintln!(
            "129 by 129 mesh, five poses: full {full:?}, deferred {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn vertex_stream_identity_tracks_only_buffer_inputs() {
        let mesh = Mesh::new_with_vertex_normals(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
            vec![[0., 0., 1.]; 3],
        )
        .unwrap();
        let surfaced = mesh
            .clone()
            .with_materials(vec![Material::default()], vec![0])
            .unwrap();
        assert_eq!(
            mesh.vertex_stream().identity(),
            surfaced.vertex_stream().identity()
        );
        let posed = mesh
            .deformed(mesh.vertices().to_vec(), vec![[0., 1., 0.]; 3])
            .unwrap();
        assert_ne!(
            mesh.vertex_stream().identity(),
            posed.vertex_stream().identity()
        );
    }

    #[test]
    fn content_hash_cache_is_invalidated_by_surface_and_normal_edits() {
        fn verify(mesh: &Mesh) {
            assert_eq!(
                mesh.content_id(),
                mesh.content_id_from_geometry(mesh.geometry_hash())
            );
            assert!(mesh.content_hash.get().is_some());
        }
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]]).unwrap();
        verify(&mesh);
        let original_id = mesh.content_id();
        let mesh = mesh
            .with_materials(vec![Material::default()], vec![0])
            .unwrap();
        verify(&mesh);
        let mesh = mesh
            .with_textures(
                vec![[0.; 2]; 3],
                vec![Texture::new(1, 1, vec![255; 4]).unwrap()],
                vec![Some(0)],
            )
            .unwrap();
        verify(&mesh);
        let mesh = mesh
            .with_normal_textures(vec![Some(NormalTexture {
                texture: 0,
                scale: 1.,
            })])
            .unwrap();
        verify(&mesh);
        let mesh = mesh
            .with_metallic_roughness_textures(vec![Some(0)])
            .unwrap();
        verify(&mesh);
        let mesh = mesh
            .with_surface_textures(vec![SurfaceTextures {
                emissive: Some(0),
                ..SurfaceTextures::default()
            }])
            .unwrap();
        verify(&mesh);
        let mesh = mesh.with_vertex_normals(vec![[0., 0., 1.]; 3]).unwrap();
        verify(&mesh);
        assert_ne!(mesh.content_id(), original_id);
        let bare = mesh.geometry_only();
        assert!(bare.content_hash.get().is_none());
        verify(&bare);
        let posed = mesh
            .deformed(mesh.vertices().to_vec(), vec![[0., 1., 0.]; 3])
            .unwrap();
        verify(&posed);
    }

    #[test]
    #[ignore = "manual repeated content identification benchmark"]
    fn benchmark_cached_mesh_content_id() {
        use std::{hint::black_box, time::Instant};
        let mut field = crate::HeightField::flat(257, 257, 1., 0.).unwrap();
        field.paint([0., 0.], 4., 1., 1).unwrap();
        let mesh = field.to_mesh().unwrap();
        let expected = mesh.content_id();
        let start = Instant::now();
        for _ in 0..10 {
            assert_eq!(
                black_box(&mesh).content_id_from_geometry(mesh.geometry_hash()),
                expected
            );
        }
        let full = start.elapsed();
        let start = Instant::now();
        for _ in 0..1_000_000 {
            assert_eq!(black_box(&mesh).content_id(), expected);
        }
        eprintln!(
            "257 by 257 terrain: 10 uncached IDs {full:?}, 1 million cached IDs {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn used_material_slots_track_assignment_and_deformation() {
        let mesh = Mesh::new(
            vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]; 4],
        )
        .unwrap();
        assert!(mesh.used_material_slots().is_empty());
        let mesh = mesh
            .with_materials(vec![Material::default(); 4], vec![3, 1, 3, 1])
            .unwrap();
        assert_eq!(mesh.used_material_slots(), &[1, 3]);
        let posed = mesh
            .deformed(mesh.vertices().to_vec(), vec![[0., 0., 1.]; 3])
            .unwrap();
        assert_eq!(posed.used_material_slots(), &[1, 3]);
        let changed = mesh
            .with_materials(vec![Material::default(); 2], vec![0, 0, 1, 0])
            .unwrap();
        assert_eq!(changed.used_material_slots(), &[0, 1]);
    }

    #[test]
    #[ignore = "synthetic material-slot traversal benchmark"]
    fn benchmark_cached_material_slots() {
        use std::{hint::black_box, time::Instant};
        let mesh = Mesh::new(
            vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]; 100_000],
        )
        .unwrap()
        .with_materials(
            vec![Material::default(); 8],
            (0..100_000).map(|i| i % 8).collect(),
        )
        .unwrap();
        let start = Instant::now();
        for _ in 0..50 {
            let slots: std::collections::BTreeSet<_> = black_box(mesh.triangle_materials())
                .iter()
                .copied()
                .collect();
            black_box(slots);
        }
        let scan = start.elapsed();
        let start = Instant::now();
        for _ in 0..50 {
            black_box(black_box(&mesh).used_material_slots());
        }
        eprintln!(
            "100k triangles, 50 iterations: scan {scan:?}, cached {:?}",
            start.elapsed()
        );
    }
    #[test]
    fn vertex_normals_validate_and_generate_missing_face_normals() {
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        assert!(mesh
            .clone()
            .with_vertex_normals(vec![[2., 0., 0.]; 3])
            .is_err());
        let smooth = mesh
            .clone()
            .with_vertex_normals(vec![[0., 0., 1.]; 3])
            .unwrap();
        assert!(smooth.face_normals().is_empty());
        let mixed = mesh
            .with_vertex_normals(vec![[0., 0., 1.], [0.; 3], [0., 0., 1.]])
            .unwrap();
        assert_eq!(mixed.face_normals(), &[[0., 0., 1.]]);
    }

    #[test]
    fn construction_with_normals_matches_existing_mesh_path() {
        let vertices = vec![[0., 0., 0.], [1., 0., 0.], [0., 0., 1.]];
        let triangles = vec![[0, 2, 1], [0, 0, 0]];
        for normals in [
            vec![[0., 1., 0.]; 3],
            vec![[0., 1., 0.], [0.; 3], [0., 1., 0.]],
            vec![[0.; 3]; 3],
        ] {
            let expected = Mesh::new(vertices.clone(), triangles.clone())
                .unwrap()
                .with_vertex_normals(normals.clone())
                .unwrap();
            let actual =
                Mesh::new_with_vertex_normals(vertices.clone(), triangles.clone(), normals)
                    .unwrap();
            assert_eq!(actual, expected);
        }
        assert!(
            Mesh::new_with_vertex_normals(vertices.clone(), triangles.clone(), vec![]).is_err()
        );
        assert!(Mesh::new_with_vertex_normals(vertices, triangles, vec![[2., 0., 0.]; 3]).is_err());
    }

    #[test]
    fn geometry_hash_preserves_existing_asset_ids() {
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        assert_eq!(mesh.content_id(), 0xa37e0cccee0a7884);
        let surfaced = mesh
            .clone()
            .with_materials(vec![Material::default()], vec![0])
            .unwrap();
        assert_eq!(
            surfaced.content_id(),
            surfaced.content_id_from_geometry(Mesh::hash_geometry(
                surfaced.vertices(),
                surfaced.triangles()
            ))
        );
        assert_eq!(surfaced.geometry_only().content_id(), mesh.content_id());
    }

    #[test]
    fn surface_copies_share_immutable_geometry() {
        let mesh = crate::HeightField::flat(17, 13, 1., 0.)
            .unwrap()
            .to_mesh()
            .unwrap();
        let copy = mesh.geometry_only();
        assert!(Arc::ptr_eq(&mesh.vertices, &copy.vertices));
        assert!(Arc::ptr_eq(&mesh.triangles, &copy.triangles));
        assert!(Arc::ptr_eq(
            mesh.shades.get().unwrap(),
            copy.shades.get().unwrap()
        ));
        assert!(Arc::ptr_eq(&mesh.vertex_normals, &copy.vertex_normals));
        assert!(copy.materials.is_empty());
        assert_eq!(copy.content_id(), mesh.content_id());
        let changed = copy
            .with_vertex_normals(vec![[0., 0., 1.]; mesh.vertices.len()])
            .unwrap();
        assert!(!Arc::ptr_eq(&mesh.vertex_normals, &changed.vertex_normals));
        assert_ne!(mesh.vertex_normals(), changed.vertex_normals());
    }

    #[test]
    #[ignore = "manual terrain geometry copy timing"]
    fn benchmark_shared_terrain_geometry() {
        use std::{hint::black_box, time::Instant};
        let mesh = crate::HeightField::flat(257, 257, 1., 0.)
            .unwrap()
            .to_mesh()
            .unwrap();
        let start = Instant::now();
        let deep = (
            black_box(mesh.vertices()).to_vec(),
            black_box(mesh.triangles()).to_vec(),
            black_box(mesh.shades()).to_vec(),
            black_box(mesh.vertex_normals()).to_vec(),
        );
        let copy_time = start.elapsed();
        let start = Instant::now();
        let shared = black_box(mesh.geometry_only());
        let shared_time = start.elapsed();
        assert_eq!(deep.0, shared.vertices());
        assert_eq!(deep.1, shared.triangles());
        eprintln!("257 by 257 terrain geometry copy {copy_time:?}, shared {shared_time:?}; copied bytes {}", deep.0.len() * 12 + deep.1.len() * 12 + deep.2.len() * 4 + deep.3.len() * 12);
    }

    #[test]
    #[ignore = "manual mesh content hash timing"]
    fn benchmark_cached_geometry_hash() {
        use std::{hint::black_box, time::Instant};
        let field = crate::HeightField::flat(257, 257, 1., 0.).unwrap();
        let mesh = field.to_mesh().unwrap();
        let start = Instant::now();
        for _ in 0..10 {
            black_box(
                mesh.content_id_from_geometry(Mesh::hash_geometry(
                    mesh.vertices(),
                    mesh.triangles(),
                )),
            );
        }
        let full = start.elapsed();
        let start = Instant::now();
        for _ in 0..10 {
            black_box(black_box(&mesh).content_id());
        }
        eprintln!(
            "257 by 257 terrain, 10 debug IDs: full {full:?}, cached {:?}",
            start.elapsed()
        );
    }

    #[test]
    #[ignore = "synthetic smooth mesh construction benchmark"]
    fn benchmark_smooth_mesh_construction() {
        use std::{hint::black_box, time::Instant};
        let width = 512usize;
        let vertices: Vec<_> = (0..width * width)
            .map(|i| [(i % width) as f32, 0., (i / width) as f32])
            .collect();
        let mut triangles = Vec::new();
        for z in 0..width - 1 {
            for x in 0..width - 1 {
                let a = (z * width + x) as u32;
                let c = a + width as u32;
                triangles.extend([[a, c, a + 1], [a + 1, c, c + 1]]);
            }
        }
        let normals = vec![[0., 1., 0.]; vertices.len()];
        let old_inputs = (vertices.clone(), triangles.clone(), normals.clone());
        let start = Instant::now();
        let old = Mesh::new(old_inputs.0, old_inputs.1)
            .unwrap()
            .with_vertex_normals(old_inputs.2)
            .unwrap();
        let old_time = start.elapsed();
        let start = Instant::now();
        let new = Mesh::new_with_vertex_normals(vertices, triangles, normals).unwrap();
        let new_time = start.elapsed();
        assert_eq!(black_box(&old), black_box(&new));
        eprintln!("512 by 512 grid, debug build: previous {old_time:?}, direct {new_time:?}; previous temporary face normals {} bytes", 2 * (width - 1) * (width - 1) * std::mem::size_of::<[f32; 3]>());
    }
    #[test]
    fn validates_and_deduplicates_meshes() {
        assert!(Mesh::new(vec![[0.; 3]], vec![[0, 1, 0]]).is_err());
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let mut scene = Scene::default();
        let a = MeshAsset::new("Triangle".into(), mesh).unwrap();
        let id = scene.add_asset(a.clone()).unwrap();
        assert_eq!(scene.add_asset(a).unwrap(), id);
        assert_eq!(scene.assets.len(), 1);
    }
}
