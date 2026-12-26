use crate::editor::{Command, Editor, Field};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    Assets,
    Create,
    #[default]
    Tools,
    Activity,
}

impl Tab {
    pub const ALL: [Self; 4] = [Self::Assets, Self::Create, Self::Tools, Self::Activity];
    pub fn name(self) -> &'static str {
        match self {
            Self::Assets => "Assets",
            Self::Create => "Create",
            Self::Tools => "Tools",
            Self::Activity => "Activity",
        }
    }
}

#[derive(Default)]
pub struct Browser {
    pub tab: Tab,
    pub query: String,
    pub scroll: usize,
    pub category: Option<&'static str>,
    pub all_actions: bool,
    pub notice: Option<&'static str>,
    pub activity: std::collections::VecDeque<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Object(usize),
    Mesh(u64),
    Project(usize),
    Create(Command),
    Run(Command),
    Category(&'static str),
    AllActions,
    Unavailable(&'static str),
    Workspace(crate::editor_chrome::Workspace, usize),
    Settings(bool),
    Commands,
    Activity,
}

pub const CATEGORIES: &[&str] = &[
    "Scene & objects",
    "World & terrain",
    "Animation",
    "Lighting",
    "Materials & rendering",
    "Audio & effects",
    "Scripting",
    "Interface & localization",
    "Cinematics",
    "Physics & navigation",
    "Networking",
    "Assets & pipeline",
];

fn category_description(name: &str) -> &'static str {
    match name {
        "Scene & objects" => "Objects and transforms",
        "World & terrain" => "Landscapes and water",
        "Animation" => "Characters and motion",
        "Lighting" => "Sun and scene lights",
        "Materials & rendering" => "Surfaces and rendering",
        "Audio & effects" => "Sound and particles",
        "Scripting" => "Visual graphs",
        "Interface & localization" => "UI and language",
        "Cinematics" => "Cameras and sequences",
        "Physics & navigation" => "Collision and paths",
        "Networking" => "Sessions and replication",
        "Assets & pipeline" => "Imports and project tools",
        _ => "Tool collection",
    }
}

fn category(id: &str) -> &'static str {
    let id = id.to_ascii_lowercase();
    let starts = |prefixes: &[&str]| prefixes.iter().any(|p| id.starts_with(p));
    if starts(&["character", "animation", "skeleton", "retarget"]) {
        "Animation"
    } else if starts(&[
        "terrain",
        "addterrain",
        "sculpt",
        "paint",
        "heightmap",
        "importheightmap",
        "exportheightmap",
        "generateterrain",
        "nextterrain",
        "drawterrain",
        "finishterrain",
        "cancelterrain",
        "widenterrain",
        "narrowterrain",
        "scatter",
        "brush",
        "water",
        "addwater",
        "editwater",
        "showwater",
        "togglewater",
        "gentlewater",
        "roughwater",
        "flatwater",
        "increasewater",
        "decreasewater",
        "scalewater",
        "rotatewater",
        "nextwater",
        "removewater",
        "pausewater",
        "stepwater",
    ]) {
        "World & terrain"
    } else if starts(&[
        "pointlight",
        "addpointlight",
        "editpointlight",
        "nextpointlight",
        "deletepointlight",
        "spotlight",
        "addspotlight",
        "editspotlight",
        "nextspotlight",
        "deletespotlight",
        "aimspotlight",
        "scenelighting",
        "environment",
        "lighting",
    ]) {
        "Lighting"
    } else if starts(&[
        "material",
        "editmaterial",
        "resetmaterial",
        "postprocessing",
        "togglebloom",
        "togglecontact",
        "toggleadaptive",
        "cycleadaptive",
        "decal",
        "bake",
        "editviewdecal",
        "resetviewdecal",
    ]) {
        "Materials & rendering"
    } else if starts(&[
        "audio",
        "previewaudio",
        "stopaudio",
        "attachaudio",
        "showaudio",
        "previewselectedaudio",
        "nextembeddedaudio",
        "toggleaudio",
        "editaudio",
        "removeaudio",
        "expandaudio",
        "contractaudio",
        "particle",
        "showparticle",
        "toggleparticle",
        "importparticle",
        "clearparticle",
        "previewparticle",
        "restartparticle",
        "burstparticle",
        "pauseparticle",
        "stepparticle",
        "editparticle",
    ]) {
        "Audio & effects"
    } else if starts(&["graph"]) {
        "Scripting"
    } else if starts(&[
        "ui",
        "previewui",
        "clearui",
        "localization",
        "editlocalization",
        "loadlocalization",
        "setlocalization",
        "removelocalization",
        "bindlocalization",
        "editscenelocalization",
        "removescenelocalization",
        "openlocalization",
        "savelocalization",
        "cyclelocalization",
    ]) {
        "Interface & localization"
    } else if starts(&[
        "cinematic",
        "editcinematic",
        "previewcinematic",
        "selectcinematic",
        "removecinematic",
        "addcinematic",
        "bindscenecinematic",
        "editscenecinematic",
        "removescenecinematic",
        "playscenecinematic",
        "savecinematic",
        "loadcinematic",
        "playcinematic",
        "stopcinematic",
        "camera",
        "togglecamerasequence",
        "editcamerasequence",
        "removeselectedcamera",
        "savecamera",
        "loadcamera",
        "capturecamera",
        "previewcamera",
        "cyclecamera",
        "clearcamera",
    ]) {
        "Cinematics"
    } else if starts(&[
        "box",
        "collider",
        "addbox",
        "togglemeshray",
        "togglecollider",
        "removebox",
        "growbox",
        "shrinkbox",
        "toggledynamic",
        "increasebox",
        "decreasebox",
        "togglebox",
        "togglephysics",
        "buildterrainnavigation",
        "clearnavigation",
        "savenavigation",
        "loadnavigation",
    ]) {
        "Physics & navigation"
    } else if starts(&[
        "project",
        "openasset",
        "showproject",
        "refreshproject",
        "index",
        "inspect",
        "saveproject",
        "loadproject",
        "cancelproject",
        "startproject",
        "stopproject",
        "reviewproject",
        "dismissproject",
        "reviewaffected",
        "reimport",
        "toggleautomatic",
        "cancelscene",
        "importmesh",
        "generatelod",
        "increasel",
        "decreasel",
        "removelod",
        "relinksource",
        "prefab",
        "saveprefab",
        "placeprefab",
        "syncprefab",
        "revertprefab",
        "applyprefab",
        "toggleprefab",
        "hlod",
        "world",
    ]) {
        "Assets & pipeline"
    } else {
        "Scene & objects"
    }
}

