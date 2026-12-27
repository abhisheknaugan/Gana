//! Offline static world-cell proxies and source validation for streamed rendering.
use crate::{bake_hlod_proxy, HlodGroup, WorldBundle};
use gana_core::{scene_io, CellCoord, MeshAsset, Scene, Transform, WorldOrigin};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::{Path, PathBuf},
};

const MAX_INDEX_BYTES: u64 = 16 * 1024 * 1024;
const MAX_MEMBERS: usize = 256;
const CACHE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug)]
struct Entry {
    signature: u64,
    mesh: u64,
    anchor: [f32; 3],
    members: Vec<u64>,
}

/// Counts produced by an offline world proxy bake.
#[derive(Debug, Default)]
pub struct WorldHlodReport {
    pub baked_cells: usize,
    pub skipped_cells: usize,
    pub objects: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub proxy_triangles: usize,
    pub simplified_cells: usize,
}

/// An immutable index of separately stored static cell proxies.
pub struct WorldHlodBundle {
    root: PathBuf,
    distance: f32,
    entries: BTreeMap<CellCoord, Entry>,
    cache: BTreeMap<CellCoord, (MeshAsset, u64, u64)>,
    clock: u64,
}

fn eligible(scene: &Scene) -> Result<BTreeSet<u64>, String> {
    scene.world_transforms()?;
    let objects: BTreeMap<_, _> = scene.objects.iter().map(|o| (o.id, o)).collect();
    let dynamic: BTreeSet<_> = scene
        .box_colliders
        .iter()
        .filter(|c| c.body.is_some())
        .map(|c| c.object)
        .collect();
    let mut result = BTreeSet::new();
    for object in &scene.objects {
        if object
            .mesh
            .is_some_and(|id| scene.terrain(id).is_some() || id == gana_core::water_mesh_id())
        {
            continue;
        }
        let mut current = Some(object.id);
        let mut moving = false;
        while let Some(id) = current {
            moving |= dynamic.contains(&id);
            current = objects.get(&id).ok_or("Missing HLOD ancestor")?.parent;
        }
        if !moving {
            result.insert(object.id);
        }
    }
    Ok(result)
}

// Include ancestor transforms and material overrides. Mesh IDs are content hashes.
fn signature(scene: &Scene, members: &[u64]) -> Result<u64, String> {
    let objects: BTreeMap<_, _> = scene.objects.iter().map(|o| (o.id, o)).collect();
    let mut included = BTreeSet::new();
    for &member in members {
        let mut current = Some(member);
        while let Some(id) = current {
            if !included.insert(id) {
                break;
            }
            current = objects.get(&id).ok_or("Missing HLOD source object")?.parent;
        }
    }
    let mut source = Scene::default();
    let mut mesh_ids = Vec::new();
    for id in included {
        let mut object = (*objects[&id]).clone();
        mesh_ids.push((id, object.mesh));
        object.mesh = None;
        source.objects.push(object);
    }
    let text = scene_io::encode(&source)?;
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in text.bytes().chain(mesh_ids.iter().flat_map(|(id, mesh)| {
        id.to_le_bytes()
            .into_iter()
            .chain(mesh.unwrap_or(0).to_le_bytes())
    })) {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
    }
    Ok(hash)
}

fn cell_file(root: &Path, cell: CellCoord) -> PathBuf {
    root.join(format!("cell_{}_{}.gana", cell.x, cell.z))
}

fn read_text(path: &Path, limit: u64) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut text = String::new();
    file.take(limit + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > limit {
        return Err("World HLOD file exceeds size limit".into());
    }
    Ok(text)
}

impl WorldHlodBundle {
    /// Bake one proxy per cell into a new directory. Existing output is never overwritten.
    pub fn bake(
        world: &WorldBundle,
        output: &Path,
        distance: f32,
    ) -> Result<WorldHlodReport, String> {
        Self::bake_with_grid(world, output, distance, None)
    }

    /// Optionally simplify baked meshes with the conservative mesh LOD grid.
    /// Cells that cannot be safely reduced retain their full proxy geometry.
    pub fn bake_with_grid(
        world: &WorldBundle,
        output: &Path,
        distance: f32,
        grid: Option<u32>,
    ) -> Result<WorldHlodReport, String> {
        if !distance.is_finite() || distance <= 0. {
            return Err("Invalid HLOD distance".into());
        }
        if grid.is_some_and(|n| !(1..=1024).contains(&n)) {
            return Err("HLOD grid must be between 1 and 1024".into());
        }
        std::fs::create_dir(output).map_err(|e| format!("Could not create HLOD directory: {e}"))?;
        let mut report = WorldHlodReport::default();
        let mut index = format!("gana-world-hlod 1\ndistance {distance}\n");
        let size = world.catalog.cell_size();
        for cell in world.catalog.cells() {
            let scene = world.store.load(cell)?;
            let members: Vec<_> = eligible(&scene)?.into_iter().collect();
            if members.len() < 2 || members.len() > MAX_MEMBERS {
                report.skipped_cells += 1;
                continue;
            }
            let anchor = [
                ((f64::from(cell.x) + 0.5) * size) as f32,
                0.,
                ((f64::from(cell.z) + 0.5) * size) as f32,
            ];
            if !anchor.iter().all(|v| v.is_finite()) {
                return Err("Invalid HLOD anchor".into());
            }
            let group = HlodGroup {
                id: members[0],
                parent: None,
                objects: members.clone(),
                proxy_mesh: 0,
                transform: Transform {
                    position: anchor,
                    ..Default::default()
                },
                min_distance: distance,
            };
            let (mut mesh, stats) = bake_hlod_proxy(&scene, &group)?;
            if let Some(grid) = grid {
                if let Ok((reduced, _)) = mesh.generate_lod(grid) {
                    mesh = reduced;
                    report.simplified_cells += 1;
                }
            }
            report.proxy_triangles += mesh.triangles().len();
            let mut proxy = Scene::default();
            let mesh_id = proxy.add_asset(MeshAsset::new("Cell HLOD".into(), mesh)?)?;
            scene_io::save(&cell_file(output, cell), &proxy)?;
            index.push_str(&format!(
                "cell {} {} {} {} {} {} {}",
                cell.x,
                cell.z,
                signature(&scene, &members)?,
                mesh_id,
                anchor[0],
                anchor[1],
                anchor[2]
            ));
            for id in members {
                index.push_str(&format!(" {id}"));
            }
            index.push('\n');
            if index.len() as u64 > MAX_INDEX_BYTES {
                return Err("World HLOD index exceeds size limit".into());
            }
            report.baked_cells += 1;
            report.objects += stats.objects;
            report.vertices += stats.vertices;
            report.triangles += stats.triangles;
        }
        scene_io::save_text(&output.join("index.gana-hlod"), &index)?;
        Ok(report)
    }

