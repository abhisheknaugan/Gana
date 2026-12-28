use crate::editor::Command;
use std::path::Path;

pub const TITLE_HEIGHT: i32 = 26;
pub const MENU_BOTTOM: i32 = 52;
pub const BUTTON_WIDTH: i32 = 42;
pub const MENU_WIDTHS: [i32; 7] = [42, 44, 42, 46, 50, 62, 66];
pub const ROW_HEIGHT: i32 = 27;
pub const POPUP_WIDTH: i32 = 244;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Command(Command),
    Commands,
    Workspace(Workspace),
    WorkspaceSection(Workspace, usize),
    ProjectSettings,
    EditorPreferences,
    ToggleBrowser,
    DockInspectorBottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(usize)]
pub enum Workspace {
    #[default]
    Scene,
    Materials,
    Lighting,
    Audio,
    Effects,
    Scripting,
    Terrain,
}

pub fn positioned_panel(
    e: &crate::editor::Editor,
    vx: i32,
    vw: i32,
    h: i32,
) -> crate::dock::FloatRect {
    let mut panel = workspace_panel(e.workspace, vx, vw, h);
    if let Some((_, action)) = workspace_empty(e) {
        panel.width = panel.width.min(300);
        panel.height = panel.height.min(if action.is_some() { 78 } else { 48 });
    }
    if let Some((dx, dy)) = e.workspace_positions[e.workspace as usize] {
        let bounds = panel;
        if e.workspace == Workspace::Terrain {
            panel.width = panel.width.min(crate::terrain_toolbar::panel_width(
                e.terrain_brush.is_some(),
                e.terrain_paint.is_some(),
            ));
        }
        let preferred_height = if workspace_empty(e).is_some() {
            panel.height
        } else {
            match e.workspace {
                Workspace::Materials => 354,
                Workspace::Terrain => crate::terrain_toolbar::panel_height(
                    panel.width,
                    e.terrain_brush.is_some(),
                    e.terrain_paint.is_some(),
                ),
                _ => 580,
            }
        };
        panel.height = panel.height.min(preferred_height);
        panel.x = bounds.x + dx;
        panel.y = bounds.y + dy;
        if !e.workspace_dragging {
            panel.x = panel.x.clamp(bounds.x, bounds.x + vw - panel.width);
            panel.y = panel
                .y
                .clamp(bounds.y, bounds.y + bounds.height - panel.height);
        }
    }
    panel
}

