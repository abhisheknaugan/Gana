use std::{env, fs, path::Path};

fn home(id: &str) -> &'static str {
    match id {
        "CharacterPreview" => return "Animation / character preview / open source",
        "AddTerrain" => return "World / terrain / create",
        "ImportHeightmap" | "ExportHeightmap" => return "World / terrain / heightmap",
        "PaintVegetation" | "EraseVegetation" | "ResetVegetationDensity" => {
            return "World / terrain / vegetation";
        }
        "GenerateTerrainHills"
        | "NextTerrainSeed"
        | "TerrainAmplitudeUp"
        | "TerrainAmplitudeDown"
        | "TerrainWavelengthUp"
        | "TerrainWavelengthDown" => return "World / terrain / generate / noise",
        "DrawTerrainPath"
        | "FinishTerrainPath"
        | "CancelTerrainPath"
        | "RemovePathPoint"
        | "WiderTerrainPath"
        | "NarrowerTerrainPath" => return "World / terrain / paths",
        "DropToTerrain" => return "Scene / selection / placement",
        _ => {}
    }
    let groups: &[(&[&str], &str)] = &[
        (&["Graph"], "Scripting / node library"),
        (&["Ui", "PreviewUi", "ClearUi"], "UI authoring"),
        (
            &[
                "Localization",
                "EditLocalization",
                "LoadLocalization",
                "SetLocalization",
                "RemoveLocalization",
                "BindLocalization",
                "EditSceneLocalization",
                "RemoveSceneLocalization",
                "OpenLocalization",
                "SaveLocalization",
                "CycleLocalization",
            ],
            "Localization",
        ),
        (
            &[
                "Cinematic",
                "RemoveSelectedCinematic",
                "EditSelectedCinematic",
                "CameraSequence",
                "SceneCinematic",
                "EditCinematic",
                "PreviewCinematic",
                "SelectCinematic",
                "RemoveCinematic",
                "AddCinematic",
                "BindSceneCinematic",
                "EditSceneCinematic",
                "RemoveSceneCinematic",
                "PlaySceneCinematic",
                "SaveCinematic",
                "LoadCinematic",
                "PlayCinematic",
                "StopCinematic",
                "ToggleCameraSequence",
                "EditCameraSequence",
                "RemoveSelectedCamera",
                "SaveCamera",
                "LoadCamera",
                "CaptureCamera",
                "PreviewCamera",
                "CycleCamera",
                "ClearCameraSequence",
            ],
            "Cinematics / timeline",
        ),
        (
            &[
                "Audio",
                "PreviewAudio",
                "StopAudio",
                "AttachAudio",
                "ShowAudio",
                "PreviewSelectedAudio",
                "NextEmbeddedAudio",
                "ToggleAudio",
                "EditAudio",
                "CycleAudio",
                "RemoveAudio",
                "ExpandAudio",
                "ContractAudio",
            ],
            "Audio / Details",
        ),
        (
            &[
                "Particle",
                "ShowParticle",
                "ToggleParticle",
                "ImportParticle",
                "ClearParticle",
                "PreviewParticle",
                "RestartParticle",
                "BurstParticle",
                "PauseParticle",
                "StepParticle",
                "EditParticle",
            ],
            "Effects / particles",
        ),
        (
            &[
                "Water",
                "ToggleWater",
                "GentleWater",
                "RoughWater",
                "FlatWater",
                "IncreaseWater",
                "DecreaseWater",
                "ScaleWater",
                "RotateWater",
                "NextWater",
                "AddWater",
                "RemoveWater",
                "EditWater",
                "ShowWater",
                "PauseWater",
                "StepWater",
            ],
            "Effects / water",
        ),
        (
            &[
                "Decal",
                "BakeTopDecal",
                "BakeViewDecal",
                "EditViewDecal",
                "ResetViewDecal",
                "UseDecal",
                "ClearDecal",
                "ImportDecal",
                "ToggleDecal",
                "FreezeDecal",
                "ReleaseDecal",
                "NudgeDecal",
                "RotateDecal",
                "BakeFrozenDecal",
                "EditDecal",
                "ResetDecal",
            ],
            "Effects / decals",
        ),
        (
            &[
                "Terrain",
                "AddTerrain",
                "Sculpt",
                "Paint",
                "ImportHeightmap",
                "ExportHeightmap",
                "ImportLayer",
                "ClearLayer",
                "FewerTiles",
                "MoreTiles",
                "DropToTerrain",
                "Scatter",
                "GenerateTerrain",
                "NextTerrain",
                "DrawTerrain",
                "FinishTerrain",
                "CancelTerrain",
                "RemovePath",
                "WiderTerrain",
                "NarrowerTerrain",
                "Brush",
            ],
            "Terrain / tools",
        ),
        (
            &[
                "Box",
                "Collider",
                "AddBox",
                "ToggleMeshRay",
                "ToggleCollider",
                "RemoveBox",
                "GrowBox",
                "ShrinkBox",
                "ToggleDynamic",
                "IncreaseBox",
                "DecreaseBox",
                "ToggleBox",
                "IncreaseWaterDensity",
                "DecreaseWaterDensity",
                "ToggleWaterDrag",
                "TogglePhysics",
            ],
            "Details / Collision",
        ),
        (
            &[
                "Lighting",
                "SceneLighting",
                "Environment",
                "PostProcessing",
                "AddPointLight",
                "EditPointLights",
                "NextPointLight",
                "DeletePointLight",
                "AddSpotLight",
                "EditSpotLights",
                "NextSpotLight",
                "DeleteSpotLight",
                "AimSpotLight",
            ],
            "Lighting / environment",
        ),
        (&["Hlod"], "World / HLOD"),
        (
            &[
                "World",
                "BuildTerrainNavigation",
                "ClearNavigation",
                "SaveNavigation",
                "LoadNavigation",
            ],
            "World / navigation",
        ),
        (
            &[
                "Project",
                "OpenAsset",
                "ShowProject",
                "RefreshProject",
                "IndexProject",
                "InspectProject",
                "InspectDependency",
                "SaveProject",
                "LoadProject",
                "IndexAllProject",
                "CancelProject",
                "StartProject",
                "StopProject",
                "ReviewProject",
                "DismissProject",
                "ReviewAffected",
                "ReimportAffected",
                "ToggleAutomaticScene",
                "CancelScene",
                "ImportMesh",
                "GenerateLod",
                "IncreaseLod",
                "DecreaseLod",
                "RemoveLod",
                "ReimportSource",
                "RelinkSource",
                "InspectDependencies",
                "SavePrefab",
                "PlacePrefab",
                "SyncPrefab",
                "RevertPrefab",
                "ApplyPrefab",
                "TogglePrefab",
            ],
            "Assets / project browser",
        ),
        (
            &[
                "SceneCamera",
                "SetSceneCamera",
                "ClearSceneCamera",
                "ViewSceneCamera",
                "EditSceneCamera",
                "SetPlayerStart",
                "ClearPlayerStart",
                "TogglePlayer",
                "ToggleInteraction",
                "PlayScene",
                "ExportPlayer",
                "PausePlay",
                "StopPlay",
                "StepPlay",
            ],
            "Scene / play and cameras",
        ),
        (
            &[
                "Dock",
                "TogglePanels",
                "ToggleScenePanel",
                "ToggleInspector",
                "JoinInspector",
                "FloatInspector",
                "DetachInspector",
                "ResetLayout",
            ],
            "Window / layout",
        ),
        (
            &[
                "ToggleBloom",
                "ToggleViewport",
                "ToggleGrid",
                "ToggleAdaptive",
                "CycleAdaptive",
                "ToggleContact",
            ],
            "View / viewport",
        ),
    ];
    for (prefixes, target) in groups {
        if prefixes.iter().any(|p| id.starts_with(p)) {
            return target;
        }
    }
    match id {
        "New" | "Open" | "Save" | "SaveAs" => "File / scene",
        "Duplicate" | "Delete" | "Undo" | "Redo" => "Edit / selection",
        "Focus" | "Move" | "Rotate" | "Scale" | "ToggleSnap" | "SetParent" | "ClearParent"
        | "SetParentLocal" | "ClearParentLocal" | "SelectObjectParent" | "AddCube" => {
            "Scene / viewport and hierarchy"
        }
        _ => "Review placement",
    }
}

