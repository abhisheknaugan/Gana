//! Offline cross-cell proxies for distant, render-only world scenery.
use crate::{bake_hlod_proxy, HlodGroup, WorldBundle, WorldHlodBundle};
use gana_core::{
    scene_io, CellCoord, MeshAsset, Scene, SceneObject, Transform, WorldOrigin, MAX_TRIANGLES,
    MAX_VERTICES,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::{Path, PathBuf},
};

const INDEX_LIMIT: u64 = 16 * 1024 * 1024;
const CACHE_LIMIT: u64 = 64 * 1024 * 1024;

struct Member {
    cell: CellCoord,
    mesh: u64,
    anchor: [f32; 3],
}

struct Group {
    mesh: u64,
    anchor: [f32; 3],
    members: Vec<Member>,
}

/// A distant root replacing every listed, validated cell proxy.
pub struct CrossHlodProxy {
    pub cells: Vec<CellCoord>,
    pub asset: MeshAsset,
    pub transform: Transform,
}

/// Selected region roots and isolated failures while loading them.
#[derive(Default)]
pub struct CrossHlodSelection {
    pub proxies: Vec<CrossHlodProxy>,
    pub errors: Vec<(CellCoord, String)>,
}

#[derive(Debug, Default)]
pub struct WorldHlodCrossReport {
    pub groups: usize,
    pub cells: usize,
    pub triangles: usize,
    pub skipped_oversized_groups: usize,
}

/// Optional 2-by-2-cell roots stored alongside a normal world HLOD bake.
pub struct WorldHlodCrossBundle {
    root: PathBuf,
    distance: f32,
    groups: BTreeMap<CellCoord, Group>,
    cache: BTreeMap<CellCoord, (MeshAsset, u64, u64)>,
    clock: u64,
}

fn file(root: &Path, key: CellCoord) -> PathBuf {
    root.join(format!("group_{}_{}.gana", key.x, key.z))
}

