use crate::{Affine, Mesh};

#[derive(Clone, Debug)]
pub struct DecalGeometry {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uv: Vec<[f32; 2]>,
    pub triangles: Vec<[u32; 3]>,
}

#[derive(Clone, Copy)]
struct Vertex {
    local: [f32; 3],
    world: [f32; 3],
    normal: [f32; 3],
}
fn lerp(a: Vertex, b: Vertex, t: f32) -> Vertex {
    let mix = |x: [f32; 3], y: [f32; 3]| std::array::from_fn(|i| x[i] * (1. - t) + y[i] * t);
    Vertex {
        local: mix(a.local, b.local),
        world: mix(a.world, b.world),
        normal: mix(a.normal, b.normal),
    }
}

/// Clip mesh triangles against a projector box. The projection direction is local -Z.
/// Output is in world space with UVs in [0, 1].
pub fn project_decal(
    mesh: &Mesh,
    world: Affine,
    projector: Affine,
    half_size: [f32; 3],
    min_facing: f32,
    triangle_limit: usize,
) -> Result<DecalGeometry, String> {
    if half_size.iter().any(|v| !v.is_finite() || *v <= 0.)
        || !min_facing.is_finite()
        || !(-1. ..=1.).contains(&min_facing)
        || triangle_limit == 0
        || triangle_limit > 1_000_000
    {
        return Err("Invalid decal projector".into());
    }
    let inverse = projector.inverse().ok_or("Singular decal projector")?;
    let normals = world.normal_transform().ok_or("Singular decal source")?;
    let direction = projector.vector([0., 0., 1.]);
    let unit = |v: [f32; 3]| -> Option<[f32; 3]> {
        let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        (length.is_finite() && length > 1e-8).then(|| v.map(|x| x / length))
    };
    let facing = unit(direction).ok_or("Invalid projector direction")?;
    let source_normals = mesh.smooth_normals();
    let mut out = DecalGeometry {
        positions: Vec::new(),
        normals: Vec::new(),
        uv: Vec::new(),
        triangles: Vec::new(),
    };
    for triangle in mesh.triangles() {
        let mut polygon = Vec::with_capacity(9);
        for &index in triangle {
            let index = index as usize;
            let p = world.point(mesh.vertices()[index]);
            let n = unit(normals.vector(source_normals[index])).ok_or("Invalid decal normal")?;
            polygon.push(Vertex {
                local: inverse.point(p),
                world: p,
                normal: n,
            });
        }
        let average: [f32; 3] = std::array::from_fn(|i| polygon.iter().map(|v| v.normal[i]).sum());
        let Some(average) = unit(average) else {
            continue;
        };
        if average.iter().zip(facing).map(|(a, b)| a * b).sum::<f32>() < min_facing {
            continue;
        }
        for axis in 0..3 {
            for sign in [-1., 1.] {
                if polygon.is_empty() {
                    break;
                }
                let mut clipped = Vec::with_capacity(9);
                let mut a = *polygon.last().unwrap();
                let mut da = half_size[axis] - sign * a.local[axis];
                for &b in &polygon {
                    let db = half_size[axis] - sign * b.local[axis];
                    if (da >= 0.) != (db >= 0.) {
                        clipped.push(lerp(a, b, da / (da - db)));
                    }
                    if db >= 0. {
                        clipped.push(b);
                    }
                    a = b;
                    da = db;
                }
                polygon = clipped;
            }
        }
        if polygon.len() < 3 {
            continue;
        }
        if out.triangles.len() + polygon.len() - 2 > triangle_limit {
            return Err("Decal triangle limit exceeded".into());
        }
        let first =
            u32::try_from(out.positions.len()).map_err(|_| "Decal vertex limit exceeded")?;
        for v in &polygon {
            if !v.world.iter().chain(&v.local).all(|x| x.is_finite()) {
                return Err("Decal transform overflow".into());
            }
            out.positions.push(v.world);
            out.normals.push(unit(v.normal).unwrap_or([0., 0., 1.]));
            out.uv.push([
                v.local[0] / (2. * half_size[0]) + 0.5,
                v.local[1] / (2. * half_size[1]) + 0.5,
            ]);
        }
        for i in 1..polygon.len() - 1 {
            out.triangles
                .push([first, first + i as u32, first + i as u32 + 1]);
        }
    }
    Ok(out)
}

/// Settings for baking a projector onto a source mesh in source-local coordinates.
#[derive(Clone, Debug)]
pub struct DecalBakeSettings {
    pub projector: Affine,
    pub half_size: [f32; 3],
    pub min_facing: f32,
    pub surface_offset: f32,
    pub triangle_limit: usize,
    pub material: crate::Material,
    pub texture: Option<crate::Texture>,
}

/// Bake a local-space decal mesh that can be parented to the source object.
pub fn bake_decal(source: &Mesh, settings: &DecalBakeSettings) -> Result<Mesh, String> {
    bake_decal_transformed(source, Affine::default(), settings)
}