    pub fn open(root: &Path) -> Result<Self, String> {
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        let text = read_text(&root.join("index.gana-hlod"), MAX_INDEX_BYTES)?;
        let mut lines = text.lines();
        if lines.next() != Some("gana-world-hlod 1") {
            return Err("Invalid world HLOD header".into());
        }
        let distance: f32 = lines
            .next()
            .and_then(|s| s.strip_prefix("distance "))
            .ok_or("Missing HLOD distance")?
            .parse()
            .map_err(|_| "Invalid HLOD distance")?;
        if !distance.is_finite() || distance <= 0. {
            return Err("Invalid HLOD distance".into());
        }
        let mut entries = BTreeMap::new();
        let mut assigned = BTreeSet::new();
        for line in lines {
            let parts: Vec<_> = line.split_whitespace().collect();
            if parts.len() < 10
                || parts.len() > 8 + MAX_MEMBERS
                || parts[0] != "cell"
                || entries.len() >= 100_000
            {
                return Err("Invalid world HLOD record".into());
            }
            let number = |i: usize| {
                parts[i]
                    .parse::<u64>()
                    .map_err(|_| "Invalid HLOD ID".to_string())
            };
            let cell = CellCoord {
                x: parts[1].parse().map_err(|_| "Invalid HLOD cell")?,
                z: parts[2].parse().map_err(|_| "Invalid HLOD cell")?,
            };
            let anchor = [
                parts[5].parse::<f32>().map_err(|_| "Invalid HLOD anchor")?,
                parts[6].parse().map_err(|_| "Invalid HLOD anchor")?,
                parts[7].parse().map_err(|_| "Invalid HLOD anchor")?,
            ];
            let members: Vec<_> = (8..parts.len()).map(number).collect::<Result<_, _>>()?;
            let mesh = number(4)?;
            if !anchor.iter().all(|v| v.is_finite())
                || mesh == 0
                || members.iter().any(|&id| id == 0 || !assigned.insert(id))
                || entries
                    .insert(
                        cell,
                        Entry {
                            signature: number(3)?,
                            mesh,
                            anchor,
                            members,
                        },
                    )
                    .is_some()
            {
                return Err("Duplicate or invalid world HLOD entry".into());
            }
        }
        Ok(Self {
            root,
            distance,
            entries,
            cache: BTreeMap::new(),
            clock: 0,
        })
    }

    /// Load a proxy only if its static sources still match. Stale cells use original geometry.
    pub fn load_cell(
        &mut self,
        cell: CellCoord,
        source: &Scene,
        origin: WorldOrigin,
    ) -> Result<Option<(MeshAsset, HlodGroup)>, String> {
        let Some(entry) = self.entries.get(&cell) else {
            return Ok(None);
        };
        let available = eligible(source)?;
        if !entry.members.iter().all(|id| available.contains(id))
            || signature(source, &entry.members)? != entry.signature
        {
            return Ok(None);
        }
        self.clock = self.clock.saturating_add(1);
        let asset = if let Some((asset, _, used)) = self.cache.get_mut(&cell) {
            *used = self.clock;
            asset.clone()
        } else {
            let text = read_text(
                &cell_file(&self.root, cell),
                scene_io::MAX_SCENE_BYTES as u64,
            )?;
            let proxy = scene_io::decode(&text)?;
            let asset = proxy
                .asset(entry.mesh)
                .ok_or("Missing world HLOD mesh")?
                .clone();
            let bytes = text.len() as u64;
            while self.cache.values().map(|(_, size, _)| *size).sum::<u64>() + bytes > CACHE_BYTES {
                let oldest = self
                    .cache
                    .iter()
                    .min_by_key(|(_, (_, _, used))| *used)
                    .map(|(&key, _)| key);
                if let Some(key) = oldest {
                    self.cache.remove(&key);
                } else {
                    break;
                }
            }
            if bytes <= CACHE_BYTES {
                self.cache.insert(cell, (asset.clone(), bytes, self.clock));
            }
            asset
        };
        let [lo, hi] = asset.mesh.bounds();
        let radius = (0..3).map(|i| (hi[i] - lo[i]) * 0.5).fold(0f32, f32::hypot);
        let position = origin.to_local(entry.anchor.map(f64::from))?;
        let group = HlodGroup {
            id: entry.members[0],
            parent: None,
            objects: entry.members.clone(),
            proxy_mesh: entry.mesh,
            transform: Transform {
                position,
                ..Default::default()
            },
            min_distance: self.distance + radius,
        };
        if !group.min_distance.is_finite() {
            return Err("Invalid world HLOD bounds".into());
        }
        Ok(Some((asset, group)))
    }
}
