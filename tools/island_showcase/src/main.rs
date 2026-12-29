mod dem;

use gana_core::{
    HeightField, MeshAsset, PlayerStart, Scene, SceneCamera, SceneObject, TerrainAsset,
    TextureUsage, Transform, VegetationDensityMap, VegetationLod, VegetationMeshBinding,
    VegetationProfile, VegetationSettings, VegetationSpecies,
};
use gana_runtime::WorldBundle;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

const SIZE: f32 = 1000.;
const SIDE: usize = 257;

fn hash(x: i32, z: i32, seed: u64) -> f32 {
    let mut v = seed
        ^ (x as u64).wrapping_mul(0x9e3779b97f4a7c15)
        ^ (z as u64).wrapping_mul(0xd1b54a32d192ed03);
    v = (v ^ (v >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    v = (v ^ (v >> 27)).wrapping_mul(0x94d049bb133111eb);
    ((v ^ (v >> 31)) >> 40) as f32 / 16_777_216.
}

fn noise(x: f32, z: f32, seed: u64) -> f32 {
    let (ix, iz) = (x.floor() as i32, z.floor() as i32);
    let smooth = |t: f32| t * t * (3. - 2. * t);
    let (u, v) = (smooth(x - ix as f32), smooth(z - iz as f32));
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    lerp(
        lerp(hash(ix, iz, seed), hash(ix + 1, iz, seed), u),
        lerp(hash(ix, iz + 1, seed), hash(ix + 1, iz + 1, seed), u),
        v,
    ) * 2.
        - 1.
}

fn gaussian(x: f32, z: f32, cx: f32, cz: f32, rx: f32, rz: f32) -> f32 {
    (-(((x - cx) / rx).powi(2) + ((z - cz) / rz).powi(2))).exp()
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// All samples use world coordinates, including the outer submerged shelf.
fn elevation(x: f32, z: f32, seed: u64) -> f32 {
    let broad = noise(x / 105., z / 105., seed);
    let detail = noise(x / 31., z / 31., seed ^ 21);
    let fine = noise(x / 9., z / 9., seed ^ 41);
    let radius = (((x - 500.) / 390.).powi(2) + ((z - 540.) / 365.).powi(2)).sqrt();
    let coast = radius + broad * 0.075 + detail * 0.025;
    let land = 1. - smoothstep(0.78, 1.04, coast);
    let peak = 145. * gaussian(x, z, 465., 630., 122., 130.)
        + 83. * gaussian(x, z, 642., 592., 100., 116.)
        + 46. * gaussian(x, z, 285., 535., 90., 120.);
    let ridges = (1. - noise(x / 53., z / 53., seed ^ 74).abs()).powi(2);
    let inlet = 36. * gaussian(x, z, 505., 342., 114., 90.);
    let highland = peak * (0.78 + 0.20 * ridges + 0.13 * broad) + 3.5 * detail + 1.1 * fine;
    let crags = (1. - noise(x / 17., z / 17., seed ^ 133).abs()).powi(2);
    let chips = noise(x / 6., z / 6., seed ^ 282);
    let relief = smoothstep(25., 100., peak) * (crags * 8. + chips * 2.);
    -18. + land * (30. + highland + relief) - inlet * land
}

fn add_object(
    scene: &mut Scene,
    id: u64,
    mesh: u64,
    name: &str,
    transform: Transform,
    folder: u64,
) {
    scene.objects.push(SceneObject {
        id,
        parent: None,
        mesh: Some(mesh),
        material: None,
        name: name.into(),
        transform,
    });
    scene.organization.objects.insert(id, folder);
}

fn build(source: &Path, models: &Path, seed: u64, dem: Option<&dem::Dem>) -> Result<Scene, String> {
    let size = if dem.is_some() { 2000. } else { SIZE };
    let elevation = |x: f32, z: f32, seed: u64| match dem {
        Some(raster) => raster.sample(x, z, size),
        None => self::elevation(x, z, seed),
    };
    let mut scene = Scene::default();
    scene.lighting.environment.background = true;
    scene.lighting.direction = [0.45, 0.82, -0.40];
    scene.lighting.intensity = 2.2;
    scene.lighting.ambient = 0.42;
    scene.lighting.cloud_coverage = 0.36;
    scene.lighting.environment.sky = [0.18, 0.42, 0.78];
    scene.lighting.environment.ground = [0.55, 0.67, 0.76];
    scene.lighting.fog.density = 0.00035;
    scene.lighting.fog.falloff = 0.002;
    scene.post_processing = scene
        .post_processing
        .with_quality(gana_core::RenderQuality::Quality);

    let land_folder = scene.organization.create("Island".into(), None)?;
    let sea_folder = scene.organization.create("Ocean".into(), None)?;
    let trees_folder = scene
        .organization
        .create("Coastal trees".into(), Some(land_folder))?;
    let rocks_folder = scene
        .organization
        .create("Rock formations".into(), Some(land_folder))?;
    let plants_folder = scene
        .organization
        .create("Ground cover".into(), Some(land_folder))?;

    if dem.is_some() {
        let mut maps = Vec::new();
        for name in ["coast_sand_01", "ambientcg_grass001", "rock_boulder_dry"] {
            let mut channels = Vec::new();
            for (channel, usage) in [
                ("Diffuse", TextureUsage::Color),
                ("nor_gl", TextureUsage::Normal),
                ("Rough", TextureUsage::Data),
            ] {
                channels.push(gana_assets::import_terrain_texture_fitted(
                    &source.join("textures").join(name).join(format!(
                        "{channel}.{}",
                        if name == "ambientcg_grass001" {
                            "jpg"
                        } else {
                            "png"
                        }
                    )),
                    usage,
                )?);
            }
            maps.push(channels);
        }
        // Independent tiles preserve detail in the current 256-pixel surface baker.
        // All borders sample the same source coordinates.
        let tile_size = size / 8.;
        let spacing = tile_size / 32.;
        for tz in 0..8 {
            for tx in 0..8 {
                let ox = tx as f32 * tile_size;
                let oz = tz as f32 * tile_size;
                let mut heights = Vec::with_capacity(33 * 33);
                let mut weights = Vec::with_capacity(33 * 33);
                for z in 0..33 {
                    for x in 0..33 {
                        let wx = ox + x as f32 * spacing;
                        let wz = oz + z as f32 * spacing;
                        let h = elevation(wx, wz, seed);
                        heights.push(h);
                        let slope = (elevation(wx + 2., wz, seed) - elevation(wx - 2., wz, seed))
                            .hypot(elevation(wx, wz + 2., seed) - elevation(wx, wz - 2., seed))
                            / 4.;
                        let sand =
                            1. - smoothstep(1.5, 8., h + noise(wx / 18., wz / 18., seed) * 1.8);
                        let rock = (1. - sand) * smoothstep(0.35, 0.95, slope);
                        let a = (sand * 255.).round() as u8;
                        let b = ((rock * 255.).round() as u8).min(255 - a);
                        weights.push([a, 255 - a - b, b, 0]);
                    }
                }
                let mut field = HeightField::new(33, 33, spacing, heights)?;
                field.set_paint_weights(weights)?;
                for (slot, channels) in maps.iter().enumerate() {
                    field.set_layer_texture(slot, Some(channels[0].clone()))?;
                    field.set_normal_layer(slot, Some(channels[1].clone()))?;
                    field.set_roughness_layer(slot, Some(channels[2].clone()))?;
                }
                field.set_layer_tiles(16)?;
                let mesh = field.to_mesh()?.content_id();
                let name = format!("Hanalei terrain {tx}, {tz}");
                scene.add_terrain_asset(name.clone(), TerrainAsset { mesh, field })?;
                let id = if tx == 0 && tz == 0 {
                    1
                } else {
                    100_000 + (tz * 8 + tx) as u64
                };
                add_object(
                    &mut scene,
                    id,
                    mesh,
                    &name,
                    Transform {
                        position: [ox + tile_size / 2., 0., oz + tile_size / 2.],
                        ..Default::default()
                    },
                    land_folder,
                );
            }
        }
    } else {
        let spacing = size / (SIDE - 1) as f32;
        let mut heights = Vec::with_capacity(SIDE * SIDE);
        for z in 0..SIDE {
            for x in 0..SIDE {
                heights.push(elevation(x as f32 * spacing, z as f32 * spacing, seed));
            }
        }
        let mut field = HeightField::new(SIDE, SIDE, spacing, heights)?;
        let mut weights = Vec::with_capacity(SIDE * SIDE);
        for z in 0..SIDE {
            for x in 0..SIDE {
                let h = field.heights()[z * SIDE + x];
                let wx = x as f32 * spacing;
                let wz = z as f32 * spacing;
                let slope = ((elevation(wx + 2., wz, seed) - elevation(wx - 2., wz, seed))
                    .hypot(elevation(wx, wz + 2., seed) - elevation(wx, wz - 2., seed)))
                    / 4.;
                let sand = 1. - smoothstep(1.5, 8., h + noise(wx / 18., wz / 18., seed) * 1.8);
                let rock = (1. - sand) * smoothstep(0.35, 0.95, slope);
                let sand_byte = (sand * 255.).round() as u8;
                let rock_byte = ((rock * 255.).round() as u8).min(255 - sand_byte);
                weights.push([sand_byte, 255 - sand_byte - rock_byte, rock_byte, 0]);
            }
        }
        field.set_paint_weights(weights)?;
        for (slot, name) in ["coast_sand_01", "leafy_grass", "rock_boulder_dry"]
            .iter()
            .enumerate()
        {
            for (channel, usage) in [
                ("Diffuse", TextureUsage::Color),
                ("nor_gl", TextureUsage::Normal),
                ("Rough", TextureUsage::Data),
            ] {
                let path = source
                    .join("textures")
                    .join(name)
                    .join(format!("{channel}.png"));
                let texture = gana_assets::import_terrain_texture_fitted(&path, usage)?;
                match channel {
                    "Diffuse" => field.set_layer_texture(slot, Some(texture))?,
                    "nor_gl" => field.set_normal_layer(slot, Some(texture))?,
                    _ => field.set_roughness_layer(slot, Some(texture))?,
                }
            }
        }
        field.set_layer_tiles(16)?;
        let terrain_mesh = field.to_mesh()?.content_id();
        scene.add_terrain_asset(
            "Island terrain".into(),
            TerrainAsset {
                mesh: terrain_mesh,
                field,
            },
        )?;
        add_object(
            &mut scene,
            1,
            terrain_mesh,
            "Island terrain",
            Transform {
                position: [size / 2., 0., size / 2.],
                ..Default::default()
            },
            land_folder,
        );
    }

    let water = scene.add_asset(MeshAsset::new(
        "Ocean surface".into(),
        gana_core::water_mesh()?,
    )?)?;
    scene.objects.push(SceneObject {
        id: 2,
        parent: None,
        mesh: Some(water),
        material: None,
        name: "Ocean".into(),
        transform: Transform {
            position: [size / 2., 0., size / 2.],
            scale: [8000., 30., 8000.],
            ..Default::default()
        },
    });
    scene.organization.objects.insert(2, sea_folder);

    let load = |name: &str| gana_assets::import_gltf(&models.join(format!("{name}.glb")));
    let mut trees = Vec::new();
    let mut tree_meshes = Vec::new();
    for (i, name) in ["island_tree_01", "island_tree_02", "island_tree_03"]
        .iter()
        .enumerate()
    {
        let mesh = scene.add_asset(load(name)?)?;
        tree_meshes.push(mesh);
        let species = i as u32 + 1;
        scene
            .vegetation_mesh_bindings
            .push(VegetationMeshBinding { species, mesh });
        trees.push(VegetationSpecies {
            id: species,
            weight: 1.,
            scale: [0.75, 1.3],
        });
    }
    scene.vegetation_profile = Some(VegetationProfile::new(
        VegetationSettings {
            spacing: 11.,
            density: 0.78,
            max_slope_degrees: 32.,
            seed,
        },
        trees,
        VegetationLod::new(100., 240., 500., 0.5, seed)?,
    )?);
    let mut density = Vec::new();
    for z in 0..=100 {
        for x in 0..=100 {
            let (wx, wz) = (x as f32 * size / 100., z as f32 * size / 100.);
            let h = elevation(wx, wz, seed);
            let cover = smoothstep(5., 15., h)
                * (1.
                    - smoothstep(
                        if dem.is_some() { 300. } else { 95. },
                        if dem.is_some() { 600. } else { 145. },
                        h,
                    ))
                * smoothstep(-0.48, 0.38, noise(wx / 65., wz / 65., seed ^ 98));
            density.push((cover.clamp(0., 1.) * 255.) as u8);
        }
    }
    scene.vegetation_density = Some(Arc::new(VegetationDensityMap::new(
        [0., 0.],
        (size / 100.).into(),
        101,
        101,
        density,
    )?));

    let cx = if dem.is_some() { size / 2. } else { 365. };
    let terrain_height = |scene: &Scene, x: f32, z: f32| {
        if dem.is_some() {
            let spacing = size / 256.;
            let gx = (x / spacing).clamp(0., 256.);
            let gz = (z / spacing).clamp(0., 256.);
            let ix = (gx.floor() as usize).min(255);
            let iz = (gz.floor() as usize).min(255);
            let (u, v) = (gx - ix as f32, gz - iz as f32);
            let (wx, wz) = (ix as f32 * spacing, iz as f32 * spacing);
            let a = elevation(wx, wz, seed);
            let b = elevation(wx + spacing, wz, seed);
            let c = elevation(wx, wz + spacing, seed);
            let d = elevation(wx + spacing, wz + spacing, seed);
            if u + v <= 1. {
                a + u * (b - a) + v * (c - a)
            } else {
                d + (1. - u) * (c - d) + (1. - v) * (b - d)
            }
        } else {
            scene.terrains[0]
                .field
                .sample(x - size / 2., z - size / 2.)
                .unwrap_or(-20.)
        }
    };
    let search_start = if dem.is_some() { 0 } else { 80 };
    let search_end = if dem.is_some() { size as i32 } else { 300 };
    let cz = (search_start..search_end)
        .find(|&z| terrain_height(&scene, cx, z as f32) >= 3.)
        .ok_or("Could not find a dry shoreline camera position")? as f32;
    let mut id = 3;
    for (name, count, folder, kind) in [
        ("coast_rocks_01", 100, rocks_folder, 0),
        ("sand_rocks_small_01", 150, rocks_folder, 1),
        ("boulder_01", 180, rocks_folder, 2),
        ("dead_tree_trunk", 26, rocks_folder, 3),
        ("fern_02", 550, plants_folder, 4),
        ("grass_medium_01", 900, plants_folder, 5),
    ] {
        let mesh = scene.add_asset(load(name)?)?;
        if kind == 5 {
            // Cluster the geometric grass near the opening shoreline.
            for patch in 0..if dem.is_some() { 600 } else { 180 } {
                let px =
                    cx + (hash(patch, 71, seed) * 2. - 1.) * if dem.is_some() { 45. } else { 48. };
                let pz = if dem.is_some() {
                    cz + 5. + hash(patch, 72, seed) * 75.
                } else {
                    cz + (hash(patch, 72, seed) * 2. - 1.) * 48.
                };
                for tuft in 0..4 {
                    let x = px + (hash(patch, 80 + tuft, seed) - 0.5) * 2.5;
                    let z = pz + (hash(patch, 90 + tuft, seed) - 0.5) * 2.5;
                    let h = terrain_height(&scene, x, z);
                    if h < 4. {
                        continue;
                    }
                    let scale = 0.65 + hash(patch, 100 + tuft, seed) * 0.7;
                    add_object(
                        &mut scene,
                        id,
                        mesh,
                        "Grass tuft",
                        Transform {
                            position: [x, h - 0.06, z],
                            rotation: [0., hash(patch, 110 + tuft, seed) * 360., 0.],
                            scale: [scale; 3],
                        },
                        plants_folder,
                    );
                    id += 1;
                }
            }
        }
        for i in 0..count {
            let x = hash(i, kind, seed ^ 123) * size;
            let z = hash(i, kind, seed ^ 456) * size;
            let h = terrain_height(&scene, x, z);
            let allowed = match kind {
                0 | 1 => (-1.5..=5.).contains(&h),
                2 => (1.0..=100.).contains(&h),
                3 => (0.2..=5.).contains(&h),
                _ => (4.0..=100.).contains(&h),
            };
            if !allowed {
                continue;
            }
            let scale = 0.65 + hash(i, kind, seed ^ 789) * 0.8;
            add_object(
                &mut scene,
                id,
                mesh,
                name,
                Transform {
                    position: [x, h - 0.10, z],
                    rotation: [0., hash(i, kind, seed ^ 987) * 360., 0.],
                    scale: [scale; 3],
                },
                folder,
            );
            id += 1;
        }
    }
    // Place a few named shoreline trees to frame the opening view.
    let shore_trees: Vec<(f32, f32)> = if dem.is_some() {
        (0..16)
            .map(|i| {
                let side = if i % 2 == 0 { -1. } else { 1. };
                let x = cx + side * (22. + (i / 2) as f32 * 8.);
                let z = cz + 25. + hash(i, 33, seed) * 100.;
                (x, z)
            })
            .collect()
    } else {
        vec![
            (450., 214.),
            (445., 225.),
            (437., 238.),
            (522., 216.),
            (533., 231.),
            (544., 241.),
        ]
    };
    for (i, (x, z)) in shore_trees.into_iter().enumerate() {
        let h = terrain_height(&scene, x, z);
        if h > 1. {
            add_object(
                &mut scene,
                id,
                tree_meshes[i % tree_meshes.len()],
                "Shore tree",
                Transform {
                    position: [x, h - 0.1, z],
                    rotation: [0., i as f32 * 63., 0.],
                    ..Default::default()
                },
                trees_folder,
            );
            id += 1;
        }
    }
    let _ = id;
    let ground = terrain_height(&scene, cx, cz);
    let cy = ground + if dem.is_some() { 2.5 } else { 14. };
    let target = if dem.is_some() {
        [size * 0.52, size * 0.95]
    } else {
        [465., 630.]
    };
    scene.scene_camera = Some(SceneCamera {
        position: [cx, cy, cz],
        yaw: (target[0] - cx).atan2(target[1] - cz),
        pitch: if dem.is_some() { 0.07 } else { -0.045 },
    });
    scene.player_start = Some(PlayerStart {
        position: [cx, ground + 1.7, cz],
        yaw: (target[0] - cx).atan2(target[1] - cz),
        pitch: if dem.is_some() { 0.07 } else { -0.045 },
    });
    scene.player_hud.crosshair = false;
    scene.player_hud.interaction_prompt = false;
    scene.organization.validate(&scene)?;
    Ok(scene)
}

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let output =
        PathBuf::from(args.next().ok_or(
            "Expected new world directory, source directory and prepared models directory",
        )?);
    let source = PathBuf::from(args.next().ok_or("Missing source directory")?);
    let models = PathBuf::from(args.next().ok_or("Missing prepared models directory")?);
    let seed = args
        .next()
        .map(|s| s.to_string_lossy().parse::<u64>())
        .transpose()
        .map_err(|e| e.to_string())?
        .unwrap_or(42);
    let dem = args
        .next()
        .map(|path| dem::Dem::read(Path::new(&path)))
        .transpose()?;
    if let Some(ref raster) = dem {
        if raster.side() != SIDE {
            return Err("Expected a 257 by 257 USGS raster".into());
        }
    }
    if args.next().is_some() {
        return Err("Unexpected argument".into());
    }
    let editor = output.with_extension("editor");
    if output.exists() || editor.exists() {
        return Err("World or editor output directory already exists".into());
    }
    let scene = build(&source, &models, seed, dem.as_ref())?;
    println!(
        "Exporting {} authored objects and {} mesh assets",
        scene.objects.len(),
        scene.assets.len()
    );
    WorldBundle::export_new_with_asset_bundles(
        &output,
        &scene,
        if dem.is_some() { 250. } else { 2000. },
    )?;
    gana_core::scene_io::save_bundle(&editor, &scene)?;
    println!(
        "Island exported to {} and {}",
        output.display(),
        editor.display()
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn island_has_submerged_edges_and_a_highland() {
        assert!(elevation(500., 500., 42) > 20.);
        assert!(elevation(465., 630., 42) > 80.);
        for i in 0..=100 {
            let t = i as f32 * 10.;
            for (x, z) in [(t, 0.), (t, SIZE), (0., t), (SIZE, t)] {
                assert!(elevation(x, z, 42) < 0., "dry boundary at {x}, {z}");
            }
        }
    }
}
