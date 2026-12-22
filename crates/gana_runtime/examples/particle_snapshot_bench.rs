//! Compare scene cloning with a single-emitter snapshot on synthetic scenes.
use gana_core::{Scene, SceneObject, SceneParticleEmitter};
use gana_runtime::SceneParticles;
use std::{hint::black_box, time::Instant};

fn main() {
    let mut scene = Scene::default();
    for id in 1..=10_000 {
        scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: None,
            material: None,
            name: format!("Object {id}"),
            transform: Default::default(),
        });
    }
    scene.particle_emitters.push(SceneParticleEmitter {
        object: 1,
        seed: 42,
        autostart: false,
        settings: Default::default(),
    });
    let reverse = std::env::args().any(|arg| arg == "--reverse");
    let order = if reverse {
        [true, false]
    } else {
        [false, true]
    };
    for single in order {
        let start = Instant::now();
        for _ in 0..30 {
            if single {
                black_box(SceneParticles::for_object(black_box(&scene), 1, true).unwrap());
            } else {
                let mut copy = black_box(&scene).clone();
                copy.particle_emitters[0].autostart = true;
                black_box(SceneParticles::new(&copy).unwrap());
            }
        }
        println!(
            "single={single} objects={} mean_ms={:.3}",
            scene.objects.len(),
            start.elapsed().as_secs_f64() * 1000. / 30.
        );
    }
}
