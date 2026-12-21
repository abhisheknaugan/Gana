//! Staged HLOD baking for the editor. Results are applied only to the original snapshot.
use gana_core::{MeshAsset, Scene};
use gana_runtime::HlodGroup;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{self, Receiver, TryRecvError},
    Arc,
};

pub struct BakeResult {
    pub scene: Scene,
    pub groups: Vec<HlodGroup>,
    pub source_triangles: usize,
    pub result_triangles: usize,
    pub count: usize,
}

fn stage(
    scene: &Scene,
    groups: &[HlodGroup],
    indices: &[usize],
    simplify: bool,
    mut cancelled: impl FnMut() -> bool,
    mut completed: impl FnMut(),
) -> Result<BakeResult, String> {
    if indices.is_empty() || indices.len() > 64 {
        return Err("Bake between 1 and 64 HLOD groups".into());
    }
    let mut next_scene = scene.clone();
    let mut next_groups = groups.to_vec();
    let plan = gana_runtime::HlodBakePlan::new(scene, groups)?;
    let mut source_triangles = 0;
    let mut result_triangles = 0;
    let mut seen = std::collections::HashSet::new();
    for &index in indices {
        if cancelled() {
            return Err("HLOD bake cancelled".into());
        }
        let group = groups.get(index).ok_or("Missing HLOD group")?;
        if !seen.insert(index) {
            return Err("Duplicate HLOD group".into());
        }
        let (mut mesh, report) = plan.bake(group.id)?;
        source_triangles += report.triangles;
        if simplify {
            let (reduced, _) = [16, 8, 4, 2, 1]
                .into_iter()
                .find_map(|cells| mesh.generate_lod(cells).ok())
                .ok_or("No safe reduction found for this HLOD proxy")?;
            mesh = reduced;
        }
        result_triangles += mesh.triangles().len();
        next_groups[index].proxy_mesh =
            next_scene.add_asset(MeshAsset::new(format!("HLOD {} proxy", group.id), mesh)?)?;
        completed();
    }
    if cancelled() {
        return Err("HLOD bake cancelled".into());
    }
    gana_runtime::HlodTree::new(&next_scene, &next_groups)?;
    Ok(BakeResult {
        scene: next_scene,
        groups: next_groups,
        source_triangles,
        result_triangles,
        count: indices.len(),
    })
}

pub fn stage_selected(
    scene: &Scene,
    groups: &[HlodGroup],
    index: usize,
    simplify: bool,
) -> Result<BakeResult, String> {
    stage(scene, groups, &[index], simplify, || false, || {})
}

pub struct BakeJob {
    scene: Arc<Scene>,
    groups: Arc<Vec<HlodGroup>>,
    cancel: Arc<AtomicBool>,
    completed: Arc<AtomicUsize>,
    total: usize,
    reported: usize,
    result: Receiver<Result<BakeResult, String>>,
}

impl Drop for BakeJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl BakeJob {
    pub fn start(scene: &Scene, groups: &[HlodGroup], indices: Vec<usize>) -> Result<Self, String> {
        if indices.is_empty() || indices.len() > 64 {
            return Err("Bake between 1 and 64 HLOD groups".into());
        }
        let scene = Arc::new(scene.clone());
        let groups = Arc::new(groups.to_vec());
        let cancel = Arc::new(AtomicBool::new(false));
        let completed = Arc::new(AtomicUsize::new(0));
        let (sender, result) = mpsc::channel();
        let (source, tree, stop, progress) = (
            Arc::clone(&scene),
            Arc::clone(&groups),
            Arc::clone(&cancel),
            Arc::clone(&completed),
        );
        let total = indices.len();
        std::thread::Builder::new()
            .name("gana-hlod-bake".into())
            .spawn(move || {
                let result = stage(
                    &source,
                    &tree,
                    &indices,
                    false,
                    || stop.load(Ordering::Acquire),
                    || {
                        progress.fetch_add(1, Ordering::Release);
                    },
                );
                let _ = sender.send(result);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            scene,
            groups,
            cancel,
            completed,
            total,
            reported: 0,
            result,
        })
    }

    pub fn matches(&self, scene: &Scene, groups: &[HlodGroup]) -> bool {
        self.scene.as_ref() == scene && self.groups.as_slice() == groups
    }

    pub fn take_progress(&mut self) -> Option<(usize, usize)> {
        let completed = self.completed.load(Ordering::Acquire);
        if completed == self.reported {
            return None;
        }
        self.reported = completed;
        Some((completed, self.total))
    }

    pub fn poll(&self) -> Result<Option<BakeResult>, String> {
        match self.result.try_recv() {
            Ok(result) => result.map(Some),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err("HLOD bake worker stopped".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{Mesh, SceneObject, Transform};
    use std::cell::Cell;

    #[test]
    fn cancellation_between_groups_discards_the_stage() {
        let mut scene = Scene::default();
        let proxy = scene
            .add_asset(
                MeshAsset::new(
                    "Proxy".into(),
                    Mesh::new(
                        vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
                        vec![[0, 1, 2]],
                    )
                    .unwrap(),
                )
                .unwrap(),
            )
            .unwrap();
        let mut groups = Vec::new();
        for id in 1..=2 {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Object {id}"),
                transform: Transform::default(),
            });
            groups.push(HlodGroup {
                id,
                parent: None,
                objects: vec![id],
                proxy_mesh: proxy,
                transform: Transform::default(),
                min_distance: 50.,
            });
        }
        let original = scene.clone();
        let count = Cell::new(0);
        let result = stage(
            &scene,
            &groups,
            &[0, 1],
            false,
            || count.get() > 0,
            || count.set(count.get() + 1),
        );
        assert!(matches!(result, Err(ref error) if error.contains("cancelled")));
        assert_eq!(count.get(), 1);
        assert_eq!(scene, original);
        assert!(stage(&scene, &groups, &[0, 0], false, || false, || {}).is_err());
    }
}
