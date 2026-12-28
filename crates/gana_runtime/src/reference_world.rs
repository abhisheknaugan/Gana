//! Deterministic, redistributable world fixture for streaming qualification.
use gana_core::{
    AudioClip, AudioEmitter, BoxCollider, HeightField, Material, Mesh, MeshAsset, PlayerStart,
    Scene, SceneAudioClip, SceneObject, TerrainAsset, TerrainNoise, Transform, VegetationLod,
    VegetationMeshBinding, VegetationProfile, VegetationSettings, VegetationSpecies,
};
use json::JsonValue;

const TILE: f32 = 1000.;
const SIDE: usize = 33;

/// A ten-tile side covers the V1 target of 10 km by 10 km.
#[derive(Clone, Copy, Debug)]
pub struct ReferenceWorldSpec {
    pub tiles_per_side: u32,
    pub seed: u64,
}

impl Default for ReferenceWorldSpec {
    fn default() -> Self {
        Self {
            tiles_per_side: 10,
            seed: 42,
        }
    }
}

impl ReferenceWorldSpec {
    fn validate(self) -> Result<(), String> {
        if !(1..=10).contains(&self.tiles_per_side) {
            return Err("Reference world must have 1 to 10 tiles per side".into());
        }
        Ok(())
    }
}

fn tile_id(x: u32, z: u32, side: u32) -> u64 {
    1 + 2 * (u64::from(z) * u64::from(side) + u64::from(x))
}

fn tree_mesh() -> Result<Mesh, String> {
    let vertices = vec![
        [-0.18, 0., -0.18],
        [0.18, 0., -0.18],
        [0.18, 0., 0.18],
        [-0.18, 0., 0.18],
        [-0.18, 3., -0.18],
        [0.18, 3., -0.18],
        [0.18, 3., 0.18],
        [-0.18, 3., 0.18],
        [-2., 2., -2.],
        [2., 2., -2.],
        [2., 2., 2.],
        [-2., 2., 2.],
        [0., 8., 0.],
    ];
    let triangles = vec![
        [0, 4, 1],
        [1, 4, 5],
        [1, 5, 2],
        [2, 5, 6],
        [2, 6, 3],
        [3, 6, 7],
        [3, 7, 0],
        [0, 7, 4],
        [8, 12, 9],
        [9, 12, 10],
        [10, 12, 11],
        [11, 12, 8],
    ];
    Mesh::new(vertices, triangles)?.with_materials(
        vec![
            Material {
                base_color: [0.19, 0.09, 0.035, 1.],
                ..Default::default()
            },
            Material {
                base_color: [0.055, 0.19, 0.075, 1.],
                ..Default::default()
            },
        ],
        [vec![0; 8], vec![1; 4]].concat(),
    )
}

/// Build an original test landscape with aligned heightfields, water, vegetation,
/// a collision platform and a looping spatial beacon. It is a qualification
/// fixture and does not represent the finished cinematic showcase.
pub fn reference_world(spec: ReferenceWorldSpec) -> Result<Scene, String> {
    build_world(spec, false)
}

/// Alpine showcase with a glacial basin and continuous multiscale ridges.
pub fn alpine_showcase(spec: ReferenceWorldSpec) -> Result<Scene, String> {
    build_world(spec, true)
}

