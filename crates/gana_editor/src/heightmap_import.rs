//! Heightmap preview and transactional tiled import.
use gana_core::{Scene, TiledHeightmap, MAX_TERRAIN_SIDE};
use std::{
    path::Path,
    sync::{mpsc, Arc},
};

pub struct Import {
    source: Arc<[u8]>,
    elevation: Option<Arc<gana_assets::ElevationRaster>>,
    pub name: String,
    pub dimensions: (usize, usize),
    pub options: [String; 4],
    pub task: Option<mpsc::Receiver<Result<Prepared, String>>>,
    pub error: Option<String>,
}

pub struct Prepared {
    pub original: Scene,
    pub scene: Scene,
    pub objects: Vec<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub side: usize,
    pub spacing: f32,
    pub range: [f32; 2],
    pub grid: [usize; 2],
    pub sample_bytes: usize,
    pub mesh_bytes: usize,
}

impl Import {
    pub fn open(path: &Path) -> Result<Self, String> {
        let png = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("png"));
        let pgm = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pgm"));
        let tiff = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("tif") || e.eq_ignore_ascii_case("tiff"));
        let (bytes, elevation, width, depth, spacing, [min, max]) = if tiff {
            let raster = Arc::new(gana_assets::ElevationRaster::open(path)?);
            let map = raster.heightmap()?;
            let (width, depth, spacing) = map.dimensions();
            let range = map.height_range();
            (Vec::new(), Some(raster), width, depth, spacing, range)
        } else {
            if !png && !pgm {
                return Err(
                    "Choose a binary PGM, grayscale PNG or projected elevation GeoTIFF".into(),
                );
            }
            let mut bytes = gana_assets::read_heightmap_source(path, png)?;
            if png {
                bytes = gana_assets::png_heightmap_pgm(&bytes)?;
            }
            let map = TiledHeightmap::decode(&bytes)?;
            let (width, depth, spacing) = map.dimensions();
            let range = map.height_range();
            (bytes, None, width, depth, spacing, range)
        };
        let name: String = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Terrain")
            .chars()
            .filter(|c| !c.is_control())
            .take(100)
            .collect();
        Ok(Self {
            source: bytes.into(),
            elevation,
            name: if name.trim().is_empty() {
                "Terrain".into()
            } else {
                name
            },
            dimensions: (width, depth),
            options: [
                MAX_TERRAIN_SIDE.to_string(),
                spacing.to_string(),
                min.to_string(),
                max.to_string(),
            ],
            task: None,
            error: None,
        })
    }

    pub fn plan(&self) -> Result<Plan, String> {
        let side: usize = self.options[0].parse().map_err(|_| "Invalid tile side")?;
        let number = |i: usize| {
            self.options[i]
                .parse::<f32>()
                .map_err(|_| "Invalid sampling value".to_owned())
        };
        let spacing = number(1)?;
        let range = [number(2)?, number(3)?];
        if !(0.01..=1000.).contains(&spacing)
            || !range.iter().all(|v| v.is_finite() && v.abs() <= 10000.)
            || range[0] >= range[1]
        {
            return Err("Use valid spacing and an increasing height range within ±10000".into());
        }
        let (width, depth) = self.dimensions;
        let grid = TiledHeightmap::grid_for_dimensions(width, depth, side)?;
        let sample_bytes = width
            .checked_add(grid[0] - 1)
            .and_then(|w| {
                depth
                    .checked_add(grid[1] - 1)
                    .and_then(|d| w.checked_mul(d))
            })
            .and_then(|n| n.checked_mul(size_of::<f32>()))
            .ok_or("Terrain sample count overflow")?;
        let vertices = sample_bytes / size_of::<f32>();
        let cells = (width - 1)
            .checked_mul(depth - 1)
            .ok_or("Terrain cell count overflow")?;
        // Base positions, normals and triangle indices. Excludes caches and GPU storage.
        let mesh_bytes = vertices
            .checked_mul(size_of::<[f32; 6]>())
            .and_then(|v| {
                cells
                    .checked_mul(size_of::<[u32; 6]>())
                    .and_then(|c| v.checked_add(c))
            })
            .ok_or("Terrain mesh size overflow")?;
        Ok(Plan {
            side,
            spacing,
            range,
            grid,
            sample_bytes,
            mesh_bytes,
        })
    }

    /// Build off the UI thread. Installation checks the original scene first.
    pub fn start(&mut self, scene: &Scene) -> Result<(), String> {
        if self.task.is_some() {
            return Err("Import already running".into());
        }
        let plan = self.plan()?;
        let source = Arc::clone(&self.source);
        let elevation = self.elevation.clone();
        let name = self.name.clone();
        let original = scene.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("terrain-import".into())
            .spawn(move || {
                let result = (|| {
                    let map = match &elevation {
                        Some(raster) => raster.heightmap()?,
                        None => TiledHeightmap::decode(&source)?,
                    }
                    .with_sampling(Some(plan.spacing), Some(plan.range))?;
                    let mut next = original.clone();
                    let ids = next.append_tiled_heightmap(&name, &map, plan.side)?;
                    Ok(Prepared {
                        original,
                        scene: next,
                        objects: ids,
                    })
                })();
                let _ = tx.send(result);
            })
            .map_err(|e| e.to_string())?;
        self.task = Some(rx);
        self.error = None;
        Ok(())
    }

    pub fn rect(width: i32, height: i32) -> crate::dock::FloatRect {
        let w = 420.min((width - 16).max(1));
        let h = 330.min((height - 16).max(1));
        crate::dock::FloatRect {
            x: (width - w) / 2,
            y: (height - h) / 2,
            width: w,
            height: h,
        }
    }
}

