//! Repeatable disk-backed virtual texture traversal on the standalone GPU path.
#![cfg(windows)]

use gana_core::{
    Material, MaterialTextureChannel, Mesh, MeshAsset, Scene, SceneObject, Texture, TextureUsage,
    Transform, VirtualTextureBinding,
};
use std::{
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "gana-virtual-profile-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "Requires an interactive Windows OpenGL session and writes temporary texture products"]
fn moving_virtual_texture_profile_gpu() {
    let scratch = Scratch::new();
    let pixels: Vec<u8> = (0..1024 * 1024u32)
        .flat_map(|i| {
            let x = i % 1024;
            let y = i / 1024;
            [(x ^ y) as u8, (x * 3) as u8, (y * 5) as u8, 255]
        })
        .collect();
    let image = Texture::new(1024, 1024, pixels).unwrap();
    let source = scratch.0.join("source.png");
    std::fs::write(&source, gana_assets::encode_png_texture(&image)).unwrap();
    let product = scratch.0.join("virtual-0");
    gana_assets::build_virtual_texture(&source, &product, 64, TextureUsage::Color).unwrap();
    for index in 1..4 {
        let destination = scratch.0.join(format!("virtual-{index}"));
        std::fs::create_dir(&destination).unwrap();
        for entry in std::fs::read_dir(&product).unwrap() {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), destination.join(entry.file_name())).unwrap();
        }
    }
    let mut scene = Scene::default();
    let mut assets = Vec::new();
    for index in 0..64 {
        // Distinct UV patches request different fine pages during traversal.
        let u = (index % 8) as f32 / 8.;
        let v = (index / 8) as f32 / 8.;
        let mesh = Mesh::new(
            vec![[-2., -2., 0.], [2., -2., 0.], [2., 2., 0.], [-2., 2., 0.]],
            vec![[0, 1, 2], [0, 2, 3]],
        )
        .unwrap()
        .with_materials(vec![Material::default()], vec![0, 0])
        .unwrap()
        .with_textures(
            vec![
                [u, v + 0.125],
                [u + 0.125, v + 0.125],
                [u + 0.125, v],
                [u, v],
            ],
            vec![Texture::new(1, 1, vec![255; 4]).unwrap()],
            vec![None],
        )
        .unwrap();
        let id = scene
            .add_asset(MeshAsset::new(format!("Panel {index}"), mesh).unwrap())
            .unwrap();
        scene
            .set_virtual_texture_binding(VirtualTextureBinding {
                mesh: id,
                material: 0,
                channel: MaterialTextureChannel::BaseColor,
                manifest: format!("virtual-{}/pages.gvt", index % 4),
            })
            .unwrap();
        assets.push(id);
    }
    for z in 0..4 {
        for x in 0..16 {
            let id = (z * 16 + x + 1) as u64;
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(assets[z * 16 + x]),
                material: None,
                name: format!("Panel {id}"),
                transform: Transform {
                    position: [x as f32 * 5., 3.6, 5. + z as f32 * 8.],
                    ..Default::default()
                },
            });
        }
    }
    let scene_path = scratch.0.join("profile.gana");
    gana_core::scene_io::save(&scene_path, &scene).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--scene")
        .arg(scene_path)
        .args(["--profile-frames", "180", "--profile-traverse", "60", "0"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(!stderr.contains("failed, using its fallback"), "{stderr}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut lines = stdout.lines();
    let header = lines
        .find(|line| line.starts_with("frame,cpu_render_ns,"))
        .unwrap();
    let fields: Vec<_> = header.split(',').collect();
    let index = |name: &str| fields.iter().position(|field| *field == name).unwrap();
    let mut cpu = Vec::new();
    let mut gpu = 0;
    let mut uploaded = 0u64;
    let mut evicted = 0u64;
    let mut page_bytes = 0u64;
    let mut table_bytes = 0u64;
    let mut regions = 0u64;
    let mut max_bias = 0u64;
    let mut frames = 0;
    for row in lines {
        let values: Vec<_> = row.split(',').collect();
        assert_eq!(values.len(), fields.len());
        let number = |name: &str| values[index(name)].parse::<u64>().unwrap();
        assert_eq!(number("frame"), frames);
        cpu.push(number("virtual_prepare_ns"));
        gpu += usize::from(!values[index("gpu_render_ns")].is_empty());
        uploaded += number("virtual_uploaded");
        evicted += number("virtual_evicted");
        page_bytes += number("virtual_page_bytes");
        table_bytes += number("virtual_table_bytes");
        regions += number("virtual_table_regions");
        max_bias = max_bias.max(number("virtual_max_mip_bias"));
        assert!(number("virtual_atlas_payload") > 0);
        assert!(number("virtual_table_payload") > 0);
        frames += 1;
    }
    assert_eq!(frames, 180);
    assert!(
        gpu > 0 && uploaded > 0 && page_bytes > 0 && table_bytes > 0,
        "{stderr}"
    );
    assert!(
        max_bias > 0 && regions > 0,
        "Traversal did not reach working-set pressure: {stderr}"
    );
    assert_eq!(page_bytes, uploaded * 64 * 64 * 4);
    assert_eq!(table_bytes % 4, 0);
    cpu.sort_unstable();
    println!("Virtual texture traversal: GPU samples {gpu}, uploads {uploaded}, evictions {evicted}, page bytes {page_bytes}, table bytes {table_bytes}, max global mip bias {max_bias}, CPU p95 {} ns\n{stderr}", cpu[(cpu.len() * 95).div_ceil(100) - 1]);
}
