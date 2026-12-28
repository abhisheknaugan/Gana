use std::process::Command;
use std::time::SystemTime;

#[test]
fn cli_writes_tiles_and_refuses_existing_output() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("gana-texture-tiles-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let source = root.join("source.png");
    let pixels: Vec<_> = (0..19 * 9).flat_map(|i| [i as u8, 40, 90, 255]).collect();
    let image = gana_core::Texture::new(19, 9, pixels).unwrap();
    std::fs::write(&source, gana_assets::encode_png_texture(&image)).unwrap();
    let output = root.join("tiles");
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_gana_texture_tiles"))
            .arg(&source)
            .arg(&output)
            .arg("8")
            .output()
            .unwrap()
    };
    assert!(run().status.success());
    let manifest = std::fs::read_to_string(output.join("tiles.json")).unwrap();
    assert!(manifest.contains("\"width\": 19") && manifest.contains("tile-16-8.png"));
    let edge = gana_assets::import_png_texture(&output.join("tile-16-8.png")).unwrap();
    assert_eq!((edge.width(), edge.height()), (3, 1));
    assert_eq!(
        &edge.pixels()[..4],
        &image.pixels()[((8 * 19 + 16) * 4)..][..4]
    );
    assert!(!run().status.success());
    assert_eq!(
        std::fs::read_to_string(output.join("tiles.json")).unwrap(),
        manifest
    );
    let invalid = root.join("invalid");
    let result = Command::new(env!("CARGO_BIN_EXE_gana_texture_tiles"))
        .arg(root.join("missing.png"))
        .arg(&invalid)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(!invalid.exists());
    std::fs::remove_dir_all(root).unwrap();
}
