use gana_core::{scene_io, CellCoord, Scene, Transform, WorldCellCatalog, WorldSceneCells};
use std::{collections::BTreeMap, fmt::Write, io::Read, path::Path};

const HEADER: &str = "gana-world-changes 1";
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_CHANGES: usize = 100_000;

/// Persistent local transform overrides keyed by owning cell and object ID.
/// Overrides must remain inside the original cell coverage.
#[derive(Clone, Default)]
pub struct WorldChanges {
    transforms: BTreeMap<CellCoord, BTreeMap<u64, Transform>>,
}

impl WorldChanges {
    pub fn set_transform(
        &mut self,
        catalog: &WorldCellCatalog,
        cell: CellCoord,
        base: &Scene,
        object: u64,
        transform: Transform,
    ) -> Result<(), String> {
        Self::validate_transform(object, &transform)?;
        let count: usize = self.transforms.values().map(BTreeMap::len).sum();
        if count >= MAX_CHANGES
            && !self
                .transforms
                .get(&cell)
                .is_some_and(|m| m.contains_key(&object))
        {
            return Err("World change limit reached".into());
        }
        let mut next = self.clone();
        next.transforms
            .entry(cell)
            .or_default()
            .insert(object, transform);
        let mut candidate = base.clone();
        next.apply_to_cell(catalog, cell, &mut candidate)?;
        *self = next;
        Ok(())
    }

    fn validate_transform(id: u64, transform: &Transform) -> Result<(), String> {
        if id == 0
            || !transform
                .position
                .iter()
                .chain(&transform.rotation)
                .chain(&transform.scale)
                .all(|v| v.is_finite())
            || transform.scale.iter().any(|v| v.abs() < 0.000001)
        {
            return Err("Invalid world transform override".into());
        }
        Ok(())
    }

    pub fn remove(&mut self, cell: CellCoord, object: u64) -> bool {
        let Some(changes) = self.transforms.get_mut(&cell) else {
            return false;
        };
        let removed = changes.remove(&object).is_some();
        if changes.is_empty() {
            self.transforms.remove(&cell);
        }
        removed
    }

    pub fn validate_catalog(&self, catalog: &WorldCellCatalog) -> Result<(), String> {
        if self
            .transforms
            .keys()
            .any(|&cell| catalog.coverage(cell).is_none())
        {
            return Err("World changes reference an unknown cell".into());
        }
        Ok(())
    }