fn build_world(spec: ReferenceWorldSpec, alpine: bool) -> Result<Scene, String> {
    spec.validate()?;
    let mut scene = Scene::default();
    let extent = f64::from(spec.tiles_per_side) * f64::from(TILE);
    let basin = [extent * 0.5, extent * 0.53];
    let spawn = if alpine {
        [extent * 0.5, extent * 0.20]
    } else {
        [500., 500.]
    };
    if alpine {
        scene.lighting.environment.background = true;
        scene.lighting.direction = [-0.45, 0.65, 0.4];
        scene.lighting.fog = gana_core::FogSettings {
            density: 0.00012,
            falloff: 0.002,
            ..Default::default()
        };
        scene.lighting.cloud_coverage = 0.56;
    }
    let water = scene.add_asset(MeshAsset::new(
        "Lake surface".into(),
        gana_core::water_mesh()?,
    )?)?;
    let tree = scene.add_asset(MeshAsset::new("Conifer".into(), tree_mesh()?)?)?;
    scene.vegetation_profile = Some(VegetationProfile::new(
        VegetationSettings {
            spacing: 14.,
            density: 0.8,
            max_slope_degrees: 32.,
            seed: spec.seed,
        },
        vec![VegetationSpecies {
            id: 1,
            weight: 1.,
            scale: [0.7, 1.4],
        }],
        VegetationLod::new(80., 180., 350., 0.35, spec.seed)?,
    )?);
    scene.vegetation_mesh_bindings.push(VegetationMeshBinding {
        species: 1,
        mesh: tree,
    });
    let noise = TerrainNoise {
        seed: spec.seed,
        amplitude: 80.,
        wavelength: 2800.,
        octaves: 5,
        persistence: 0.48,
    };
    let mut start_height = 0.;
    for z in 0..spec.tiles_per_side {
        for x in 0..spec.tiles_per_side {
            let center = [(x as f32 + 0.5) * TILE, (z as f32 + 0.5) * TILE];
            let side = if alpine { 129 } else { SIDE };
            let mut field = HeightField::flat(side, side, TILE / (side - 1) as f32, 0.)?;
            if alpine {
                field.generate_alpine_at(spec.seed, center.map(f64::from), basin, extent * 0.34)?;
            } else {
                field.generate_noise_at(noise, center.map(f64::from))?;
            }
            let paint = field
                .heights()
                .iter()
                .map(|&height| {
                    let shore = ((30. - height) / 15.).clamp(0., 1.);
                    let rock = if alpine {
                        ((height - 85.) / 100.).clamp(0., 1.)
                    } else {
                        ((height - 60.) / 15.).clamp(0., 1.)
                    };
                    let snow = if alpine {
                        ((height - 230.) / 65.).clamp(0., 1.)
                    } else {
                        0.
                    };
                    let soil = (shore * 255.).round() as u8;
                    let base = ((255 - soil) as f32 * snow).round() as u8;
                    let rock = ((255 - soil - base) as f32 * rock).round() as u8;
                    [base, 255 - soil - base - rock, soil, rock]
                })
                .collect();
            field.set_paint_weights(paint)?;
            if spawn[0] >= f64::from(x) * 1000.
                && spawn[0] <= f64::from(x + 1) * 1000.
                && spawn[1] >= f64::from(z) * 1000.
                && spawn[1] <= f64::from(z + 1) * 1000.
            {
                start_height = field
                    .sample(
                        (spawn[0] - f64::from(center[0])) as f32,
                        (spawn[1] - f64::from(center[1])) as f32,
                    )
                    .ok_or("Missing start terrain")?;
            }
            let mesh = field.to_mesh()?.content_id();
            scene.add_terrain_asset(format!("Terrain {x} {z}"), TerrainAsset { mesh, field })?;
            let id = tile_id(x, z, spec.tiles_per_side);
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: format!("Terrain {x} {z}"),
                transform: Transform {
                    position: [center[0], 0., center[1]],
                    ..Default::default()
                },
            });
            scene.objects.push(SceneObject {
                id: id + 1,
                parent: None,
                mesh: Some(water),
                material: None,
                name: format!("Lake {x} {z}"),
                transform: Transform {
                    position: [center[0], 20., center[1]],
                    scale: [TILE, 50., TILE],
                    ..Default::default()
                },
            });
        }
    }
    let floor = start_height.max(20.) + 0.5;
    let platform = u64::from(spec.tiles_per_side).pow(2) * 2 + 1;
    scene.objects.push(SceneObject {
        id: platform,
        parent: None,
        mesh: None,
        material: Some(Material {
            base_color: [0.24, 0.21, 0.16, 1.],
            ..Default::default()
        }),
        name: "Arrival platform".into(),
        transform: Transform {
            position: [spawn[0] as f32, floor, spawn[1] as f32],
            scale: [12., 1., 12.],
            ..Default::default()
        },
    });
    scene.box_colliders.push(BoxCollider {
        object: platform,
        half_extents: [0.5; 3],
        trigger: false,
        body: None,
    });
    let beacon = platform + 1;
    scene.objects.push(SceneObject {
        id: beacon,
        parent: None,
        mesh: None,
        material: Some(Material {
            base_color: [0.25, 0.32, 0.38, 1.],
            emissive: [0.02, 0.06, 0.08],
            ..Default::default()
        }),
        name: "Arrival beacon".into(),
        transform: Transform {
            position: [spawn[0] as f32 + 4., floor + 1.5, spawn[1] as f32],
            scale: [0.7, 2., 0.7],
            ..Default::default()
        },
    });
    let samples = (0..8000)
        .map(|i| {
            let phase = (i * 220) % 8000;
            (1. - ((phase as f32 / 8000.) * 4. - 2.).abs()) * 0.05
        })
        .collect();
    scene.audio_clips.push(SceneAudioClip {
        id: 1,
        clip: AudioClip::new(8000, 1, samples)?,
    });
    scene.audio_emitters.push(AudioEmitter {
        object: beacon,
        clip: 1,
        looping: true,
        max_distance: 30.,
        ..Default::default()
    });
    scene.player_start = Some(PlayerStart {
        position: [spawn[0] as f32, floor + 0.55, spawn[1] as f32],
        yaw: 0.,
        pitch: 0.,
    });
    Ok(scene)
}