pub const MATERIAL_FIELDS: [(usize, i32, &str); 6] = [
    (3, 82, "Opacity"),
    (4, 140, "Roughness"),
    (5, 174, "Metallic"),
    (6, 242, "Emission red"),
    (7, 276, "Emission green"),
    (8, 310, "Emission blue"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderAction {
    Scene,
    Grid,
    Focus,
}

pub fn workspace_name(workspace: Workspace) -> &'static str {
    match workspace {
        Workspace::Scene => "Viewport",
        Workspace::Materials => "Materials",
        Workspace::Lighting => "Lighting",
        Workspace::Audio => "Audio",
        Workspace::Effects => "Effects",
        Workspace::Scripting => "Visual scripting",
        Workspace::Terrain => "Terrain",
    }
}

/// Coordinates are relative to the viewport and shared by drawing and input.
pub fn header_controls(
    width: i32,
    workspace: Workspace,
) -> Vec<(HeaderAction, &'static str, i32, i32)> {
    if workspace != Workspace::Scene {
        return vec![(HeaderAction::Scene, "‹ Scene", 8, 66)];
    }
    if width >= 340 {
        vec![
            (HeaderAction::Grid, "Grid", width - 120, 50),
            (HeaderAction::Focus, "Focus", width - 66, 58),
        ]
    } else {
        Vec::new()
    }
}
pub const WORKSPACE_BAR: i32 = 36;
pub const WORKSPACE_PANEL: i32 = 360;

pub const SCRIPT_CATEGORIES: [&str; 4] = ["Events", "Values", "Logic", "Actions"];
pub const SCRIPT_NODES: [&[(&str, Command)]; 4] = [
    &[
        ("On start", Command::GraphAddStart),
        ("On tick", Command::GraphAddTick),
        ("On interact", Command::GraphAddInteract),
        (
            "Interact with selected object",
            Command::GraphAddObjectInteract,
        ),
        ("On UI click", Command::GraphAddUiClick),
        ("Every N ticks", Command::GraphAddEveryTicks),
        ("After N ticks", Command::GraphAddAfterTicks),
        ("Cinematic marker", Command::GraphAddCinematicMarker),
        (
            "Named cinematic marker",
            Command::GraphAddNamedCinematicMarker,
        ),
    ],
    &[
        ("Number", Command::GraphAddNumber),
        ("Boolean", Command::GraphAddBool),
        ("Tick count", Command::GraphAddTickCount),
        ("Get variable", Command::GraphAddGet),
    ],
    &[
        ("Add", Command::GraphAddAdd),
        ("Subtract", Command::GraphAddSubtract),
        ("Multiply", Command::GraphAddMultiply),
        ("Divide", Command::GraphAddDivide),
        ("Not", Command::GraphAddNot),
        ("And", Command::GraphAddAnd),
        ("Or", Command::GraphAddOr),
        ("Greater than", Command::GraphAddGreater),
        ("Branch", Command::GraphAddBranch),
    ],
    &[
        ("Set variable", Command::GraphAddSet),
        ("Set selected object visible", Command::GraphAddVisible),
        ("Set sun intensity", Command::GraphAddSunIntensity),
        ("Set selected UI visible", Command::GraphAddUiVisible),
        ("Emit signal", Command::GraphAddEmit),
        ("Set locale", Command::GraphAddLocale),
        ("Play scene cinematic", Command::GraphAddSceneCinematic),
    ],
];

pub fn script_browser(viewport_x: i32, viewport_width: i32, height: i32) -> crate::dock::FloatRect {
    let width = viewport_width.min(230);
    crate::dock::FloatRect {
        x: viewport_x + viewport_width - width,
        y: crate::editor::TOP + WORKSPACE_BAR,
        width,
        height: (height - crate::editor::TOP - crate::editor::BOTTOM - WORKSPACE_BAR).max(1),
    }
}

pub fn orientation_axes(
    camera: crate::math::Camera,
    viewport_x: i32,
    viewport_width: i32,
) -> ([f32; 2], [[f32; 2]; 3]) {
    use crate::math::V3;
    let (right, up, _) = camera.basis();
    let center = [
        (viewport_x + viewport_width - 34) as f32,
        (crate::editor::TOP + WORKSPACE_BAR + 34) as f32,
    ];
    let axes = [V3(1., 0., 0.), V3(0., 1., 0.), V3(0., 0., 1.)].map(|axis| {
        [
            center[0] + axis.dot(right) * 19.,
            center[1] - axis.dot(up) * 19.,
        ]
    });
    (center, axes)
}

pub fn align_camera(camera: &mut crate::math::Camera, axis: usize) {
    use crate::math::V3;
    let direction = [V3(-1., 0., 0.), V3(0., -1., 0.), V3(0., 0., -1.)][axis];
    let focus = camera.position + camera.forward() * 5.;
    camera.yaw = direction.0.atan2(direction.2);
    camera.pitch = direction.1.clamp(-1., 1.).asin().clamp(-1.5, 1.5);
    camera.roll = 0.;
    camera.position = focus - camera.forward() * 5.;
}

pub fn header_at(
    x: i32,
    y: i32,
    viewport_x: i32,
    viewport_width: i32,
    workspace: Workspace,
) -> Option<HeaderAction> {
    if !(crate::editor::TOP..crate::editor::TOP + WORKSPACE_BAR).contains(&y) {
        return None;
    }
    let relative_x = x - viewport_x;
    header_controls(viewport_width, workspace)
        .into_iter()
        .find(|(_, _, left, width)| (*left..*left + *width).contains(&relative_x))
        .map(|(action, _, _, _)| action)
}

pub fn workspace_panel(
    workspace: Workspace,
    viewport_x: i32,
    viewport_width: i32,
    height: i32,
) -> crate::dock::FloatRect {
    let subbar = if matches!(workspace, Workspace::Lighting | Workspace::Effects) {
        32
    } else {
        0
    };
    crate::dock::FloatRect {
        x: viewport_x,
        y: crate::editor::TOP + WORKSPACE_BAR + subbar,
        width: viewport_width.min(if workspace == Workspace::Terrain {
            300
        } else {
            WORKSPACE_PANEL
        }),
        height: (height - crate::editor::TOP - crate::editor::BOTTOM - WORKSPACE_BAR - subbar)
            .max(1),
    }
}

pub fn sections(workspace: Workspace) -> &'static [&'static str] {
    match workspace {
        Workspace::Lighting => &["Scene", "Sky", "Points", "Spots"],
        Workspace::Effects => &["Rendering", "Particles", "Water"],
        _ => &[],
    }
}

