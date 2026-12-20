use crate::Scene;
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub struct LodLevel {
    pub mesh: u64,
    /// World-space distance from the base mesh's transformed bounds center.
    pub min_distance: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LodChain {
    pub base: u64,
    pub levels: Vec<LodLevel>,
}

impl Scene {
    pub(crate) fn validate_lod_chains(&self) -> Result<(), String> {
        let assets: HashSet<_> = self.assets.iter().map(|a| a.id).collect();
        let mut bases = HashSet::new();
        for chain in &self.lod_chains {
            if !assets.contains(&chain.base)
                || !bases.insert(chain.base)
                || chain.levels.is_empty()
                || chain.levels.len() > 8
            {
                return Err("Invalid or duplicate LOD chain".into());
            }
        }
        for chain in &self.lod_chains {
            let mut seen = HashSet::new();
            let mut previous = 0.;
            for level in &chain.levels {
                if !assets.contains(&level.mesh)
                    || bases.contains(&level.mesh)
                    || !seen.insert(level.mesh)
                    || !level.min_distance.is_finite()
                    || level.min_distance <= previous
                {
                    return Err("Invalid LOD level or distance".into());
                }
                previous = level.min_distance;
            }
        }
        Ok(())
    }

    /// Add a chain, sharing an identical definition when importing a prefab.
    pub fn add_lod_chain(&mut self, chain: LodChain) -> Result<(), String> {
        if let Some(existing) = self.lod_chains.iter().find(|c| c.base == chain.base) {
            return if existing == &chain {
                Ok(())
            } else {
                Err("Conflicting LOD chain".into())
            };
        }
        self.lod_chains.push(chain);
        if let Err(error) = self.validate_lod_chains() {
            self.lod_chains.pop();
            return Err(error);
        }
        Ok(())
    }

    pub fn lod_mesh(&self, base: u64, distance: f32) -> u64 {
        if !distance.is_finite() || distance < 0. {
            return base;
        }
        self.lod_chains
            .iter()
            .find(|c| c.base == base)
            .and_then(|c| c.levels.iter().rev().find(|l| distance >= l.min_distance))
            .map_or(base, |l| l.mesh)
    }

    /// Keep the previous level within a 10% band around each switch distance.
    /// A missing or stale previous level starts at the ordinary distance threshold.
    pub fn lod_mesh_stable(&self, base: u64, distance: f32, previous: Option<u64>) -> u64 {
        if !distance.is_finite() || distance < 0. {
            return base;
        }
        let Some(chain) = self.lod_chains.iter().find(|c| c.base == base) else {
            return base;
        };
        let mut level = match previous {
            Some(id) if id == base => 0,
            Some(id) => match chain.levels.iter().position(|l| l.mesh == id) {
                Some(i) => i + 1,
                None => return self.lod_mesh(base, distance),
            },
            None => return self.lod_mesh(base, distance),
        };
        let distance = f64::from(distance);
        while level < chain.levels.len()
            && distance >= f64::from(chain.levels[level].min_distance) * 1.1
        {
            level += 1;
        }
        while level > 0 && distance < f64::from(chain.levels[level - 1].min_distance) * 0.9 {
            level -= 1;
        }
        if level == 0 {
            base
        } else {
            chain.levels[level - 1].mesh
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{scene_io, Mesh, MeshAsset};

    fn asset(size: f32) -> MeshAsset {
        MeshAsset::new(
            "Triangle".into(),
            Mesh::new(
                vec![[0., 0., 0.], [size, 0., 0.], [0., 1., 0.]],
                vec![[0, 1, 2]],
            )
            .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn chains_validate_select_and_round_trip() {
        let mut scene = Scene::default();
        let base = scene.add_asset(asset(1.)).unwrap();
        let low = scene.add_asset(asset(2.)).unwrap();
        let lowest = scene.add_asset(asset(3.)).unwrap();
        let chain = LodChain {
            base,
            levels: vec![
                LodLevel {
                    mesh: low,
                    min_distance: 10.,
                },
                LodLevel {
                    mesh: lowest,
                    min_distance: 30.,
                },
            ],
        };
        scene.add_lod_chain(chain.clone()).unwrap();
        scene.add_lod_chain(chain).unwrap();
        assert_eq!(scene.lod_mesh(base, 9.), base);
        assert_eq!(scene.lod_mesh(base, 10.), low);
        assert_eq!(scene.lod_mesh(base, 30.), lowest);
        assert_eq!(scene.lod_mesh(base, f32::NAN), base);
        assert_eq!(
            scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
            scene
        );
        let before = scene.clone();
        assert!(scene
            .add_lod_chain(LodChain {
                base: low,
                levels: vec![LodLevel {
                    mesh: base,
                    min_distance: 2.
                }]
            })
            .is_err());
        assert_eq!(scene, before);
    }

    #[test]
    fn stable_selection_avoids_threshold_flicker_and_handles_jumps() {
        let mut scene = Scene::default();
        let base = scene.add_asset(asset(1.)).unwrap();
        let low = scene.add_asset(asset(2.)).unwrap();
        let lowest = scene.add_asset(asset(3.)).unwrap();
        scene
            .add_lod_chain(LodChain {
                base,
                levels: vec![
                    LodLevel {
                        mesh: low,
                        min_distance: 10.,
                    },
                    LodLevel {
                        mesh: lowest,
                        min_distance: 30.,
                    },
                ],
            })
            .unwrap();
        assert_eq!(scene.lod_mesh_stable(base, 10.5, Some(base)), base);
        assert_eq!(scene.lod_mesh_stable(base, 11.1, Some(base)), low);
        assert_eq!(scene.lod_mesh_stable(base, 9.5, Some(low)), low);
        assert_eq!(scene.lod_mesh_stable(base, 8.9, Some(low)), base);
        assert_eq!(scene.lod_mesh_stable(base, 100., Some(base)), lowest);
        assert_eq!(scene.lod_mesh_stable(base, 0., Some(lowest)), base);
        assert_eq!(scene.lod_mesh_stable(base, 10., Some(999)), low);
        assert_eq!(scene.lod_mesh_stable(base, f32::NAN, Some(low)), base);
    }

    #[test]
    fn prefab_keeps_lod_assets_and_reimport_removes_stale_chain() {
        use crate::{prefab::Prefab, SceneObject, Transform};
        let mut scene = Scene::default();
        let base = scene.add_asset(asset(1.)).unwrap();
        let low = scene.add_asset(asset(2.)).unwrap();
        let source = scene.register_source(base, "model.glb".into()).unwrap();
        scene
            .add_lod_chain(LodChain {
                base,
                levels: vec![LodLevel {
                    mesh: low,
                    min_distance: 20.,
                }],
            })
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(base),
            material: None,
            name: "Model".into(),
            transform: Transform::default(),
        });
        let prefab = Prefab::from_scene(&scene, 1).unwrap();
        let prefab = Prefab::decode(&prefab.encode().unwrap()).unwrap();
        let mut target = Scene::default();
        prefab
            .instantiate(&mut target, Transform::default())
            .unwrap();
        assert_eq!(target.lod_mesh(base, 25.), low);
        assert!(target.asset(low).is_some());
        scene
            .reimport_source(source, asset(3.), "model.glb".into())
            .unwrap();
        assert!(scene.lod_chains.is_empty());
        assert!(scene.validate_assets().is_ok());
    }
}
