use crate::{CellCoord, PartitionBounds, Scene, WorldPartition};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A scene split by root ownership. Children stay with their root even across cell boundaries.
pub struct WorldSceneCells {
    pub cell_size: f64,
    /// Lighting, lights and the scene graph live here once for the whole world.
    pub global: Scene,
    pub cells: BTreeMap<CellCoord, Scene>,
    /// Actual horizontal extent of each cell's owned hierarchy, including overhangs.
    pub coverage: BTreeMap<CellCoord, PartitionBounds>,
}

impl WorldSceneCells {
    pub fn catalog(&self) -> Result<crate::WorldCellCatalog, String> {
        crate::WorldCellCatalog::new(self.cell_size, self.coverage.clone())
    }

    pub fn split(scene: &Scene, cell_size: f64) -> Result<Self, String> {
        scene.validate_assets()?;
        scene.validate_box_colliders()?;
        scene.validate_terrains()?;
        scene.validate_prefab_links()?;
        let index = WorldPartition::from_scene(scene, cell_size)?;
        let transforms = scene.world_transforms()?;
        let mut owners = HashMap::<u64, CellCoord>::new();
        let mut cells = BTreeMap::<CellCoord, Scene>::new();
        let mut coverage = BTreeMap::<CellCoord, PartitionBounds>::new();
        for (i, _) in scene.hierarchy_order()? {
            let object = &scene.objects[i];
            let cell = if let Some(parent) = object.parent {
                *owners.get(&parent).ok_or("Missing world parent")?
            } else {
                let p = transforms[i].translation;
                index.cell_at([p[0] as f64, p[2] as f64])?
            };
            owners.insert(object.id, cell);
            cells.entry(cell).or_default().objects.push(object.clone());
            let bounds = index.bounds(object.id).ok_or("Missing world bounds")?;
            coverage
                .entry(cell)
                .and_modify(|b| {
                    for axis in 0..2 {
                        b.min[axis] = b.min[axis].min(bounds.min[axis]);
                        b.max[axis] = b.max[axis].max(bounds.max[axis]);
                    }
                })
                .or_insert(bounds);
        }
        for collider in &scene.box_colliders {
            let cell = owners
                .get(&collider.object)
                .ok_or("Missing collider owner")?;
            cells
                .get_mut(cell)
                .ok_or("Missing world cell")?
                .box_colliders
                .push(*collider);
        }
        for link in &scene.prefab_links {
            let cell = owners.get(&link.root).ok_or("Missing prefab owner")?;
            if link
                .members
                .iter()
                .any(|m| owners.get(&m.object) != Some(cell))
            {
                return Err("Prefab members cross world root ownership".into());
            }
            cells
                .get_mut(cell)
                .ok_or("Missing world cell")?
                .prefab_links
                .push(link.clone());
        }
        let assets: HashMap<_, _> = scene.assets.iter().map(|a| (a.id, a)).collect();
        let sources: HashMap<_, _> = scene.asset_sources.iter().map(|s| (s.mesh, s)).collect();
        let terrains: HashMap<_, _> = scene.terrains.iter().map(|t| (t.mesh, t)).collect();
        let chains: HashMap<_, _> = scene.lod_chains.iter().map(|c| (c.base, c)).collect();
        for cell in cells.values_mut() {
            let bases: BTreeSet<_> = cell.objects.iter().filter_map(|o| o.mesh).collect();
            let mut meshes = bases.clone();
            for chain in bases.iter().filter_map(|id| chains.get(id)) {
                meshes.extend(chain.levels.iter().map(|l| l.mesh));
                cell.lod_chains.push((*chain).clone());
            }
            cell.assets = meshes
                .iter()
                .map(|id| {
                    assets
                        .get(id)
                        .map(|a| (*a).clone())
                        .ok_or("Missing world asset")
                })
                .collect::<Result<_, _>>()?;
            cell.asset_sources = meshes
                .iter()
                .filter_map(|id| sources.get(id).map(|s| (*s).clone()))
                .collect();
            cell.terrains = meshes
                .iter()
                .filter_map(|id| terrains.get(id).map(|t| (*t).clone()))
                .collect();
            cell.world_transforms()?;
            cell.validate_assets()?;
            cell.validate_box_colliders()?;
            cell.validate_terrains()?;
            cell.validate_prefab_links()?;
        }
        let global = Scene {
            lighting: scene.lighting,
            point_lights: scene.point_lights.clone(),
            spot_lights: scene.spot_lights.clone(),
            visual_graph: scene.visual_graph.clone(),
            ..Default::default()
        };
        Ok(Self {
            cell_size,
            global,
            cells,
            coverage,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SceneObject, Transform};

    #[test]
    fn split_keeps_hierarchies_and_records_overhangs() {
        let object = |id, parent, x| SceneObject {
            id,
            parent,
            mesh: None,
            material: None,
            name: format!("Object {id}"),
            transform: Transform {
                position: [x, 0., 1.],
                ..Default::default()
            },
        };
        let scene = Scene {
            objects: vec![
                object(1, None, 1.),
                object(2, Some(1), 20.),
                object(3, None, 15.),
            ],
            visual_graph: Some("gana-graph 1\nnode 1 start\n".into()),
            ..Default::default()
        };
        let split = WorldSceneCells::split(&scene, 10.).unwrap();
        let first = CellCoord { x: 0, z: 0 };
        assert_eq!(split.cells.len(), 2);
        assert_eq!(split.cells[&first].objects.len(), 2);
        assert_eq!(
            split.cells[&first].world_transforms().unwrap()[1].translation[0],
            21.
        );
        assert_eq!(split.coverage[&first].max[0], 21.5);
        assert_eq!(split.global.visual_graph, scene.visual_graph);
        assert!(split.cells[&first].visual_graph.is_none());
    }
}
