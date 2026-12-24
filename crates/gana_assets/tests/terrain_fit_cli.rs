use gana_core::Texture;
use std::{
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn terrain_fit_cli_creates_png_without_overwriting() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("gana-fit-cli-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let input = root.join("source.png");
    let output = root.join("layer.png");
    let image = Texture::new(300, 150, [20, 80, 160, 128].repeat(300 * 150)).unwrap();
    let original = gana_assets::encode_png_texture(&image);
    std::fs::write(&input, &original).unwrap();
    let binary = env!("CARGO_BIN_EXE_gana_terrain_fit");
    let result = Command::new(binary)
        .arg(&input)
        .arg(&output)
        .arg("color")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let fitted = gana_assets::import_terrain_texture(&output).unwrap();
    assert_eq!((fitted.width(), fitted.height()), (256, 128));
    assert_eq!(&fitted.pixels()[..4], &[20, 80, 160, 128]);
    let small = root.join("small.png");
    let preview = Command::new(binary)
        .arg(&input)
        .arg(&small)
        .args(["normal", "--dry-run", "--max-side", "64"])
        .output()
        .unwrap();
    assert!(preview.status.success());
    assert!(String::from_utf8_lossy(&preview.stdout).contains("300x150 -> 64x32"));
    assert!(!small.exists());
    assert!(!Command::new(binary)
        .arg(&input)
        .arg(&small)
        .args(["normal", "--dry-run", "--dry-run"])
        .status()
        .unwrap()
        .success());
    assert!(Command::new(binary)
        .arg(&input)
        .arg(&small)
        .args(["color", "--max-side", "64"])
        .status()
        .unwrap()
        .success());
    let fitted = gana_assets::import_terrain_texture(&small).unwrap();
    assert_eq!((fitted.width(), fitted.height()), (64, 32));
    for bound in ["0", "257", "invalid"] {
        assert!(!Command::new(binary)
            .arg(&input)
            .arg(root.join("invalid.png"))
            .args(["data", "--max-side", bound])
            .status()
            .unwrap()
            .success());
    }
    assert!(!root.join("invalid.png").exists());
    let saved = std::fs::read(&output).unwrap();
    assert!(!Command::new(binary)
        .arg(&input)
        .arg(&output)
        .arg("color")
        .status()
        .unwrap()
        .success());
    assert!(!Command::new(binary)
        .arg(&input)
        .arg(&output)
        .arg("unknown")
        .status()
        .unwrap()
        .success());
    assert_eq!(std::fs::read(&input).unwrap(), original);
    assert_eq!(std::fs::read(&output).unwrap(), saved);
    std::fs::remove_file(input).unwrap();
    std::fs::remove_file(output).unwrap();
    std::fs::remove_file(small).unwrap();
    std::fs::remove_dir(root).unwrap();
}