pub const CREATE: [(&str, Command); 6] = [
    ("Cube", Command::AddCube),
    ("Terrain", Command::AddTerrain),
    ("Water", Command::AddWater),
    ("Point light", Command::AddPointLight),
    ("Spot light", Command::AddSpotLight),
    ("Scene camera from view", Command::SetSceneCamera),
];

use crate::editor_chrome::Workspace as W;

/// Primary workflows appear before individual actions in each collection.
const WORKFLOWS: &[(&str, &str, Item, &str)] = &[
    ("World & terrain", "Terrain tools", Item::Workspace(W::Terrain, 0), "Workspace"),
    ("World & terrain", "Water editor", Item::Workspace(W::Effects, 2), "Workspace"),
    ("World & terrain", "World bundle preview", Item::Run(Command::WorldPreview), "Open source"),
    ("Animation", "Character animation", Item::Run(Command::CharacterPreview), "Open glTF character"),
    ("Lighting", "Scene lighting", Item::Workspace(W::Lighting, 0), "Workspace"),
    ("Lighting", "Environment and sun", Item::Workspace(W::Lighting, 1), "Scene"),
    ("Lighting", "Point lights", Item::Workspace(W::Lighting, 2), "Scene"),
    ("Lighting", "Spot lights", Item::Workspace(W::Lighting, 3), "Scene"),
    ("Materials & rendering", "Material properties", Item::Workspace(W::Materials, 0), "Selection"),
    ("Materials & rendering", "Post processing", Item::Workspace(W::Effects, 0), "Scene"),
    ("Audio & effects", "Audio properties", Item::Workspace(W::Audio, 0), "Selection"),
    ("Audio & effects", "Particle effects", Item::Workspace(W::Effects, 1), "Selection"),
    ("Scripting", "Visual scripting", Item::Workspace(W::Scripting, 0), "Workspace"),
    ("Interface & localization", "Edit scene UI", Item::Run(Command::UiEditScene), "Scene"),
    ("Interface & localization", "Open UI document", Item::Run(Command::UiOpen), "Open source"),
    ("Interface & localization", "Localization catalog", Item::Run(Command::OpenLocalization), "Open source"),
    ("Cinematics", "Edit scene cinematic", Item::Run(Command::EditSceneCinematic), "Scene"),
    ("Physics & navigation", "Terrain navigation preview", Item::Run(Command::BuildTerrainNavigation), "Selected terrain"),
    ("Networking", "Multiplayer sessions", Item::Unavailable("The runtime provides server and client endpoints. Editor session launch is not integrated yet."), "Runtime only"),
    ("Networking", "Replication & prediction", Item::Unavailable("Replication and prediction exist in the runtime. Live editor diagnostics are not integrated yet."), "Runtime only"),
    ("Assets & pipeline", "Project assets", Item::Run(Command::ShowProjectAssets), "Content"),
    ("Assets & pipeline", "Project settings", Item::Settings(true), "Project"),
    ("Scene & objects", "Editor preferences", Item::Settings(false), "Local editor"),
    ("Scene & objects", "All commands", Item::Commands, "Command search"),
];