fn main() {
    let source =
        fs::read_to_string("crates/gana_editor/src/editor.rs").expect("read editor source");
    let table = source
        .split_once("pub static COMMANDS:")
        .expect("command table")
        .1
        .split_once("\n];")
        .expect("end of table")
        .0;
    let mut output = String::from("# Editor command placement inventory\n\nGenerated by `tools/editor_ui_inventory.rs`. Every row is currently available through command search. The home column is a proposed primary route, and does not establish that a dedicated control exists. See [the UI architecture](editor-ux-architecture.md) for implementation status.\n\n| Command | Search label | Proposed home |\n| --- | --- | --- |\n");
    let mut count = 0;
    for part in table.split("Command::").skip(1) {
        let id: String = part
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let label = part.split('"').nth(1).expect("command label");
        output.push_str(&format!(
            "| `{id}` | {} | {} |\n",
            label.replace('|', "\\|"),
            home(&id)
        ));
        count += 1;
    }
    assert!(count > 400, "unexpected command count {}", count);
    let path = Path::new("docs/editor-command-inventory.md");
    if env::args().any(|a| a == "--check") {
        assert_eq!(
            fs::read_to_string(path)
                .expect("read inventory")
                .replace("\r\n", "\n"),
            output,
            "regenerate inventory"
        );
    } else {
        fs::write(path, output).expect("write inventory");
    }
    println!("{count} editor commands mapped");
}
