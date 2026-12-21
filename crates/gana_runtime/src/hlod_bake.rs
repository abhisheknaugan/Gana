use crate::{HlodGroup, HlodTree};
use gana_core::{
    Affine, Material, Mesh, NormalTexture, OcclusionTexture, Scene, SurfaceTextures, MAX_TRIANGLES,
    MAX_VERTICES,
};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HlodBakeReport {
    pub objects: usize,
    pub vertices: usize,
    pub triangles: usize,
}

#[derive(Clone, Copy, PartialEq)]
struct MaterialBindings {
    color: Option<u32>,
    normal: Option<NormalTexture>,
    packed: Option<u32>,
    surface: SurfaceTextures,
}

fn cube() -> Result<Mesh, String> {
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let mut normals = Vec::new();
    for (normal, u, v) in [
        ([1., 0., 0.], [0., 1., 0.], [0., 0., 1.]),
        ([-1., 0., 0.], [0., 0., 1.], [0., 1., 0.]),
        ([0., 1., 0.], [0., 0., 1.], [1., 0., 0.]),
        ([0., -1., 0.], [1., 0., 0.], [0., 0., 1.]),
        ([0., 0., 1.], [1., 0., 0.], [0., 1., 0.]),
        ([0., 0., -1.], [0., 1., 0.], [1., 0., 0.]),
    ] {
        let start = vertices.len() as u32;
        for (x, y) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
            vertices.push(std::array::from_fn(|i| {
                (normal[i] + x * u[i] + y * v[i]) * 0.5
            }));
            normals.push(normal);
        }
        triangles.extend([[start, start + 1, start + 2], [start, start + 2, start + 3]]);
    }
    Mesh::new(vertices, triangles)?.with_vertex_normals(normals)
}

/// Bake the original scene objects in a group and all of its descendants.
/// Child proxy meshes are never substituted, so the result is independent of bake order.
pub fn bake_hlod_hierarchy_proxy(
    scene: &Scene,
    groups: &[HlodGroup],
    group_id: u64,
) -> Result<(Mesh, HlodBakeReport), String> {
    HlodBakePlan::new(scene, groups)?.bake(group_id)
}

/// Validate the hierarchy once for a series of bakes against an immutable scene.
pub struct HlodBakePlan<'a> {
    scene: &'a Scene,
    by_id: BTreeMap<u64, &'a HlodGroup>,
    children: BTreeMap<u64, Vec<u64>>,
}

impl<'a> HlodBakePlan<'a> {
    pub fn new(scene: &'a Scene, groups: &'a [HlodGroup]) -> Result<Self, String> {
        HlodTree::new(scene, groups)?;
        let mut by_id = BTreeMap::new();
        let mut children: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for group in groups {
            by_id.insert(group.id, group);
            if let Some(parent) = group.parent {
                children.entry(parent).or_default().push(group.id);
            }
        }
        Ok(Self {
            scene,
            by_id,
            children,
        })
    }

    pub fn bake(&self, group_id: u64) -> Result<(Mesh, HlodBakeReport), String> {
        let mut combined = (*self.by_id.get(&group_id).ok_or("Missing HLOD group")?).clone();
        combined.objects.clear();
        let mut pending = vec![group_id];
        while let Some(id) = pending.pop() {
            combined.objects.extend_from_slice(&self.by_id[&id].objects);
            if let Some(ids) = self.children.get(&id) {
                pending.extend(ids.iter().copied());
            }
        }
        combined.objects.sort_unstable();
        bake_hlod_proxy(self.scene, &combined)
    }
}

