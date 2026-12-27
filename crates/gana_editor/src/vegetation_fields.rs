//! Scene vegetation authoring. Profiles and bindings are committed together.
use crate::{
    details::{Action, Row},
    editor::{Editor, Field},
};
use gana_core::{
    Scene, VegetationLod, VegetationMeshBinding, VegetationProfile, VegetationSettings,
    VegetationSpecies,
};

fn commit(e: &mut Editor, next: Scene) {
    match next.validate_vegetation_bindings() {
        Ok(()) if next != e.scene => {
            e.checkpoint();
            e.scene = next;
            e.status = "Vegetation profile updated".into();
        }
        Ok(()) => {}
        Err(error) => e.status = error,
    }
}

pub fn add_species(e: &mut Editor) {
    let Some(mesh) = e
        .selected
        .and_then(|i| e.scene.objects.get(i))
        .and_then(|o| o.mesh)
        .filter(|&id| e.scene.asset(id).is_some() && e.scene.terrain(id).is_none())
    else {
        e.status = "Select a non-terrain mesh first".into();
        return;
    };
    if e.scene
        .vegetation_mesh_bindings
        .iter()
        .any(|b| b.mesh == mesh)
    {
        e.status = "This mesh is already bound to vegetation".into();
        return;
    }
    let (settings, mut species, lod) = e.scene.vegetation_profile.as_ref().map_or_else(
        || {
            (
                VegetationSettings {
                    spacing: 4.,
                    density: 0.65,
                    max_slope_degrees: 35.,
                    seed: 1,
                },
                Vec::new(),
                VegetationLod::new(30., 75., 150., 0.35, 1).unwrap(),
            )
        },
        |p| (p.settings(), p.species().to_vec(), p.lod()),
    );
    let existing = species
        .iter()
        .find(|s| {
            !e.scene
                .vegetation_mesh_bindings
                .iter()
                .any(|b| b.species == s.id)
        })
        .map(|s| s.id);
    let id = if let Some(id) = existing {
        id
    } else {
        if species.len() >= 64 {
            e.status = "Vegetation species limit reached".into();
            return;
        }
        let id = (1..=64)
            .find(|id| !species.iter().any(|s| s.id == *id))
            .unwrap();
        species.push(VegetationSpecies {
            id,
            weight: 1.,
            scale: [0.8, 1.2],
        });
        id
    };
    let mut next = e.scene.clone();
    match VegetationProfile::new(settings, species, lod) {
        Ok(profile) => {
            next.vegetation_profile = Some(profile);
            next.vegetation_mesh_bindings
                .push(VegetationMeshBinding { species: id, mesh });
            commit(e, next);
        }
        Err(error) => e.status = error,
    }
}

pub fn remove_species(e: &mut Editor, id: u32) {
    let Some(profile) = &e.scene.vegetation_profile else {
        return;
    };
    let species: Vec<_> = profile
        .species()
        .iter()
        .copied()
        .filter(|s| s.id != id)
        .collect();
    if species.len() == profile.species().len() {
        return;
    }
    let mut next = e.scene.clone();
    next.vegetation_mesh_bindings.retain(|b| b.species != id);
    if species.is_empty() {
        next.vegetation_profile = None;
    } else {
        match VegetationProfile::new(profile.settings(), species, profile.lod()) {
            Ok(profile) => next.vegetation_profile = Some(profile),
            Err(error) => {
                e.status = error;
                return;
            }
        }
    }
    commit(e, next);
}

pub fn clear(e: &mut Editor) {
    let mut next = e.scene.clone();
    next.vegetation_profile = None;
    next.vegetation_mesh_bindings.clear();
    commit(e, next);
}

pub fn terrain_rows(scene: &Scene) -> Vec<Row> {
    let Some(profile) = &scene.vegetation_profile else {
        return vec![Row::Info("Select a mesh to add a vegetation species")];
    };
    let labels = [
        "Site spacing",
        "Density",
        "Maximum slope",
        "Scatter seed",
        "Near distance",
        "Sparse distance",
        "End distance",
        "Sparse density",
        "Detail seed",
    ];
    let mut rows: Vec<_> = labels
        .into_iter()
        .enumerate()
        .filter_map(|(i, label)| {
            value(scene, Field::Vegetation(i))
                .map(|v| Row::Property(label, v, Field::Vegetation(i)))
        })
        .collect();
    rows.push(Row::Action("Paint density", Action::PaintVegetation(true)));
    rows.push(Row::Action("Erase density", Action::PaintVegetation(false)));
    if scene.vegetation_density.is_some() {
        rows.push(Row::Action("Reset density", Action::ResetVegetationDensity));
    }
    for species in profile.species() {
        let mesh = scene
            .vegetation_mesh_bindings
            .iter()
            .find(|b| b.species == species.id)
            .and_then(|b| scene.asset(b.mesh))
            .map_or_else(|| "Unbound".into(), |a| a.name.clone());
        rows.push(Row::ReadOnly("Species mesh", mesh));
        for (i, label) in ["Weight", "Minimum scale", "Maximum scale"]
            .into_iter()
            .enumerate()
        {
            let field = Field::VegetationSpecies(species.id, i);
            if let Some(text) = value(scene, field) {
                rows.push(Row::Property(label, text, field));
            }
        }
        rows.push(Row::Action(
            "Remove species",
            Action::RemoveVegetationSpecies(species.id),
        ));
    }
    rows.push(Row::Action(
        "Clear vegetation profile",
        Action::ClearVegetation,
    ));
    rows
}

