use gana_core::Scene;

fn main() {
    let scene = Scene::default();
    println!(
        "Gana editor foundation: {} scene objects",
        scene.objects.len()
    );
}