impl Browser {
    pub fn record(&mut self, status: &str) {
        if !status.is_empty() && self.activity.back().map(String::as_str) != Some(status) {
            self.activity.push_back(status.to_owned());
            if self.activity.len() > 100 {
                self.activity.pop_front();
            }
        }
    }
    pub fn select_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.query.clear();
        self.scroll = 0;
        self.category = None;
        self.all_actions = false;
        self.notice = None;
    }
    pub fn select_category(&mut self, category: Option<&'static str>) {
        self.category = category;
        self.all_actions = false;
        self.notice = None;
        self.query.clear();
        self.scroll = 0;
    }
}

/// Return only the requested page while counting matches for the scrollbar.
pub fn page(e: &Editor, start: usize, limit: usize) -> (Vec<(Item, String, &'static str)>, usize) {
    let query = e
        .edit
        .as_ref()
        .filter(|edit| edit.field == Field::BrowserSearch)
        .map_or(e.browser.query.as_str(), |edit| edit.text.as_str())
        .trim()
        .to_lowercase();
    let mut result = Vec::new();
    let mut count = 0;
    let mut add = |item, name: &str, kind: &'static str| {
        if !query.is_empty()
            && !name.to_lowercase().contains(&query)
            && !kind.to_lowercase().contains(&query)
        {
            return;
        }
        if count >= start && result.len() < limit {
            result.push((item, name.to_owned(), kind));
        }
        count += 1;
    };
    match e.browser.tab {
        Tab::Assets => {
            for (i, o) in e.scene.objects.iter().enumerate() {
                let kind = if o.mesh.is_some_and(|id| e.scene.terrain(id).is_some()) {
                    "Terrain"
                } else if o.mesh.is_some() {
                    "Mesh instance"
                } else {
                    "Scene object"
                };
                add(Item::Object(i), &o.name, kind);
            }
            if let Some(catalog) = &e.project_catalog {
                for (i, asset) in catalog.assets.iter().enumerate() {
                    add(
                        Item::Project(i),
                        &asset.relative_path.to_string_lossy(),
                        "Project model",
                    );
                }
            }
            for asset in &e.scene.assets {
                if e.scene.terrain(asset.id).is_none() {
                    add(Item::Mesh(asset.id), &asset.name, "Mesh asset");
                }
            }
        }
        Tab::Create => {
            for (name, command) in CREATE {
                add(Item::Create(command), name, "Create in scene");
            }
        }
        Tab::Tools => {
            if e.browser.category.is_none() && query.is_empty() {
                for &name in CATEGORIES {
                    add(Item::Category(name), name, category_description(name));
                }
            } else {
                for &(group, name, item, kind) in WORKFLOWS {
                    if e.browser.category.is_none_or(|c| c == group) {
                        add(item, name, kind);
                    }
                }
                static CATALOG: std::sync::OnceLock<Vec<(Command, &'static str, &'static str)>> =
                    std::sync::OnceLock::new();
                let catalog = CATALOG.get_or_init(|| {
                    crate::editor::COMMANDS
                        .iter()
                        .map(|&(command, label, _)| {
                            let id = format!("{command:?}");
                            (command, label, category(&id))
                        })
                        .collect()
                });
                let collection_home =
                    e.browser.category.is_some() && query.is_empty() && !e.browser.all_actions;
                let mut promoted = 0;
                for &(command, label, group) in catalog {
                    let routine = [
                        "increase",
                        "decrease",
                        "next ",
                        "previous ",
                        "cycle ",
                        "toggle ",
                        "reset ",
                        "remove ",
                        "clear ",
                    ]
                    .iter()
                    .any(|prefix| label.to_ascii_lowercase().starts_with(prefix));
                    if e.browser.category.is_none_or(|c| c == group)
                        && (!collection_home || (!routine && promoted < 6))
                        && !WORKFLOWS
                            .iter()
                            .any(|&(_, _, item, _)| item == Item::Run(command))
                    {
                        add(Item::Run(command), label, group);
                        promoted += 1;
                    }
                }
                if collection_home {
                    add(Item::AllActions, "All actions", "Advanced controls");
                }
            }
        }
        Tab::Activity => {
            for event in e.browser.activity.iter().rev() {
                add(Item::Activity, event, "Editor event");
            }
        }
    }
    (result, count)
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub top: i32,
    pub width: i32,
    pub header: i32,
    pub columns: usize,
    pub cell_width: i32,
    pub rows: usize,
}