/// Project in world space and return a mesh in the source object's local space.
pub fn bake_decal_transformed(
    source: &Mesh,
    world: Affine,
    settings: &DecalBakeSettings,
) -> Result<Mesh, String> {
    let inverse = world.inverse().ok_or("Singular decal source")?;
    let local_normals = inverse.normal_transform().ok_or("Singular decal source")?;
    if !settings.surface_offset.is_finite() || !(0. ..=0.1).contains(&settings.surface_offset) {
        return Err("Invalid decal surface offset".into());
    }
    settings.material.validate()?;
    let geometry = project_decal(
        source,
        world,
        settings.projector,
        settings.half_size,
        settings.min_facing,
        settings.triangle_limit,
    )?;
    if geometry.triangles.is_empty() {
        return Err("Decal does not overlap a facing surface".into());
    }
    let positions = geometry
        .positions
        .into_iter()
        .zip(&geometry.normals)
        .map(|(p, n)| {
            inverse.point(std::array::from_fn(|i| {
                p[i] + n[i] * settings.surface_offset
            }))
        })
        .collect();
    let normals = geometry
        .normals
        .into_iter()
        .map(|n| {
            let n = local_normals.vector(n);
            let length = n.iter().map(|v| v * v).sum::<f32>().sqrt();
            if !length.is_finite() || length <= 1e-8 {
                return Err("Invalid decal normal".to_string());
            }
            Ok(n.map(|v| v / length))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let slots = vec![0; geometry.triangles.len()];
    let mesh = Mesh::new(positions, geometry.triangles)?
        .with_vertex_normals(normals)?
        .with_materials(vec![settings.material], slots)?;
    // Mesh UVs are stored with texture bindings. White preserves the material factor.
    let texture = match &settings.texture {
        Some(texture) => texture.clone(),
        None => crate::Texture::new(1, 1, vec![255; 4])?,
    };
    mesh.with_textures(geometry.uv, vec![texture], vec![Some(0)])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn baked_decal_preserves_uvs_material_and_texture() {
        let source = Mesh::new(
            vec![[-2., -2., 0.], [2., -2., 0.], [0., 2., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let texture = crate::Texture::new(1, 1, vec![255, 0, 0, 255]).unwrap();
        let mut settings = DecalBakeSettings {
            projector: Affine::default(),
            half_size: [0.5, 0.5, 1.],
            min_facing: 0.5,
            surface_offset: 0.001,
            triangle_limit: 20,
            material: crate::Material::default(),
            texture: Some(texture.clone()),
        };
        let baked = bake_decal(&source, &settings).unwrap();
        assert!(!baked.triangles().is_empty());
        assert_eq!(baked.textures(), &[texture]);
        assert_eq!(baked.texcoords().len(), baked.vertices().len());
        assert!(baked.vertices().iter().all(|v| (v[2] - 0.001).abs() < 1e-6));
        settings.texture = None;
        let white = bake_decal(&source, &settings).unwrap();
        let mut scene = crate::Scene::default();
        scene
            .add_asset(crate::MeshAsset::new("Decal".into(), white).unwrap())
            .unwrap();
        assert_eq!(
            crate::scene_io::decode(&crate::scene_io::encode(&scene).unwrap()).unwrap(),
            scene
        );
        settings.projector.translation = [20., 0., 0.];
        assert!(bake_decal(&source, &settings).is_err());
        settings.surface_offset = f32::NAN;
        assert!(bake_decal(&source, &settings).is_err());
    }

    #[test]
    fn world_projection_bakes_back_to_scaled_source_space() {
        let source = Mesh::new(
            vec![[-1., -1., 0.], [1., -1., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let world = Affine::from_transform(&crate::Transform {
            position: [4., 2., 3.],
            scale: [2., 3., 0.5],
            ..Default::default()
        });
        let settings = DecalBakeSettings {
            projector: Affine {
                translation: [4., 2., 3.],
                ..Default::default()
            },
            half_size: [0.5, 0.5, 1.],
            min_facing: 0.5,
            surface_offset: 0.01,
            triangle_limit: 20,
            material: Default::default(),
            texture: None,
        };
        let baked = bake_decal_transformed(&source, world, &settings).unwrap();
        for p in baked.vertices() {
            let p = world.point(*p);
            assert!((p[2] - 3.01).abs() < 1e-5);
            assert!((p[0] - 4.).abs() <= 0.5001);
        }
        assert!(bake_decal_transformed(
            &source,
            Affine {
                basis: [[0.; 3]; 3],
                ..Default::default()
            },
            &settings
        )
        .is_err());
    }

    #[test]
    fn clips_projected_triangles_to_uv_bounds() {
        let mesh = Mesh::new(
            vec![[-2., -2., 0.], [2., -2., 0.], [0., 2., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let decal = project_decal(
            &mesh,
            Affine::default(),
            Affine::default(),
            [0.5, 0.5, 1.],
            0.5,
            20,
        )
        .unwrap();
        assert!(!decal.triangles.is_empty());
        assert!(decal
            .uv
            .iter()
            .flatten()
            .all(|v| (-1e-5..=1.00001).contains(v)));
        assert!(project_decal(
            &mesh,
            Affine::default(),
            Affine::default(),
            [0.5, 0.5, 1.],
            0.5,
            1
        )
        .is_err());
    }
}