    /// Apply atomically. Moving ownership or extending catalog bounds requires rebuilding the world.
    pub fn apply_to_cell(
        &self,
        catalog: &WorldCellCatalog,
        cell: CellCoord,
        scene: &mut Scene,
    ) -> Result<(), String> {
        let Some(changes) = self.transforms.get(&cell) else {
            return Ok(());
        };
        let coverage = catalog.coverage(cell).ok_or("Unknown world cell")?;
        let mut next = scene.clone();
        let indices: BTreeMap<_, _> = next
            .objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o.id, i))
            .collect();
        for (&id, transform) in changes {
            Self::validate_transform(id, transform)?;
            let index = *indices
                .get(&id)
                .ok_or("World change references a missing object")?;
            next.objects[index].transform = transform.clone();
        }
        let split = WorldSceneCells::split(&next, catalog.cell_size())?;
        if split.coverage.len() != 1 || !split.coverage.contains_key(&cell) {
            return Err("World change moves an object to another owning cell".into());
        }
        let bounds = split.coverage[&cell];
        if (0..2).any(|i| bounds.min[i] < coverage.min[i] || bounds.max[i] > coverage.max[i]) {
            return Err("World change exceeds original cell coverage".into());
        }
        *scene = next;
        Ok(())
    }

    pub fn encode(&self) -> Result<String, String> {
        let mut text = format!("{HEADER}\n");
        for (&cell, changes) in &self.transforms {
            for (&id, t) in changes {
                Self::validate_transform(id, t)?;
                writeln!(
                    &mut text,
                    "transform {} {} {id} {} {} {} {} {} {} {} {} {}",
                    cell.x,
                    cell.z,
                    t.position[0],
                    t.position[1],
                    t.position[2],
                    t.rotation[0],
                    t.rotation[1],
                    t.rotation[2],
                    t.scale[0],
                    t.scale[1],
                    t.scale[2]
                )
                .map_err(|e| e.to_string())?;
            }
        }
        if text.len() > MAX_BYTES {
            return Err("World changes are too large".into());
        }
        Ok(text)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("World changes are too large".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err("Unsupported world changes".into());
        }
        let mut result = Self::default();
        let mut count = 0;
        for line in lines {
            let fields: Vec<_> = line.split_whitespace().collect();
            let ["transform", x, z, id, a, b, c, d, e, f, g, h, i] = fields.as_slice() else {
                return Err("Invalid world change".into());
            };
            let cell = CellCoord {
                x: x.parse().map_err(|_| "Invalid cell")?,
                z: z.parse().map_err(|_| "Invalid cell")?,
            };
            let id = id.parse().map_err(|_| "Invalid object ID")?;
            let number = |v: &str| v.parse::<f32>().map_err(|_| "Invalid transform");
            let transform = Transform {
                position: [number(a)?, number(b)?, number(c)?],
                rotation: [number(d)?, number(e)?, number(f)?],
                scale: [number(g)?, number(h)?, number(i)?],
            };
            Self::validate_transform(id, &transform)?;
            count += 1;
            if count > MAX_CHANGES
                || result
                    .transforms
                    .entry(cell)
                    .or_default()
                    .insert(id, transform)
                    .is_some()
            {
                return Err("Duplicate or excessive world changes".into());
            }
        }
        Ok(result)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        scene_io::save_text(path, &self.encode()?)
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut text = String::new();
        file.take(MAX_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        Self::decode(&text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{StreamConfig, StreamedWorld, WorldBundle};
    use gana_core::SceneObject;
    use std::time::{Duration, Instant, SystemTime};

    #[test]
    fn persistent_transforms_survive_streaming_and_reject_unsafe_moves() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-world-changes-{nonce}"));
        let scene = Scene {
            objects: [[1., 0., 1.], [8., 0., 8.], [21., 0., 1.]]
                .into_iter()
                .enumerate()
                .map(|(i, position)| SceneObject {
                    id: i as u64 + 1,
                    parent: None,
                    mesh: None,
                    material: None,
                    name: format!("Object {i}"),
                    transform: Transform {
                        position,
                        ..Default::default()
                    },
                })
                .collect(),
            ..Default::default()
        };
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let first = CellCoord { x: 0, z: 0 };
        let base = bundle.store.load(first).unwrap();
        let mut changes = WorldChanges::default();
        let moved = Transform {
            position: [2., 3., 2.],
            ..Default::default()
        };
        changes
            .set_transform(&bundle.catalog, first, &base, 1, moved.clone())
            .unwrap();
        let before = changes.encode().unwrap();
        let invalid = Transform {
            position: [12., 0., 1.],
            ..Default::default()
        };
        assert!(changes
            .set_transform(&bundle.catalog, first, &base, 1, invalid)
            .is_err());
        assert_eq!(changes.encode().unwrap(), before);
        assert!(WorldChanges::decode(
            "gana-world-changes 1\ntransform 0 0 1 NaN 0 0 0 0 0 1 1 1\n"
        )
        .is_err());
        let path = root.join("changes.gana-world-changes");
        changes.save(&path).unwrap();
        let loaded = WorldChanges::load(&path).unwrap();
        assert_eq!(loaded.encode().unwrap(), before);
        let mut world = StreamedWorld::with_changes(
            bundle,
            StreamConfig {
                load_distance: 0.,
                unload_distance: 0.,
                max_resident: 1,
                max_in_flight: 1,
            },
            loaded,
        )
        .unwrap();
        for (observer, expected) in [
            ([1., 1.], first),
            ([21., 1.], CellCoord { x: 2, z: 0 }),
            ([1., 1.], first),
        ] {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !world.cells().contains_key(&expected) {
                let update = world.update(observer).unwrap();
                assert!(update.failed.is_empty(), "{:?}", update.failed);
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            if expected == first {
                assert_eq!(
                    world.cells()[&first]
                        .objects
                        .iter()
                        .find(|o| o.id == 1)
                        .unwrap()
                        .transform,
                    moved
                );
            }
        }
        world.shutdown().unwrap();
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
