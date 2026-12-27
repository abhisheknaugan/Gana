//! World-space vegetation density brush, integrated with scene undo snapshots.
use crate::editor::Editor;
use gana_core::VegetationDensityMap;
use std::sync::Arc;

pub fn start(e: &mut Editor, fill: bool) {
    if e.scene.vegetation_profile.is_none() || !crate::terrain_toolbar::visible(e) {
        e.status = "Select a terrain with a vegetation profile first".into();
        return;
    }
    e.terrain_path = None;
    e.terrain_brush = Some(gana_core::Brush {
        mode: gana_core::BrushMode::Raise,
        radius: e.terrain_brush.map_or(3., |b| b.radius),
        strength: 1.,
    });
    e.terrain_paint = None;
    e.vegetation_paint = Some(fill);
    e.status = if fill {
        "Paint vegetation density — drag on terrain, Esc to exit"
    } else {
        "Erase vegetation density — drag on terrain, Esc to exit"
    }
    .into();
}

fn initial_grid(e: &Editor, index: usize, radius: f64) -> Result<VegetationDensityMap, String> {
    let object = e.scene.objects.get(index).ok_or("Select a terrain first")?;
    let asset = object
        .mesh
        .and_then(|id| e.scene.asset(id))
        .ok_or("Select a terrain first")?;
    let world = *e
        .scene
        .world_transforms()?
        .get(index)
        .ok_or("Missing terrain transform")?;
    let [lo, hi] = asset.mesh.bounds();
    let mut min = [f64::INFINITY; 2];
    let mut max = [f64::NEG_INFINITY; 2];
    for x in [lo[0], hi[0]] {
        for y in [lo[1], hi[1]] {
            for z in [lo[2], hi[2]] {
                let p = world.point([x, y, z]);
                for (axis, v) in [p[0], p[2]].into_iter().enumerate() {
                    min[axis] = min[axis].min(f64::from(v));
                    max[axis] = max[axis].max(f64::from(v));
                }
            }
        }
    }
    let spacing = ((max[0] - min[0]).max(max[1] - min[1]) / 1024.).max(1.);
    let padding = radius + spacing * 2.;
    let origin = min.map(|v| v - padding);
    let dims = [0, 1].map(|a| ((max[a] + padding - origin[a]) / spacing).ceil() as usize + 1);
    let count = dims[0]
        .checked_mul(dims[1])
        .filter(|&n| n <= 4_194_304)
        .ok_or("Vegetation density grid exceeds sample limit")?;
    VegetationDensityMap::new(origin, spacing, dims[0], dims[1], vec![255; count])
}

pub fn paint(e: &mut Editor, p: (f32, f32), w: f32, h: f32, checkpoint: bool) -> bool {
    let result = (|| -> Result<Option<VegetationDensityMap>, String> {
        let fill = e.vegetation_paint.ok_or("Vegetation brush is inactive")?;
        let radius = f64::from(
            e.terrain_brush
                .ok_or("Vegetation brush is inactive")?
                .radius,
        );
        let index = e.selected.ok_or("Select a terrain first")?;
        let Some(hit) = e.terrain_hit(p, w, h) else {
            return Ok(None);
        };
        let world = *e
            .scene
            .world_transforms()?
            .get(index)
            .ok_or("Missing terrain transform")?;
        let hit = world.point(hit);
        let center = [f64::from(hit[0]), f64::from(hit[2])];
        let mut map = match &e.scene.vegetation_density {
            Some(map) => (**map).clone(),
            None => initial_grid(e, index, radius)?,
        };
        let (origin, spacing, dims) = map.grid();
        let end = [0, 1].map(|a| origin[a] + (dims[a] - 1) as f64 * spacing);
        if (0..2).any(|a| center[a] - radius < origin[a] || center[a] + radius > end[a]) {
            let margin = radius + spacing * 16.;
            map =
                map.expanded_to_include(center.map(|v| v - margin), center.map(|v| v + margin))?;
        }
        Ok(map
            .paint(center, radius, if fill { 1. } else { 0. }, 0.8)?
            .map(|_| map))
    })();
    match result {
        Ok(Some(map)) => {
            if checkpoint {
                e.checkpoint();
            }
            e.scene.vegetation_density = Some(Arc::new(map));
            e.status = "Vegetation density painted".into();
            true
        }
        Ok(None) => false,
        Err(error) => {
            e.status = error;
            false
        }
    }
}

pub fn clear(e: &mut Editor) {
    if e.scene.vegetation_density.is_some() {
        e.checkpoint();
        e.scene.vegetation_density = None;
        e.status = "Vegetation density reset".into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::V3;

    #[test]
    fn density_brush_paints_saves_and_undoes() {
        let mut e = Editor::default();
        let mesh = gana_core::Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        e.import_asset(gana_core::MeshAsset::new("tree".into(), mesh).unwrap());
        crate::vegetation_fields::add_species(&mut e);
        e.add_terrain();
        e.camera = Editor::default().camera;
        let p = e.camera.project(V3(3., 0., 3.), 800., 600.).unwrap();
        start(&mut e, false);
        assert!(e.sculpt_terrain(p, 800., 600., true));
        let painted = e.scene.vegetation_density.clone().unwrap();
        assert!(painted.scene_sample([3., 3.]) < 1.);
        let text = gana_core::scene_io::encode(&e.scene).unwrap();
        assert_eq!(gana_core::scene_io::decode(&text).unwrap(), e.scene);
        e.undo();
        assert!(e.scene.vegetation_density.is_none());
        e.redo();
        assert_eq!(e.scene.vegetation_density.as_ref(), Some(&painted));
        start(&mut e, true);
        assert!(e.sculpt_terrain(p, 800., 600., true));
        assert!(
            e.scene
                .vegetation_density
                .as_ref()
                .unwrap()
                .scene_sample([3., 3.])
                > painted.scene_sample([3., 3.])
        );
        clear(&mut e);
        assert!(e.scene.vegetation_density.is_none());
        e.undo();
        assert!(e.scene.vegetation_density.is_some());
        let index = e.selected.unwrap();
        e.scene.objects[index].transform.position = [20., 0., -5.];
        e.camera.position = e.camera.position + V3(20., 0., -5.);
        let moved = e.camera.project(V3(23., 0., -2.), 800., 600.).unwrap();
        start(&mut e, false);
        assert!(e.sculpt_terrain(moved, 800., 600., true));
        assert!(
            e.scene
                .vegetation_density
                .as_ref()
                .unwrap()
                .scene_sample([23., -2.])
                < 1.
        );
        e.start_terrain_sculpt(gana_core::BrushMode::Raise);
        assert!(e.vegetation_paint.is_none());
    }
}