pub fn section_at(workspace: Workspace, x: i32, y: i32, viewport_x: i32) -> Option<usize> {
    let top = crate::editor::TOP + WORKSPACE_BAR;
    if !(top..top + 32).contains(&y) || x < viewport_x + 8 {
        return None;
    }
    let index = ((x - viewport_x - 8) / 82) as usize;
    (index < sections(workspace).len()).then_some(index)
}

pub fn workspace_empty(e: &crate::editor::Editor) -> Option<(&'static str, Option<&'static str>)> {
    match (e.workspace, e.workspace_section) {
        (Workspace::Terrain, _) if !crate::terrain_toolbar::visible(e) => {
            Some(("Select a terrain in the Scene panel.", None))
        }
        (Workspace::Materials | Workspace::Audio, _) if e.selected.is_none() => {
            Some(("Select an object in the Scene panel.", None))
        }
        (Workspace::Materials, _)
            if e.selected
                .and_then(|i| e.scene.objects.get(i))
                .and_then(|o| o.mesh)
                .is_some_and(|id| e.scene.terrain(id).is_some()) =>
        {
            Some(("Use Terrain tools to edit terrain surfaces.", None))
        }
        (Workspace::Lighting, 2) if e.scene.point_lights.is_empty() => {
            Some(("No point lights in this scene.", Some("Add point light")))
        }
        (Workspace::Lighting, 3) if e.scene.spot_lights.is_empty() => {
            Some(("No spot lights in this scene.", Some("Add spot light")))
        }
        (Workspace::Effects, 1) if e.selected.is_none() => {
            Some(("Select an object for particle effects.", None))
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hover {
    Menu(usize),
    Tool(usize),
    Item(usize),
}

pub fn hover_at(x: i32, y: i32, width: i32, menu: Option<usize>) -> Option<Hover> {
    if let Some(index) = menu_at(x, y) {
        return Some(Hover::Menu(index));
    }
    if let Some(menu) = menu {
        if item_at(menu, x, y, width).is_some() {
            return Some(Hover::Item(((y - MENU_BOTTOM) / ROW_HEIGHT) as usize));
        }
        return None;
    }
    crate::tooltip::hit(x, y).map(Hover::Tool)
}

#[derive(Clone, Copy)]
pub struct Item {
    pub label: &'static str,
    pub action: Action,
}

const fn command(label: &'static str, command: Command) -> Item {
    Item {
        label,
        action: Action::Command(command),
    }
}

pub const MENUS: &[(&str, &[Item])] = &[
    (
        "File",
        &[
            command("New scene", Command::New),
            command("Open scene", Command::Open),
            command("Save scene", Command::Save),
            command("Save scene as", Command::SaveAs),
            command("Open scene bundle", Command::OpenBundle),
            command("Save scene as bundle", Command::SaveBundleAs),
            command("Import mesh", Command::ImportMesh),
            command("Import mesh sections", Command::ImportModelSections),
            command("Open asset folder", Command::OpenAssetFolder),
            command("Open disk-backed asset catalog", Command::OpenPagedCatalog),
        ],
    ),
    (
        "Edit",
        &[
            command("Undo", Command::Undo),
            command("Redo", Command::Redo),
            command("Duplicate selection", Command::Duplicate),
            command("Delete selection", Command::Delete),
            Item {
                label: "Project settings",
                action: Action::ProjectSettings,
            },
            Item {
                label: "Editor preferences",
                action: Action::EditorPreferences,
            },
        ],
    ),
    (
        "Add",
        &[
            command("Cube", Command::AddCube),
            command("Point light", Command::AddPointLight),
            command("Spot light", Command::AddSpotLight),
            command("Terrain", Command::AddTerrain),
            command("Water", Command::AddWater),
            command("Scene camera from view", Command::SetSceneCamera),
        ],
    ),
    (
        "View",
        &[
            command("Focus selection", Command::Focus),
            command("Toggle viewport grid", Command::ToggleGrid),
            command("Scene hierarchy", Command::ToggleScenePanel),
            Item {
                label: "Content browser",
                action: Action::ToggleBrowser,
            },
            command("Inspector", Command::ToggleInspectorPanel),
            command("Viewport diagnostics", Command::ToggleViewportDiagnostics),
            command("Reset layout", Command::ResetLayout),
        ],
    ),
    (
        "Tools",
        &[
            Item {
                label: "Lighting",
                action: Action::Workspace(Workspace::Lighting),
            },
            Item {
                label: "Environment and sun",
                action: Action::WorkspaceSection(Workspace::Lighting, 1),
            },
            Item {
                label: "Point lights",
                action: Action::WorkspaceSection(Workspace::Lighting, 2),
            },
            Item {
                label: "Spot lights",
                action: Action::WorkspaceSection(Workspace::Lighting, 3),
            },
            Item {
                label: "Materials",
                action: Action::Workspace(Workspace::Materials),
            },
            Item {
                label: "Audio",
                action: Action::Workspace(Workspace::Audio),
            },
            Item {
                label: "Post processing",
                action: Action::Workspace(Workspace::Effects),
            },
            Item {
                label: "Particles",
                action: Action::WorkspaceSection(Workspace::Effects, 1),
            },
            Item {
                label: "Water",
                action: Action::WorkspaceSection(Workspace::Effects, 2),
            },
            Item {
                label: "Terrain tools",
                action: Action::Workspace(Workspace::Terrain),
            },
            command("Export dependency snapshot", Command::SaveDependencyIndex),
            command(
                "Inspect dependency snapshot",
                Command::InspectDiskDependencyImpact,
            ),
            Item {
                label: "All commands",
                action: Action::Commands,
            },
        ],
    ),
    (
        "Editors",
        &[
            Item {
                label: "Visual scripting",
                action: Action::Workspace(Workspace::Scripting),
            },
            command("Character preview", Command::CharacterPreview),
            command("Edit scene UI", Command::UiEditScene),
            command("Open UI document", Command::UiOpen),
            command("Localization catalog", Command::OpenLocalization),
            command("Scene cinematic", Command::EditSceneCinematic),
            command("Terrain navigation", Command::BuildTerrainNavigation),
        ],
    ),
    (
        "Window",
        &[
            command("Dock inspector left", Command::DockInspectorLeft),
            command("Dock inspector right", Command::DockInspectorRight),
            Item {
                label: "Dock inspector at bottom",
                action: Action::DockInspectorBottom,
            },
            command("Float inspector", Command::FloatInspector),
            command("Detach inspector", Command::DetachInspector),
            command("Join inspector to scene", Command::JoinInspector),
        ],
    ),
];

pub fn menu_at(x: i32, y: i32) -> Option<usize> {
    if !(TITLE_HEIGHT..MENU_BOTTOM).contains(&y) || x < 8 {
        return None;
    }
    (0..MENUS.len()).find(|&i| (menu_x(i)..menu_x(i) + MENU_WIDTHS[i]).contains(&x))
}

pub fn menu_x(menu: usize) -> i32 {
    8 + MENU_WIDTHS[..menu].iter().sum::<i32>()
}

pub fn popup_x(menu: usize, width: i32) -> i32 {
    menu_x(menu).min((width - POPUP_WIDTH).max(0))
}

pub fn item_at(menu: usize, x: i32, y: i32, width: i32) -> Option<Action> {
    let left = popup_x(menu, width);
    if !(left..left + POPUP_WIDTH).contains(&x) || y < MENU_BOTTOM {
        return None;
    }
    MENUS
        .get(menu)?
        .1
        .get(((y - MENU_BOTTOM) / ROW_HEIGHT) as usize)
        .map(|i| i.action)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsPage {
    #[default]
    Closed,
    Project,
    Editor,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EnvironmentPreset {
    #[default]
    Daylight,
    Sunset,
    Night,
}

impl EnvironmentPreset {
    pub fn next(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Daylight, true) | (Self::Night, false) => Self::Sunset,
            (Self::Sunset, true) | (Self::Daylight, false) => Self::Night,
            (Self::Night, true) => Self::Daylight,
            (Self::Sunset, false) => Self::Daylight,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Daylight => "Daylight",
            Self::Sunset => "Sunset",
            Self::Night => "Night",
        }
    }
    pub fn lighting(self) -> gana_core::EnvironmentLighting {
        let mut lighting = match self {
            Self::Daylight => Default::default(),
            Self::Sunset => gana_core::EnvironmentLighting::sunset(),
            Self::Night => gana_core::EnvironmentLighting::night(),
        };
        lighting.background = true;
        if self == Self::Daylight {
            lighting.sky = [0.22, 0.48, 0.85];
            lighting.ground = [0.55, 0.68, 0.8];
        }
        lighting
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub camera_speed: f32,
    pub new_scene_environment: EnvironmentPreset,
    pub page: SettingsPage,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            camera_speed: 1.,
            new_scene_environment: EnvironmentPreset::Daylight,
            page: SettingsPage::Closed,
        }
    }
}

impl Settings {
    pub fn change_speed(&mut self, forward: bool) {
        self.camera_speed = (self.camera_speed * if forward { 2. } else { 0.5 }).clamp(0.25, 8.);
    }
    pub fn load(&mut self, project: &Path, preferences: &Path) {
        if let Ok(text) = std::fs::read_to_string(project) {
            self.new_scene_environment = match text.trim() {
                "sunset" => EnvironmentPreset::Sunset,
                "night" => EnvironmentPreset::Night,
                _ => EnvironmentPreset::Daylight,
            };
        }
        if let Ok(text) = std::fs::read_to_string(preferences) {
            if let Ok(speed) = text.trim().parse::<f32>() {
                if speed.is_finite() {
                    self.camera_speed = speed.clamp(0.25, 8.);
                }
            }
        }
    }
    pub fn save_project(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.new_scene_environment.label().to_lowercase())
    }
    pub fn save_preferences(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.camera_speed.to_string())
    }
}

