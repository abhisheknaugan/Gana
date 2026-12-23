use crate::{
    scatter_vegetation, Affine, HeightField, Scene, TerrainHit, VegetationInstance,
    VegetationRegion, VegetationSettings, VegetationSpecies, VegetationSurface,
};

struct Surface<'a> {
    id: u64,
    field: &'a HeightField,
    world: Affine,
    inverse: Affine,
    normal: Affine,
}

/// Snapshot of terrain transforms for repeated queries against an immutable scene.
pub struct TerrainSurfaceIndex<'a> {
    surfaces: Vec<Surface<'a>>,
}

impl Scene {
    pub fn terrain_surface_index(&self) -> Result<TerrainSurfaceIndex<'_>, String> {
        let transforms = self.world_transforms()?;
        let mut surfaces = Vec::new();
        for (object, world) in self.objects.iter().zip(transforms) {
            let Some(field) = object.mesh.and_then(|id| self.terrain(id)) else {
                continue;
            };
            let (Some(inverse), Some(normal)) = (world.inverse(), world.normal_transform()) else {
                continue;
            };
            surfaces.push(Surface {
                id: object.id,
                field,
                world,
                inverse,
                normal,
            });
        }
        Ok(TerrainSurfaceIndex { surfaces })
    }
}

impl TerrainSurfaceIndex<'_> {
    pub fn raycast(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        max_distance: f32,
        exclude: Option<u64>,
    ) -> Result<Option<TerrainHit>, String> {
        let length = direction.iter().map(|v| v * v).sum::<f32>().sqrt();
        if !origin.iter().chain(&direction).all(|v| v.is_finite())
            || !length.is_finite()
            || length < 1e-8
            || !max_distance.is_finite()
            || max_distance < 0.
        {
            return Err("Invalid terrain ray".into());
        }
        let direction = direction.map(|v| v / length);
        let mut best: Option<TerrainHit> = None;
        for surface in &self.surfaces {
            if exclude == Some(surface.id) {
                continue;
            }
            let Some(local) = surface.field.raycast(
                surface.inverse.point(origin),
                surface.inverse.vector(direction),
            ) else {
                continue;
            };
            let position = surface.world.point(local);
            let distance = (0..3)
                .map(|i| (position[i] - origin[i]) * direction[i])
                .sum::<f32>();
            if distance < 0.
                || distance > max_distance
                || best.is_some_and(|hit| distance >= hit.distance)
            {
                continue;
            }
            let (width, depth, spacing) = surface.field.dimensions();
            let x = local[0].clamp(
                -((width - 1) as f32) * spacing * 0.5,
                (width - 1) as f32 * spacing * 0.5,
            );
            let z = local[2].clamp(
                -((depth - 1) as f32) * spacing * 0.5,
                (depth - 1) as f32 * spacing * 0.5,
            );
            let Some((_, normal)) = surface.field.surface_at(x, z) else {
                continue;
            };
            let normal = surface.normal.vector(normal);
            let length = normal.iter().map(|v| v * v).sum::<f32>().sqrt();
            if !length.is_finite() || length < 1e-8 {
                continue;
            }
            best = Some(TerrainHit {
                object: surface.id,
                position,
                normal: normal.map(|v| v / length),
                distance,
            });
        }
        Ok(best)
    }

    /// Scatter using vertical terrain rays and a caller-supplied world-space density mask.
    pub fn scatter(
        &self,
        settings: VegetationSettings,
        region: VegetationRegion,
        species: &[VegetationSpecies],
        top: f32,
        bottom: f32,
        mut density: impl FnMut(f64, f64) -> f64,
    ) -> Result<Vec<VegetationInstance>, String> {
        let distance = top - bottom;
        if !top.is_finite() || !bottom.is_finite() || !distance.is_finite() || distance <= 0. {
            return Err("Invalid vegetation ray bounds".into());
        }
        scatter_vegetation(settings, region, species, |x, z| {
            let hit = self.raycast([x as f32, top, z as f32], [0., -1., 0.], distance, None)?;
            Ok(hit.map(|hit| VegetationSurface {
                height: f64::from(hit.position[1]),
                normal: hit.normal.map(f64::from),
                density: density(x, z),
            }))
        })
    }
}
