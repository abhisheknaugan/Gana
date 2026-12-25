//! Inspect visual graph reachability and optional scene behavior bindings.
use gana_core::{scene_io, Scene};
use gana_runtime::{Graph, SceneBehaviorBundle};
use std::{io::Read, path::Path};

fn read_scene(path: &Path) -> Result<Scene, String> {
    if path.is_dir() {
        return scene_io::load_bundle(path);
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut text = String::new();
    file.take(scene_io::MAX_SCENE_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    scene_io::decode(&text)
}

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_graph_inspect SCENE_OR_BUNDLE [BEHAVIOR_BUNDLE]";
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let (scene_path, behavior_path) = match args.as_slice() {
        [scene] => (scene, None),
        [scene, behaviors] => (scene, Some(behaviors)),
        _ => return Err(USAGE.into()),
    };
    let scene = read_scene(Path::new(scene_path))?;
    let graph = Graph::decode(
        scene
            .visual_graph
            .as_deref()
            .ok_or("Scene has no visual graph")?,
    )?;
    graph.validate_scene_references(&scene)?;
    let analysis = graph.analyze()?;
    println!("Event roots: {:?}", analysis.event_roots);
    println!("Reachable nodes: {:?}", analysis.reachable_nodes);
    println!("Unused nodes: {:?}", analysis.unused_nodes);
    println!("Read slots: {:?}", analysis.read_slots);
    println!("Written slots: {:?}", analysis.written_slots);
    if let Some(path) = behavior_path {
        let bundle = SceneBehaviorBundle::load(Path::new(path), &scene)?;
        let findings = bundle.graph_binding_findings(&scene)?;
        println!("Advisory binding findings: {}", findings.len());
        for finding in findings {
            println!("{finding:?}");
        }
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana graph inspection: {error}");
        std::process::exit(1);
    }
}