pub const LABELS: [&str; 4] = [
    "Tile side",
    "Sample spacing",
    "Minimum height",
    "Maximum height",
];
pub const FIELD_Y: i32 = 76;
pub const FIELD_STEP: i32 = 32;
pub const IMPORT_Y: i32 = 288;

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Import {
        let mut bytes = b"P5\n4 3\n255\n".to_vec();
        bytes.extend(0..12);
        Import {
            source: bytes.into(),
            elevation: None,
            name: "Ground".into(),
            dimensions: (4, 3),
            options: ["3".into(), "2".into(), "-10".into(), "10".into()],
            task: None,
            error: None,
        }
    }

    #[test]
    fn preview_and_background_import_agree() {
        let mut import = fixture();
        let plan = import.plan().unwrap();
        assert_eq!(plan.grid, [2, 1]);
        assert_eq!(plan.sample_bytes, 5 * 3 * 4);
        let scene = Scene::default();
        import.start(&scene).unwrap();
        let Prepared {
            original,
            scene: next,
            objects: ids,
        } = import.task.take().unwrap().recv().unwrap().unwrap();
        assert_eq!(original, scene);
        assert_eq!(ids.len(), 2);
        assert_eq!(next.terrains.len(), 2);
        assert!(scene.terrains.is_empty());
    }

    #[test]
    fn projected_geotiff_import_preserves_elevations() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/elevation-test.tif");
        let mut import = Import::open(&path).unwrap();
        assert_eq!(import.dimensions, (2, 2));
        assert_eq!(import.plan().unwrap().spacing, 2.5);
        import.start(&Scene::default()).unwrap();
        let prepared = import.task.take().unwrap().recv().unwrap().unwrap();
        assert_eq!(
            prepared.scene.terrains[0].field.heights(),
            &[-3., 0., 1.25, 80.125]
        );
    }
    #[test]
    fn invalid_options_do_not_start_import() {
        let mut import = fixture();
        import.options[0] = "1".into();
        assert!(import.start(&Scene::default()).is_err());
        import.options[0] = "3".into();
        import.options[1] = "NaN".into();
        assert!(import.plan().is_err());
        import.options[1] = "1".into();
        import.options[2] = "20".into();
        assert!(import.plan().is_err());
        assert!(import.task.is_none());
    }

    #[test]
    fn imported_tiles_keep_collision_after_seam_sculpt_and_reload() {
        let mut import = fixture();
        import.start(&Scene::default()).unwrap();
        let Prepared {
            mut scene,
            objects: ids,
            ..
        } = import.task.take().unwrap().recv().unwrap().unwrap();
        let height = |scene: &Scene, x: f32| {
            gana_runtime::TerrainCollision::new(scene)
                .unwrap()
                .raycast([x, 50., 0.], [0., -1., 0.], 100., None)
                .unwrap()
                .unwrap()
                .position[1]
        };
        let before = [height(&scene, 0.5), height(&scene, 1.5)];
        let result = scene
            .sculpt_terrain_tiles(
                &ids,
                [1., 0.],
                gana_core::Brush {
                    mode: gana_core::BrushMode::Raise,
                    radius: 3.,
                    strength: 2.,
                },
            )
            .unwrap();
        assert_eq!(result.changed_objects.len(), 2);
        assert_eq!(
            scene
                .inspect_terrain_seams(&ids)
                .unwrap()
                .mismatched_samples,
            0
        );
        let loaded =
            gana_core::scene_io::decode(&gana_core::scene_io::encode(&scene).unwrap()).unwrap();
        for (x, old) in [0.5, 1.5].into_iter().zip(before) {
            let edited = height(&scene, x);
            assert!(edited > old);
            assert!((height(&loaded, x) - edited).abs() < 0.001);
        }
    }
}