pub fn value(scene: &Scene, field: Field) -> Option<String> {
    let profile = scene.vegetation_profile.as_ref()?;
    let settings = profile.settings();
    let (distances, density, seed) = profile.lod().parameters();
    match field {
        Field::Vegetation(i) => match i {
            0 => Some(settings.spacing.to_string()),
            1 => Some(settings.density.to_string()),
            2 => Some(settings.max_slope_degrees.to_string()),
            3 => Some(settings.seed.to_string()),
            4..=6 => Some(distances[i - 4].to_string()),
            7 => Some(density.to_string()),
            8 => Some(seed.to_string()),
            _ => None,
        },
        Field::VegetationSpecies(id, i) => {
            let species = profile.species().iter().find(|s| s.id == id)?;
            match i {
                0 => Some(species.weight.to_string()),
                1..=2 => Some(species.scale[i - 1].to_string()),
                _ => None,
            }
        }
        _ => None,
    }
}

pub fn apply(scene: &Scene, field: Field, text: &str) -> Result<Scene, String> {
    let profile = scene
        .vegetation_profile
        .as_ref()
        .ok_or("Missing vegetation profile")?;
    let mut settings = profile.settings();
    let mut species = profile.species().to_vec();
    let (mut distances, mut density, mut seed) = profile.lod().parameters();
    let invalid = || "Invalid vegetation value".to_string();
    let number = || text.trim().parse::<f64>().map_err(|_| invalid());
    match field {
        Field::Vegetation(0) => settings.spacing = number()?,
        Field::Vegetation(1) => settings.density = number()?,
        Field::Vegetation(2) => settings.max_slope_degrees = number()?,
        Field::Vegetation(3) => settings.seed = text.trim().parse().map_err(|_| invalid())?,
        Field::Vegetation(i @ 4..=6) => distances[i - 4] = number()?,
        Field::Vegetation(7) => density = number()?,
        Field::Vegetation(8) => seed = text.trim().parse().map_err(|_| invalid())?,
        Field::VegetationSpecies(id, i) => {
            let s = species
                .iter_mut()
                .find(|s| s.id == id)
                .ok_or_else(invalid)?;
            match i {
                0 => s.weight = number()?,
                1..=2 => s.scale[i - 1] = number()?,
                _ => return Err(invalid()),
            }
        }
        _ => return Err(invalid()),
    }
    let lod = VegetationLod::new(distances[0], distances[1], distances[2], density, seed)?;
    let mut next = scene.clone();
    next.vegetation_profile = Some(VegetationProfile::new(settings, species, lod)?);
    next.validate_vegetation_bindings()?;
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{Mesh, MeshAsset, SceneObject, Transform};

    fn editor() -> Editor {
        let mut e = Editor::default();
        e.replace_scene(Scene::default(), None);
        for id in 1..=2 {
            let mesh = Mesh::new(
                vec![[0., 0., 0.], [id as f32, 0., 0.], [0., 1., 0.]],
                vec![[0, 1, 2]],
            )
            .unwrap();
            let asset = e
                .scene
                .add_asset(MeshAsset::new(format!("Tree {id}"), mesh).unwrap())
                .unwrap();
            e.scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(asset),
                material: None,
                name: format!("Tree {id}"),
                transform: Transform::default(),
            });
        }
        e.selected = Some(0);
        e
    }

    #[test]
    fn vegetation_bindings_and_edits_survive_save_play_and_undo() {
        let mut e = editor();
        add_species(&mut e);
        assert_eq!(e.scene.vegetation_mesh_bindings.len(), 1);
        add_species(&mut e);
        assert_eq!(e.scene.vegetation_mesh_bindings.len(), 1);
        e.selected = Some(1);
        add_species(&mut e);
        assert_eq!(e.scene.vegetation_mesh_bindings.len(), 2);
        let original = e.scene.clone();
        let next = apply(&e.scene, Field::Vegetation(3), "18446744073709551615").unwrap();
        assert_eq!(
            next.vegetation_profile.as_ref().unwrap().settings().seed,
            u64::MAX
        );
        assert!(apply(&next, Field::Vegetation(1), "1.1").is_err());
        assert!(apply(&next, Field::Vegetation(4), "100").is_err());
        assert!(apply(&next, Field::VegetationSpecies(1, 1), "2").is_err());
        e.checkpoint();
        e.scene = next;
        let encoded = gana_core::scene_io::encode(&e.scene).unwrap();
        let decoded = gana_core::scene_io::decode(&encoded).unwrap();
        assert_eq!(decoded.vegetation_profile, e.scene.vegetation_profile);
        assert_eq!(
            decoded.vegetation_mesh_bindings,
            e.scene.vegetation_mesh_bindings
        );
        assert!(
            gana_runtime::SceneVegetation::from_scene(&decoded, Default::default())
                .unwrap()
                .is_some()
        );
        e.undo();
        assert_eq!(e.scene, original);
        remove_species(&mut e, 1);
        assert_eq!(e.scene.vegetation_mesh_bindings.len(), 1);
        e.undo();
        assert_eq!(e.scene, original);
        clear(&mut e);
        assert!(e.scene.vegetation_profile.is_none());
        assert!(e.scene.vegetation_mesh_bindings.is_empty());
    }
}
