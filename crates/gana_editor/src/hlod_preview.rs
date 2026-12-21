use gana_core::Scene;
use gana_runtime::{HlodGroup, HlodSelection, HlodTree};

#[derive(Default)]
pub struct HlodPreview {
    groups: Vec<HlodGroup>,
    objects: Vec<u64>,
    assets: Vec<u64>,
    dynamic: Vec<u64>,
    tree: Option<HlodTree>,
}

impl HlodPreview {
    pub fn select(
        &mut self,
        scene: &Scene,
        groups: &[HlodGroup],
        camera: [f32; 3],
        visible: impl Fn(u64) -> bool,
    ) -> Result<HlodSelection, String> {
        let objects: Vec<_> = scene.objects.iter().map(|o| o.id).collect();
        let assets: Vec<_> = scene.assets.iter().map(|a| a.id).collect();
        let dynamic: Vec<_> = scene
            .box_colliders
            .iter()
            .filter(|c| c.body.is_some())
            .map(|c| c.object)
            .collect();
        if self.tree.is_none()
            || self.groups != groups
            || self.objects != objects
            || self.assets != assets
            || self.dynamic != dynamic
        {
            let tree = HlodTree::new(scene, groups)?;
            self.groups = groups.to_vec();
            self.objects = objects;
            self.assets = assets;
            self.dynamic = dynamic;
            self.tree = Some(tree);
        }
        self.tree
            .as_mut()
            .expect("validated HLOD tree")
            .select_visible(camera, visible)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Create a group from a selected root and its descendants.
pub fn group_from_selection(
    scene: &Scene,
    root: u64,
    distance: f32,
    existing: &[HlodGroup],
) -> Result<HlodGroup, String> {
    let object = scene
        .objects
        .iter()
        .find(|o| o.id == root)
        .ok_or("Missing HLOD root")?;
    if object.parent.is_some() {
        return Err("HLOD root must be a scene root".into());
    }
    let mesh = object.mesh.ok_or("HLOD root needs a proxy mesh")?;
    let order = scene.hierarchy_order()?;
    let mut members = std::collections::HashSet::from([root]);
    for (index, _) in order {
        let child = &scene.objects[index];
        if child.parent.is_some_and(|parent| members.contains(&parent)) {
            members.insert(child.id);
        }
    }
    if members.len() < 2 {
        return Err("HLOD root needs at least one child".into());
    }
    let id = existing
        .iter()
        .map(|g| g.id)
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or("HLOD ID limit reached")?;
    let mut objects: Vec<_> = members.into_iter().collect();
    objects.sort_unstable();
    let group = HlodGroup {
        id,
        parent: None,
        objects,
        proxy_mesh: mesh,
        transform: object.transform.clone(),
        min_distance: distance,
    };
    let mut groups = existing.to_vec();
    groups.push(group.clone());
    HlodTree::new(scene, &groups)?;
    Ok(group)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{Mesh, MeshAsset, SceneObject, Transform};

    #[test]
    fn creates_group_from_root_and_rejects_overlapping_groups() {
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let id = scene
            .add_asset(MeshAsset::new("Proxy".into(), mesh).unwrap())
            .unwrap();
        for (id_obj, parent) in [(1, None), (2, Some(1)), (3, Some(2))] {
            scene.objects.push(SceneObject {
                id: id_obj,
                parent,
                mesh: Some(id),
                material: None,
                name: format!("Object {id_obj}"),
                transform: Transform::default(),
            });
        }
        let group = group_from_selection(&scene, 1, 50., &[]).unwrap();
        assert_eq!(group.objects, [1, 2, 3]);
        assert!(group_from_selection(&scene, 1, 50., std::slice::from_ref(&group)).is_err());
        let mut preview = HlodPreview::default();
        assert_eq!(
            preview
                .select(&scene, &[group], [100., 0., 0.], |_| true)
                .unwrap()
                .proxies
                .len(),
            1
        );
    }
}