/// Combine a group's static objects in proxy-local space. Child groups must be
/// flattened by the caller if they are to be included in the baked geometry.
pub fn bake_hlod_proxy(scene: &Scene, group: &HlodGroup) -> Result<(Mesh, HlodBakeReport), String> {
    let inverse = Affine::from_transform(&group.transform)
        .inverse()
        .ok_or("Invalid HLOD proxy transform")?;
    let world = scene.world_transforms()?;
    let indices: HashMap<_, _> = scene
        .objects
        .iter()
        .enumerate()
        .map(|(i, o)| (o.id, i))
        .collect();
    let dynamic: HashSet<_> = scene
        .box_colliders
        .iter()
        .filter(|c| c.body.is_some())
        .map(|c| c.object)
        .collect();
    let mut seen = HashSet::new();
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let mut normals = Vec::new();
    let mut uv = Vec::new();
    let mut materials = Vec::new();
    let mut slots = Vec::new();
    let mut textures: Vec<gana_core::Texture> = Vec::new();
    let mut bindings: Vec<MaterialBindings> = Vec::new();
    let builtin = cube()?;
    for &id in &group.objects {
        if !seen.insert(id) || dynamic.contains(&id) {
            return Err("HLOD bake requires unique static objects".into());
        }
        let &index = indices.get(&id).ok_or("Missing HLOD object")?;
        let object = &scene.objects[index];
        if scene.terrains.iter().any(|t| Some(t.mesh) == object.mesh) {
            return Err("Terrain cannot be baked into an HLOD proxy".into());
        }
        let mesh = match object.mesh {
            Some(id) => &*scene.asset(id).ok_or("Missing HLOD source mesh")?.mesh,
            None => &builtin,
        };
        if vertices.len() + mesh.vertices().len() > MAX_VERTICES
            || triangles.len() + mesh.triangles().len() > MAX_TRIANGLES
        {
            return Err("HLOD proxy exceeds mesh size limits".into());
        }
        let transform = inverse.compose(world[index]);
        let normal_transform = transform
            .normal_transform()
            .ok_or("Singular HLOD object transform")?;
        let [a, b, c] = transform.basis;
        let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - b[0] * (a[1] * c[2] - a[2] * c[1])
            + c[0] * (a[1] * b[2] - a[2] * b[1]);
        let offset = vertices.len() as u32;
        vertices.extend(mesh.vertices().iter().map(|&p| transform.point(p)));
        for n in mesh.smooth_normals() {
            let n = normal_transform.vector(n);
            let length = n.iter().map(|v| v * v).sum::<f32>().sqrt();
            if !length.is_finite() || length <= 1e-10 {
                return Err("Invalid transformed HLOD normal".into());
            }
            normals.push(n.map(|v| v / length));
        }
        if mesh.texcoords().is_empty() {
            uv.resize(vertices.len(), [0.; 2]);
        } else {
            uv.extend_from_slice(mesh.texcoords());
        }
        let mut texture_map = Vec::new();
        for texture in mesh.textures() {
            let slot = textures
                .iter()
                .position(|t| t == texture)
                .unwrap_or_else(|| {
                    textures.push(texture.clone());
                    textures.len() - 1
                });
            texture_map.push(slot as u32);
        }
        let count = mesh.materials().len().max(1);
        let mut material_map = Vec::with_capacity(count);
        for i in 0..count {
            let material = object.material.unwrap_or_else(|| {
                mesh.materials()
                    .get(i)
                    .copied()
                    .unwrap_or_else(Material::default)
            });
            let color = mesh
                .material_textures()
                .get(i)
                .copied()
                .flatten()
                .map(|t| texture_map[t as usize]);
            let normal = mesh
                .normal_textures()
                .get(i)
                .copied()
                .flatten()
                .map(|n| NormalTexture {
                    texture: texture_map[n.texture as usize],
                    scale: n.scale,
                });
            let packed = mesh
                .metallic_roughness_textures()
                .get(i)
                .copied()
                .flatten()
                .map(|t| texture_map[t as usize]);
            let surface = mesh.surface_textures().get(i).copied().unwrap_or_default();
            let surface = SurfaceTextures {
                emissive: surface.emissive.map(|t| texture_map[t as usize]),
                occlusion: surface.occlusion.map(|o| OcclusionTexture {
                    texture: texture_map[o.texture as usize],
                    strength: o.strength,
                }),
            };
            let binding = MaterialBindings {
                color,
                normal,
                packed,
                surface,
            };
            let slot = (0..materials.len())
                .find(|&j| materials[j] == material && bindings[j] == binding)
                .unwrap_or_else(|| {
                    materials.push(material);
                    bindings.push(binding);
                    materials.len() - 1
                });
            material_map.push(slot as u32);
        }
        for (i, tri) in mesh.triangles().iter().enumerate() {
            let mut tri = tri.map(|v| v + offset);
            if det < 0. {
                tri.swap(1, 2);
            }
            triangles.push(tri);
            slots.push(
                material_map[mesh.triangle_materials().get(i).copied().unwrap_or(0) as usize],
            );
        }
    }
    if vertices.is_empty() {
        return Err("HLOD group has no objects to bake".into());
    }
    let report = HlodBakeReport {
        objects: seen.len(),
        vertices: vertices.len(),
        triangles: triangles.len(),
    };
    let mut mesh = Mesh::new(vertices, triangles)?
        .with_vertex_normals(normals)?
        .with_materials(materials, slots)?;
    if !textures.is_empty() {
        mesh = mesh
            .with_textures(uv, textures, bindings.iter().map(|b| b.color).collect())?
            .with_normal_textures(bindings.iter().map(|b| b.normal).collect())?
            .with_metallic_roughness_textures(bindings.iter().map(|b| b.packed).collect())?
            .with_surface_textures(bindings.iter().map(|b| b.surface).collect())?;
    }
    Ok((mesh, report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{MeshAsset, SceneObject, Texture, Transform};

    fn object(id: u64, parent: Option<u64>, mesh: Option<u64>) -> SceneObject {
        SceneObject {
            id,
            parent,
            mesh,
            material: None,
            name: format!("Object {id}"),
            transform: Transform::default(),
        }
    }

    fn group(objects: Vec<u64>) -> HlodGroup {
        HlodGroup {
            id: 1,
            parent: None,
            objects,
            proxy_mesh: 1,
            transform: Transform::default(),
            min_distance: 50.,
        }
    }

    #[test]
    fn bakes_hierarchy_in_proxy_space_and_preserves_mirrored_winding() {
        let mut scene = Scene::default();
        let mut root = object(1, None, None);
        root.transform.position = [10., 0., 0.];
        let mut child = object(2, Some(1), None);
        child.transform.position = [2., 0., 0.];
        child.transform.scale = [-1., 2., 1.];
        scene.objects.extend([root, child]);
        let mut group = group(vec![1, 2]);
        group.transform.position = [10., 0., 0.];
        let (mesh, report) = bake_hlod_proxy(&scene, &group).unwrap();
        assert_eq!(report.objects, 2);
        assert_eq!(report.triangles, 24);
        assert_eq!(mesh.bounds(), [[-0.5, -1., -0.5], [2.5, 1., 0.5]]);
        for (face, triangle) in mesh.face_normals().iter().zip(mesh.triangles()) {
            let normal = mesh.vertex_normals()[triangle[0] as usize];
            let dot: f32 = face.iter().zip(normal).map(|(a, b)| a * b).sum();
            assert!(dot > 0.99);
        }
    }

    #[test]
    fn preserves_texture_bindings_and_rejects_invalid_members() {
        let texture = Texture::new(1, 1, vec![255, 0, 0, 255]).unwrap();
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap()
        .with_materials(vec![Material::default()], vec![0])
        .unwrap()
        .with_textures(
            vec![[0., 0.], [1., 0.], [0., 1.]],
            vec![texture.clone()],
            vec![Some(0)],
        )
        .unwrap()
        .with_surface_textures(vec![SurfaceTextures {
            emissive: Some(0),
            occlusion: Some(OcclusionTexture {
                texture: 0,
                strength: 0.4,
            }),
        }])
        .unwrap();
        let mut scene = Scene::default();
        let id = scene
            .add_asset(MeshAsset::new("Source".into(), mesh).unwrap())
            .unwrap();
        scene
            .objects
            .extend([object(1, None, Some(id)), object(2, None, Some(id))]);
        let (result, _) = bake_hlod_proxy(&scene, &group(vec![1, 2])).unwrap();
        assert_eq!(result.textures(), &[texture]);
        assert_eq!(result.material_textures(), &[Some(0)]);
        assert_eq!(
            result.surface_textures(),
            &[SurfaceTextures {
                emissive: Some(0),
                occlusion: Some(OcclusionTexture {
                    texture: 0,
                    strength: 0.4
                }),
            }]
        );
        assert_eq!(result.texcoords().len(), 6);
        assert!(bake_hlod_proxy(&scene, &group(vec![1, 1])).is_err());
        assert!(bake_hlod_proxy(&scene, &group(vec![3])).is_err());
        assert!(bake_hlod_proxy(&scene, &group(vec![])).is_err());
    }

    #[test]
    fn bakes_nested_groups_from_original_objects_independent_of_proxy_order() {
        let mut scene = Scene::default();
        let proxy = scene
            .add_asset(MeshAsset::new("Placeholder".into(), cube().unwrap()).unwrap())
            .unwrap();
        scene.objects.extend([
            object(1, None, None),
            object(2, None, None),
            object(3, None, None),
        ]);
        let mut groups = vec![
            HlodGroup {
                proxy_mesh: proxy,
                min_distance: 100.,
                ..group(vec![1])
            },
            HlodGroup {
                id: 2,
                parent: Some(1),
                proxy_mesh: proxy,
                min_distance: 50.,
                ..group(vec![2])
            },
            HlodGroup {
                id: 3,
                parent: Some(2),
                proxy_mesh: proxy,
                min_distance: 20.,
                ..group(vec![3])
            },
        ];
        let (parent, report) = bake_hlod_hierarchy_proxy(&scene, &groups, 1).unwrap();
        assert_eq!((report.objects, report.triangles), (3, 36));
        assert_eq!(
            bake_hlod_hierarchy_proxy(&scene, &groups, 2)
                .unwrap()
                .1
                .objects,
            2
        );
        assert_eq!(
            bake_hlod_hierarchy_proxy(&scene, &groups, 3)
                .unwrap()
                .1
                .objects,
            1
        );
        groups.reverse();
        assert_eq!(
            bake_hlod_hierarchy_proxy(&scene, &groups, 1).unwrap().0,
            parent
        );
        assert!(bake_hlod_hierarchy_proxy(&scene, &groups, 99).is_err());
        groups[0].parent = Some(99);
        assert!(bake_hlod_hierarchy_proxy(&scene, &groups, 1).is_err());
    }
}
