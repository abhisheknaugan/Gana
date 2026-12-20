//! Export a playable scene beside a copy of the Windows player executable.
use gana_core::{scene_io, Scene};
use std::path::{Path, PathBuf};

/// Create a new game folder. Existing folders are never overwritten.
pub fn export(parent: &Path, executable: &Path, scene: &Scene) -> Result<PathBuf, String> {
    let data = scene_io::encode(scene)?;
    if !executable.is_file() {
        return Err("Player executable is missing".into());
    }
    let root = parent.join("Gana Game");
    std::fs::create_dir(&root).map_err(|e| format!("Cannot create game folder: {e}"))?;
    let bin = root.join("bin");
    let assets = root.join("assets");
    let player = bin.join("gana_player.exe");
    let level = assets.join("main.gana-scene");
    let result = (|| -> Result<(), String> {
        std::fs::create_dir(&bin).map_err(|e| e.to_string())?;
        std::fs::create_dir(&assets).map_err(|e| e.to_string())?;
        std::fs::copy(executable, &player).map_err(|e| e.to_string())?;
        scene_io::save_text(&level, &data)?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&level);
        let _ = std::fs::remove_file(&player);
        let _ = std::fs::remove_dir(&assets);
        let _ = std::fs::remove_dir(&bin);
        let _ = std::fs::remove_dir(&root);
        return Err(error);
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_player_and_scene_without_overwriting() {
        let root = std::env::temp_dir().join(format!("gana-export-test-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let exe = root.join("editor.exe");
        std::fs::write(&exe, b"test executable").unwrap();
        let game = export(&root, &exe, &Scene::default()).unwrap();
        assert!(game.join("bin/gana_player.exe").is_file());
        let data = std::fs::read_to_string(game.join("assets/main.gana-scene")).unwrap();
        assert_eq!(scene_io::decode(&data).unwrap(), Scene::default());
        assert!(export(&root, &exe, &Scene::default()).is_err());
        std::fs::remove_file(game.join("assets/main.gana-scene")).unwrap();
        std::fs::remove_file(game.join("bin/gana_player.exe")).unwrap();
        std::fs::remove_dir(game.join("assets")).unwrap();
        std::fs::remove_dir(game.join("bin")).unwrap();
        std::fs::remove_dir(game).unwrap();
        std::fs::remove_file(exe).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