/// Produce a route for the existing world traversal verifier. The two profiles
/// use different spatial sampling distances, and both return to the start.
pub fn reference_world_route(spec: ReferenceWorldSpec, vehicle: bool) -> Result<String, String> {
    spec.validate()?;
    let step = if vehicle { 1000. } else { 125. };
    let mut centers = Vec::new();
    for z in 0..spec.tiles_per_side {
        for column in 0..spec.tiles_per_side {
            let x = if z % 2 == 0 {
                column
            } else {
                spec.tiles_per_side - 1 - column
            };
            centers.push([
                (f64::from(x) + 0.5) * f64::from(TILE),
                (f64::from(z) + 0.5) * f64::from(TILE),
            ]);
        }
    }
    let mut points = vec![centers[0]];
    for pair in centers.windows(2) {
        let distance = (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]);
        let samples = (distance / step).ceil() as usize;
        for i in 1..=samples {
            let t = i as f64 / samples as f64;
            points.push(std::array::from_fn(|axis| {
                pair[0][axis] + (pair[1][axis] - pair[0][axis]) * t
            }));
        }
    }
    let mut stops = JsonValue::new_array();
    for &[x, z] in points.iter().chain(points.iter().rev().skip(1)) {
        let cell_x = (x / f64::from(TILE)).floor() as u32;
        let cell_z = (z / f64::from(TILE)).floor() as u32;
        let stop = json::object! {
            observer: [x, z],
            required_cells: [[cell_x, cell_z]],
            required_objects: [tile_id(cell_x, cell_z, spec.tiles_per_side).to_string()],
        };
        stops.push(stop).map_err(|e| e.to_string())?;
    }
    Ok(json::object! {
        load_distance: 256, unload_distance: 320, max_resident: 32, max_in_flight: 4,
        serialized_cell_bytes: 268435456u64, estimated_cell_bytes: 536870912u64,
        terrain_cache_bytes: 134217728u64, max_peak_serialized_bytes: 4194304u64,
        max_peak_estimated_bytes: 8388608u64, timeout_ms: 10000, check_snapshot: true, stops: stops,
    }
    .pretty(2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{CellCoord, WorldSceneCells};

    #[test]
    fn alpine_showcase_has_seamless_relief_and_persistent_lighting() {
        let spec = ReferenceWorldSpec {
            tiles_per_side: 2,
            seed: 42,
        };
        let scene = alpine_showcase(spec).unwrap();
        let a = &scene.terrains[0].field;
        let b = &scene.terrains[1].field;
        for row in 0..129 {
            assert_eq!(a.heights()[row * 129 + 128], b.heights()[row * 129]);
        }
        let (low, high) = a
            .heights()
            .iter()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &h| {
                (lo.min(h), hi.max(h))
            });
        assert!(high - low > 50.);
        let lighting_scene = Scene {
            lighting: scene.lighting,
            ..Default::default()
        };
        let text = gana_core::scene_io::encode(&lighting_scene).unwrap();
        let restored = gana_core::scene_io::decode(&text).unwrap();
        assert_eq!(restored.lighting, scene.lighting);
    }

    #[test]
    fn reference_tiles_share_borders_and_partition_resources() {
        let spec = ReferenceWorldSpec {
            tiles_per_side: 2,
            seed: 42,
        };
        let scene = reference_world(spec).unwrap();
        assert_eq!(scene, reference_world(spec).unwrap());
        let a = &scene.terrains[0].field;
        let b = &scene.terrains[1].field;
        let c = &scene.terrains[2].field;
        for i in 0..SIDE {
            assert_eq!(a.heights()[i * SIDE + SIDE - 1], b.heights()[i * SIDE]);
            assert_eq!(a.heights()[(SIDE - 1) * SIDE + i], c.heights()[i]);
        }
        let split = WorldSceneCells::split(&scene, f64::from(TILE)).unwrap();
        assert_eq!(split.cells.len(), 4);
        assert!(split.cells.contains_key(&CellCoord { x: 1, z: 1 }));
        assert!(split.global.validate_vegetation_bindings().is_ok());
        assert!(scene.player_start.unwrap().position[1] > 20.);
        assert!(reference_world(ReferenceWorldSpec {
            tiles_per_side: 11,
            ..spec
        })
        .is_err());
    }

    #[test]
    fn reference_routes_cover_outbound_and_return_cells() {
        let spec = ReferenceWorldSpec {
            tiles_per_side: 10,
            seed: 42,
        };
        let walk = json::parse(&reference_world_route(spec, false).unwrap()).unwrap();
        let vehicle = json::parse(&reference_world_route(spec, true).unwrap()).unwrap();
        assert_eq!(walk["stops"].len(), 1585);
        assert_eq!(vehicle["stops"].len(), 199);
        assert_eq!(walk["stops"][0], walk["stops"][1584]);
        let cells: std::collections::BTreeSet<_> = vehicle["stops"]
            .members()
            .map(|stop| {
                (
                    stop["required_cells"][0][0].as_u32().unwrap(),
                    stop["required_cells"][0][1].as_u32().unwrap(),
                )
            })
            .collect();
        assert_eq!(cells.len(), 100);
        assert!(reference_world_route(
            ReferenceWorldSpec {
                tiles_per_side: 0,
                ..spec
            },
            false
        )
        .is_err());
    }
}