impl Layout {
    pub const CELL_HEIGHT: i32 = 42;
    pub fn tab_left(self) -> i32 {
        if self.width >= 760 {
            98
        } else {
            8
        }
    }
    pub fn tab_width(self) -> i32 {
        ((self.width - 16) / 4).min(78)
    }
    pub fn search_rect(self) -> crate::dock::FloatRect {
        if self.width >= 600 {
            crate::dock::FloatRect {
                x: self.width - 210,
                y: self.top + 5,
                width: 198,
                height: 24,
            }
        } else {
            crate::dock::FloatRect {
                x: 8,
                y: self.top + 58,
                width: self.width - 16,
                height: 24,
            }
        }
    }
    pub fn tab_at(self, x: i32, y: i32) -> Option<Tab> {
        if !(self.top + 4..self.top + 30).contains(&y) || x < self.tab_left() {
            return None;
        }
        Tab::ALL
            .get(((x - self.tab_left()) / self.tab_width()) as usize)
            .copied()
    }
    pub fn new(width: i32, height: i32, dock: crate::dock::Dock) -> Option<Self> {
        let width = dock.browser_width(width);
        let bottom = dock.bottom_pixels(height);
        let header = if width >= 600 { 58 } else { 88 };
        if bottom < header + Self::CELL_HEIGHT || width < 240 {
            return None;
        }
        let top = height - crate::editor::BOTTOM - bottom;
        let columns = match width {
            1500.. => 6,
            1000.. => 4,
            650.. => 3,
            430.. => 2,
            _ => 1,
        };
        Some(Self {
            top,
            width,
            header,
            columns,
            cell_width: (width - 16) / columns as i32,
            rows: ((bottom - header) / Self::CELL_HEIGHT).max(1) as usize,
        })
    }
    pub fn cell(self, index: usize) -> crate::dock::FloatRect {
        crate::dock::FloatRect {
            x: 8 + (index % self.columns) as i32 * self.cell_width,
            y: self.top + self.header + (index / self.columns) as i32 * Self::CELL_HEIGHT,
            width: self.cell_width - 6,
            height: Self::CELL_HEIGHT - 4,
        }
    }
    pub fn hit(self, x: i32, y: i32) -> Option<usize> {
        if y < self.top + self.header || x < 8 {
            return None;
        }
        let row = ((y - self.top - self.header) / Self::CELL_HEIGHT) as usize;
        let col = ((x - 8) / self.cell_width) as usize;
        if row >= self.rows || col >= self.columns {
            return None;
        }
        let index = row * self.columns + col;
        self.cell(index).contains(x, y).then_some(index)
    }
    pub fn visible(self) -> usize {
        self.rows * self.columns
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn collections_route_actions_and_keep_advanced_controls_reachable() {
        assert_eq!(category("ToggleCollider"), "Physics & navigation");
        assert_eq!(category("IncreaseLod"), "Assets & pipeline");
        assert_eq!(category("AddPointLight"), "Lighting");
        assert_eq!(category("GraphAddStart"), "Scripting");
        let mut editor = Editor::default();
        editor.browser.select_category(Some("World & terrain"));
        let (home, count) = page(&editor, 0, usize::MAX);
        assert!(home.iter().any(|(item, _, _)| *item == Item::AllActions));
        assert!(home.len() <= count && count <= 10);
        editor.browser.all_actions = true;
        assert!(page(&editor, 0, 0).1 > count);
        editor.browser.query = "terrain".into();
        let (results, _) = page(&editor, 0, 20);
        assert!(!results.is_empty());
        assert!(results.iter().all(|(_, name, kind)| {
            name.to_lowercase().contains("terrain") || kind.to_lowercase().contains("terrain")
        }));
    }

    #[test]
    fn header_controls_do_not_overlap_at_supported_widths() {
        for width in [240, 430, 599, 600, 759, 760, 1000, 1600] {
            let dock = crate::dock::Dock {
                bottom_height: 240,
                ..Default::default()
            };
            let layout = Layout::new(width, 800, dock).unwrap();
            for (i, tab) in Tab::ALL.into_iter().enumerate() {
                let x = layout.tab_left() + i as i32 * layout.tab_width() + 1;
                assert_eq!(layout.tab_at(x, layout.top + 8), Some(tab));
                assert!(!layout.search_rect().contains(x, layout.top + 8));
            }
        }
    }
    #[test]
    fn layout_hits_only_visible_cells() {
        let dock = crate::dock::Dock {
            bottom_height: 180,
            ..Default::default()
        };
        let layout = Layout::new(1000, 800, dock).unwrap();
        assert_eq!(layout.top, 800 - crate::editor::BOTTOM - 180);
        for i in 0..layout.visible() {
            let cell = layout.cell(i);
            assert_eq!(layout.hit(cell.x + 2, cell.y + 2), Some(i));
            assert_eq!(layout.hit(cell.x + cell.width + 1, cell.y + 2), None);
        }
        assert!(Layout::new(1000, 800, Default::default()).is_none());
    }
    #[test]
    fn activity_is_bounded_and_deduplicated() {
        let mut browser = Browser::default();
        for i in 0..110 {
            browser.record(&i.to_string());
        }
        browser.record("109");
        assert_eq!(browser.activity.len(), 100);
        assert_eq!(browser.activity.front().unwrap(), "10");
    }
}
