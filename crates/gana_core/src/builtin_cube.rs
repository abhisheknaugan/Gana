//! Shared geometry for scene objects without an explicit mesh.
const P: [[f32; 3]; 8] = [
    [-0.5, -0.5, -0.5],
    [0.5, -0.5, -0.5],
    [0.5, 0.5, -0.5],
    [-0.5, 0.5, -0.5],
    [-0.5, -0.5, 0.5],
    [0.5, -0.5, 0.5],
    [0.5, 0.5, 0.5],
    [-0.5, 0.5, 0.5],
];
const FACES: [[usize; 4]; 6] = [
    [0, 1, 2, 3],
    [4, 5, 6, 7],
    [0, 4, 7, 3],
    [1, 5, 6, 2],
    [3, 2, 6, 7],
    [0, 1, 5, 4],
];
// The same face normals as the individual built-in cube path.
pub fn builtin_cube_asset() -> &'static crate::MeshAsset {
    static CUBE: std::sync::OnceLock<crate::MeshAsset> = std::sync::OnceLock::new();
    CUBE.get_or_init(|| {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        let mut vertex_normals = Vec::new();
        let samples = [0., 0.01, 0.025, 0.975, 0.99, 1.];
        let radius = 0.025_f32;
        for face in FACES {
            let start = vertices.len() as u32;
            for v in samples {
                for u in samples {
                    let raw: [f32; 3] = std::array::from_fn(|axis| {
                        let top = P[face[0]][axis] * (1. - u) + P[face[1]][axis] * u;
                        let bottom = P[face[3]][axis] * (1. - u) + P[face[2]][axis] * u;
                        top * (1. - v) + bottom * v
                    });
                    let inner = raw.map(|n| n.clamp(-0.5 + radius, 0.5 - radius));
                    let delta: [f32; 3] = std::array::from_fn(|i| raw[i] - inner[i]);
                    let length = delta.iter().map(|n| n * n).sum::<f32>().sqrt();
                    let normal = delta.map(|n| n / length);
                    vertices.push(std::array::from_fn(|i| inner[i] + normal[i] * radius));
                    vertex_normals.push(normal);
                }
            }
            for row in 0..5 {
                for col in 0..5 {
                    let a = start + row * 6 + col;
                    triangles.extend([[a, a + 1, a + 7], [a, a + 7, a + 6]]);
                }
            }
        }
        let mesh = crate::Mesh::new(vertices, triangles)
            .and_then(|mesh| mesh.with_vertex_normals(vertex_normals))
            .expect("valid built-in cube");
        crate::MeshAsset::new("Built-in cube".into(), mesh).expect("valid cube asset")
    })
}

impl crate::Scene {
    /// Resolve implicit cubes for renderers that require explicit mesh IDs.
    pub fn with_builtin_cube_meshes(&self) -> std::borrow::Cow<'_, Self> {
        if !self.objects.iter().any(|object| object.mesh.is_none()) {
            return std::borrow::Cow::Borrowed(self);
        }
        let cube = builtin_cube_asset();
        let mut scene = self.clone();
        if scene.asset(cube.id).is_none() {
            scene.assets.push(cube.clone());
        }
        for object in &mut scene.objects {
            if object.mesh.is_none() {
                object.mesh = Some(cube.id);
            }
        }
        std::borrow::Cow::Owned(scene)
    }
}