pub fn settings_rect(width: i32, height: i32) -> (i32, i32, i32, i32) {
    let w = 440.min(width.max(1));
    let h = 184.min(height.max(1));
    ((width - w) / 2, (height - h) / 2, w, h)
}

pub fn picker_rect(width: i32, height: i32) -> (i32, i32, i32, i32) {
    let w = 360.min(width.max(1));
    let h = 310.min(height.max(1));
    ((width - w) / 2, (height - h) / 2, w, h)
}

pub fn hsv_to_rgb([h, s, v]: [f32; 3]) -> [f32; 3] {
    let h = h.rem_euclid(1.) * 6.;
    let c = v * s;
    let x = c * (1. - (h.rem_euclid(2.) - 1.).abs());
    let rgb = match h as u32 {
        0 => [c, x, 0.],
        1 => [x, c, 0.],
        2 => [0., c, x],
        3 => [0., x, c],
        4 => [x, 0., c],
        _ => [c, 0., x],
    };
    rgb.map(|n| n + v - c)
}

pub fn rgb_to_hsv([r, g, b]: [f32; 3]) -> [f32; 3] {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0. {
        0.
    } else if max == r {
        ((g - b) / d).rem_euclid(6.)
    } else if max == g {
        (b - r) / d + 2.
    } else {
        (r - g) / d + 4.
    };
    [h / 6., if max == 0. { 0. } else { d / max }, max]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragged_workspace_follows_pointer_beyond_dock_bounds() {
        let mut e = crate::editor::Editor::default();
        e.workspace = Workspace::Materials;
        e.workspace_positions[Workspace::Materials as usize] = Some((-80, 30));
        e.workspace_dragging = true;
        let bounds = workspace_panel(e.workspace, 100, 700, 800);
        let panel = positioned_panel(&e, 100, 700, 800);
        assert_eq!((panel.x, panel.y), (bounds.x - 80, bounds.y + 30));
        e.workspace_dragging = false;
        assert_eq!(positioned_panel(&e, 100, 700, 800).x, bounds.x);
    }
    #[test]
    fn menus_share_hit_geometry() {
        for (i, (_, items)) in MENUS.iter().enumerate() {
            assert_eq!(menu_at(menu_x(i), TITLE_HEIGHT), Some(i));
            for (row, item) in items.iter().enumerate() {
                assert_eq!(
                    item_at(
                        i,
                        popup_x(i, 800) + 1,
                        MENU_BOTTOM + row as i32 * ROW_HEIGHT,
                        800
                    ),
                    Some(item.action)
                );
            }
        }
        assert_eq!(menu_at(10, 0), None);
    }
    #[test]
    fn viewport_controls_and_sections_share_hit_geometry() {
        for viewport_width in [320, 510, 1000] {
            for (action, _, left, width) in header_controls(viewport_width, Workspace::Scene) {
                assert_eq!(
                    header_at(
                        100 + left,
                        crate::editor::TOP + 4,
                        100,
                        viewport_width,
                        Workspace::Scene
                    ),
                    Some(action)
                );
                assert!(left >= 0 && left + width <= viewport_width);
            }
            assert_eq!(
                header_at(
                    109,
                    crate::editor::TOP + 4,
                    100,
                    viewport_width,
                    Workspace::Terrain
                ),
                Some(HeaderAction::Scene)
            );
        }
        assert_eq!(
            section_at(
                Workspace::Lighting,
                110 + 82,
                crate::editor::TOP + WORKSPACE_BAR + 4,
                100
            ),
            Some(1)
        );
        let panel = workspace_panel(Workspace::Effects, 100, 600, 780);
        assert_eq!(panel.width, WORKSPACE_PANEL);
        assert_eq!(panel.y, crate::editor::TOP + WORKSPACE_BAR + 32);
    }

    #[test]
    fn camera_axis_alignment_preserves_focus() {
        for axis in 0..3 {
            let mut camera = crate::math::Camera::default();
            let focus = camera.position + camera.forward() * 5.;
            align_camera(&mut camera, axis);
            let after = camera.position + camera.forward() * 5.;
            assert!((after - focus).dot(after - focus) < 0.00001);
        }
    }
    #[test]
    fn settings_are_bounded_and_presets_cycle() {
        let mut settings = Settings::default();
        for _ in 0..20 {
            settings.change_speed(true);
        }
        assert_eq!(settings.camera_speed, 8.);
        for _ in 0..20 {
            settings.change_speed(false);
        }
        assert_eq!(settings.camera_speed, 0.25);
        assert_eq!(
            EnvironmentPreset::Night.next(true),
            EnvironmentPreset::Daylight
        );
        assert_eq!(
            EnvironmentPreset::Daylight.next(false),
            EnvironmentPreset::Night
        );
    }
    #[test]
    fn color_round_trips() {
        for rgb in [[1., 0., 0.], [0.2, 0.6, 0.9], [0.5; 3], [0.; 3]] {
            let result = hsv_to_rgb(rgb_to_hsv(rgb));
            assert!((0..3).all(|i| (result[i] - rgb[i]).abs() < 0.00001));
        }
    }
    #[test]
    fn settings_persist_independently() {
        let root = std::env::temp_dir().join(format!(
            "gana-settings-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let project = root.join("project");
        let preferences = root.join("preferences");
        let settings = Settings {
            camera_speed: 4.,
            new_scene_environment: EnvironmentPreset::Sunset,
            ..Default::default()
        };
        settings.save_project(&project).unwrap();
        settings.save_preferences(&preferences).unwrap();
        let mut loaded = Settings::default();
        loaded.load(&project, &preferences);
        assert_eq!(loaded.camera_speed, 4.);
        assert_eq!(loaded.new_scene_environment, EnvironmentPreset::Sunset);
        std::fs::remove_dir_all(root).unwrap();
    }
}