fn read(path: &Path, limit: u64) -> Result<String, String> {
    let input = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut text = String::new();
    input
        .take(limit + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > limit {
        return Err("Cross-cell HLOD file exceeds limit".into());
    }
    Ok(text)
}

fn anchor(parts: &[&str]) -> Result<[f32; 3], String> {
    let mut result = [0f32; 3];
    for (value, text) in result.iter_mut().zip(parts) {
        *value = text.parse().map_err(|_| "Invalid cross-cell anchor")?;
        if !value.is_finite() {
            return Err("Invalid cross-cell anchor".into());
        }
    }
    Ok(result)
}

impl WorldHlodCrossBundle {
    /// Bake roots from the existing cell proxies. The cross directory must not exist.
    pub fn bake(
        world: &WorldBundle,
        root: &Path,
        distance: f32,
        grid: Option<u32>,
    ) -> Result<WorldHlodCrossReport, String> {
        if !distance.is_finite() || distance <= 0. || grid.is_some_and(|n| !(1..=1024).contains(&n))
        {
            return Err("Invalid cross-cell HLOD settings".into());
        }
        let threshold = (distance * 4.).max((world.catalog.cell_size() * 2.) as f32);
        if !threshold.is_finite() {
            return Err("Invalid cross-cell HLOD distance".into());
        }
        let mut base = WorldHlodBundle::open(root)?;
        let mut partitions: BTreeMap<CellCoord, Vec<CellCoord>> = BTreeMap::new();
        for cell in base.cells() {
            let key = CellCoord {
                x: cell.x.div_euclid(2),
                z: cell.z.div_euclid(2),
            };
            partitions.entry(key).or_default().push(cell);
        }
        let output = root.join("cross");
        std::fs::create_dir(&output)
            .map_err(|e| format!("Could not create cross-cell directory: {e}"))?;
        let origin = WorldOrigin::new(1., 1.)?;
        let mut report = WorldHlodCrossReport::default();
        let mut index = format!("gana-cross-hlod 1\ndistance {threshold}\n");
        for (key, cells) in partitions {
            if cells.len() < 2 {
                continue;
            }
            let size = world.catalog.cell_size();
            let position = [
                ((f64::from(key.x) * 2. + 1.) * size) as f32,
                0.,
                ((f64::from(key.z) * 2. + 1.) * size) as f32,
            ];
            if !position.iter().all(|v| v.is_finite()) {
                return Err("Invalid cross-cell anchor".into());
            }
            let mut scene = Scene::default();
            let mut members = Vec::new();
            let (mut vertices, mut triangles) = (0usize, 0usize);
            for cell in cells {
                let source = world.store.load(cell)?;
                let (asset, group) = base
                    .load_cell(cell, &source, origin)?
                    .ok_or("Stale cell HLOD during cross-cell bake")?;
                vertices = vertices.saturating_add(asset.mesh.vertices().len());
                triangles = triangles.saturating_add(asset.mesh.triangles().len());
                let mesh = scene.add_asset(asset)?;
                let id = members.len() as u64 + 1;
                scene.objects.push(SceneObject {
                    id,
                    parent: None,
                    mesh: Some(mesh),
                    material: None,
                    name: format!("Cell {} {}", cell.x, cell.z),
                    transform: group.transform.clone(),
                });
                members.push(Member {
                    cell,
                    mesh,
                    anchor: group.transform.position,
                });
            }
            if vertices > MAX_VERTICES || triangles > MAX_TRIANGLES {
                report.skipped_oversized_groups += 1;
                continue;
            }
            let group = HlodGroup {
                id: 1,
                parent: None,
                objects: (1..=members.len() as u64).collect(),
                proxy_mesh: 0,
                transform: Transform {
                    position,
                    ..Default::default()
                },
                min_distance: threshold,
            };
            let (mut mesh, _) = bake_hlod_proxy(&scene, &group)?;
            if let Some(grid) = grid {
                if let Ok((reduced, _)) = mesh.generate_lod(grid) {
                    mesh = reduced;
                }
            }
            report.triangles += mesh.triangles().len();
            let mut proxy = Scene::default();
            let mesh = proxy.add_asset(MeshAsset::new("Cross-cell HLOD".into(), mesh)?)?;
            scene_io::save(&file(&output, key), &proxy)?;
            index.push_str(&format!(
                "group {} {} {mesh} {} {} {}\n",
                key.x, key.z, position[0], position[1], position[2]
            ));
            for member in &members {
                index.push_str(&format!(
                    "member {} {} {} {} {} {}\n",
                    member.cell.x,
                    member.cell.z,
                    member.mesh,
                    member.anchor[0],
                    member.anchor[1],
                    member.anchor[2]
                ));
            }
            if index.len() as u64 > INDEX_LIMIT {
                return Err("Cross-cell index exceeds limit".into());
            }
            report.groups += 1;
            report.cells += members.len();
        }
        scene_io::save_text(&output.join("index.gana-hlod"), &index)?;
        Ok(report)
    }

    /// Open the optional cross-cell sidecar. An absent directory means no cross-cell bake.
    pub fn open_optional(root: &Path) -> Result<Option<Self>, String> {
        let root = root.join("cross");
        if !root.try_exists().map_err(|e| e.to_string())? {
            return Ok(None);
        }
        let text = read(&root.join("index.gana-hlod"), INDEX_LIMIT)?;
        let mut lines = text.lines();
        if lines.next() != Some("gana-cross-hlod 1") {
            return Err("Invalid cross-cell HLOD header".into());
        }
        let distance: f32 = lines
            .next()
            .and_then(|s| s.strip_prefix("distance "))
            .ok_or("Missing cross-cell distance")?
            .parse()
            .map_err(|_| "Invalid cross-cell distance")?;
        if !distance.is_finite() || distance <= 0. {
            return Err("Invalid cross-cell distance".into());
        }
        let mut groups: BTreeMap<CellCoord, Group> = BTreeMap::new();
        let mut seen = BTreeSet::new();
        let mut current = None;
        for line in lines {
            let parts: Vec<_> = line.split_whitespace().collect();
            if parts.len() != 7 {
                return Err("Invalid cross-cell record".into());
            }
            let cell = CellCoord {
                x: parts[1]
                    .parse()
                    .map_err(|_| "Invalid cross-cell coordinate")?,
                z: parts[2]
                    .parse()
                    .map_err(|_| "Invalid cross-cell coordinate")?,
            };
            let mesh: u64 = parts[3].parse().map_err(|_| "Invalid cross-cell mesh")?;
            let anchor = anchor(&parts[4..])?;
            if mesh == 0 {
                return Err("Invalid cross-cell mesh".into());
            }
            match parts[0] {
                "group" if groups.len() < 100_000 && !groups.contains_key(&cell) => {
                    groups.insert(
                        cell,
                        Group {
                            mesh,
                            anchor,
                            members: Vec::new(),
                        },
                    );
                    current = Some(cell);
                }
                "member" => {
                    let key = current.ok_or("Missing cross-cell group")?;
                    if cell.x.div_euclid(2) != key.x
                        || cell.z.div_euclid(2) != key.z
                        || !seen.insert(cell)
                    {
                        return Err("Invalid cross-cell membership".into());
                    }
                    let group = groups.get_mut(&key).ok_or("Missing cross-cell group")?;
                    if group.members.len() >= 4 {
                        return Err("Too many cross-cell members".into());
                    }
                    group.members.push(Member { cell, mesh, anchor });
                }
                _ => return Err("Invalid cross-cell record".into()),
            }
        }
        if groups.values().any(|g| g.members.len() < 2) {
            return Err("Incomplete cross-cell group".into());
        }
        Ok(Some(Self {
            root,
            distance,
            groups,
            cache: BTreeMap::new(),
            clock: 0,
        }))
    }

    fn load(&mut self, key: CellCoord, mesh: u64) -> Result<MeshAsset, String> {
        self.clock = self.clock.saturating_add(1);
        if let Some((asset, _, used)) = self.cache.get_mut(&key) {
            *used = self.clock;
            return Ok(asset.clone());
        }
        let text = read(&file(&self.root, key), scene_io::MAX_SCENE_BYTES as u64)?;
        let scene = scene_io::decode(&text)?;
        let asset = scene.asset(mesh).ok_or("Missing cross-cell mesh")?.clone();
        let bytes = text.len() as u64;
        while self.cache.values().map(|(_, size, _)| *size).sum::<u64>() + bytes > CACHE_LIMIT {
            let oldest = self
                .cache
                .iter()
                .min_by_key(|(_, (_, _, used))| *used)
                .map(|(&key, _)| key);
            if let Some(oldest) = oldest {
                self.cache.remove(&oldest);
            } else {
                break;
            }
        }
        if bytes <= CACHE_LIMIT {
            self.cache.insert(key, (asset.clone(), bytes, self.clock));
        }
        Ok(asset)
    }

    /// Select roots only when every member matches a freshly validated cell proxy.
    /// A damaged root leaves its individual cell proxies available.
    pub fn select(
        &mut self,
        verified: &BTreeMap<CellCoord, (u64, Transform)>,
        origin: WorldOrigin,
        camera: [f32; 3],
    ) -> Result<CrossHlodSelection, String> {
        if !camera.iter().all(|v| v.is_finite()) {
            return Err("Invalid cross-cell camera".into());
        }
        let candidates: BTreeSet<_> = verified
            .keys()
            .map(|cell| CellCoord {
                x: cell.x.div_euclid(2),
                z: cell.z.div_euclid(2),
            })
            .collect();
        let keys: Vec<_> = candidates
            .into_iter()
            .filter(|key| {
                self.groups.get(key).is_some_and(|group| {
                    group.members.iter().all(|member| {
                        verified.get(&member.cell).is_some_and(|(mesh, transform)| {
                            *mesh == member.mesh
                                && origin.to_local(member.anchor.map(f64::from)).is_ok_and(
                                    |position| {
                                        *transform
                                            == Transform {
                                                position,
                                                ..Default::default()
                                            }
                                    },
                                )
                        })
                    })
                })
            })
            .collect();
        let mut selected = Vec::new();
        let mut errors = Vec::new();
        let mut selected_meshes = BTreeSet::new();
        let mut selected_bytes = 0u64;
        for key in keys {
            let group = &self.groups[&key];
            let position = origin.to_local(group.anchor.map(f64::from))?;
            let mesh = group.mesh;
            let cells: Vec<_> = group.members.iter().map(|m| m.cell).collect();
            let asset = match self.load(key, mesh) {
                Ok(asset) => asset,
                Err(error) => {
                    errors.push((key, error));
                    continue;
                }
            };
            let [lo, hi] = asset.mesh.bounds();
            let center: [f64; 3] = std::array::from_fn(|i| {
                f64::from(position[i]) + f64::from(lo[i]) * 0.5 + f64::from(hi[i]) * 0.5
            });
            let radius = (0..3)
                .map(|i| f64::from(hi[i] - lo[i]) * 0.5)
                .fold(0f64, f64::hypot);
            let distance = (0..3)
                .map(|i| center[i] - f64::from(camera[i]))
                .fold(0f64, f64::hypot);
            if distance >= f64::from(self.distance) + radius {
                if !selected_meshes.contains(&asset.id) {
                    let mut estimate = Scene::default();
                    estimate.add_asset(asset.clone())?;
                    let size = estimate.estimated_heap_bytes();
                    if size > CACHE_LIMIT.saturating_sub(selected_bytes) {
                        continue;
                    }
                    selected_bytes += size;
                    selected_meshes.insert(asset.id);
                }
                selected.push(CrossHlodProxy {
                    cells,
                    asset,
                    transform: Transform {
                        position,
                        ..Default::default()
                    },
                });
            }
        }
        Ok(CrossHlodSelection {
            proxies: selected,
            errors,
        })
    }
}
