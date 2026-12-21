//! Compare repeated hierarchy validation with a shared validated bake plan.
use gana_core::{Mesh, MeshAsset, Scene, SceneObject, Transform};
use gana_runtime::{bake_hlod_hierarchy_proxy, HlodBakePlan, HlodGroup};
use std::hint::black_box;
use std::time::Instant;

fn main() -> Result<(), String> {
    let mut scene = Scene::default();
    let proxy = scene.add_asset(MeshAsset::new(
        "Placeholder".into(),
        Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )?,
    )?)?;
    let mut groups = Vec::new();
    for group in 0..64 {
        let mut objects = Vec::new();
        for member in 0..10 {
            let id = group * 10 + member + 1;
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Object {id}"),
                transform: Transform {
                    position: [id as f32, 0., 0.],
                    ..Default::default()
                },
            });
            objects.push(id);
        }
        groups.push(HlodGroup {
            id: group + 1,
            parent: None,
            objects,
            proxy_mesh: proxy,
            transform: Transform::default(),
            min_distance: 50.,
        });
    }
    let run = |shared: bool| -> Result<(f64, usize), String> {
        let start = Instant::now();
        let plan = if shared {
            Some(HlodBakePlan::new(&scene, &groups)?)
        } else {
            None
        };
        let mut triangles = 0;
        for group in &groups {
            let (mesh, report) = match &plan {
                Some(plan) => plan.bake(group.id)?,
                None => bake_hlod_hierarchy_proxy(&scene, &groups, group.id)?,
            };
            black_box(mesh);
            triangles += black_box(report.triangles);
        }
        Ok((start.elapsed().as_secs_f64() * 1000., triangles))
    };
    let mut baseline = Vec::new();
    let mut shared = Vec::new();
    for iteration in 0..5 {
        let order = if iteration % 2 == 0 {
            [false, true]
        } else {
            [true, false]
        };
        for use_plan in order {
            let (ms, triangles) = run(use_plan)?;
            if triangles != 7680 {
                return Err("Unexpected triangle count".into());
            }
            if use_plan {
                shared.push(ms);
            } else {
                baseline.push(ms);
            }
        }
    }
    baseline.sort_by(f64::total_cmp);
    shared.sort_by(f64::total_cmp);
    println!(
        "64 groups, 640 cubes: repeated {:.2} ms, shared {:.2} ms median",
        baseline[2], shared[2]
    );
    Ok(())
}
