use crate::editor::{Editor, Field};

pub const SEARCH_Y: i32 = 298;
pub const CONTENT_Y: i32 = 332;
pub const ROW_HEIGHT: i32 = 26;

const VIRTUAL_CHANNELS: [(gana_core::MaterialTextureChannel, &str); 5] = [
    (
        gana_core::MaterialTextureChannel::BaseColor,
        "Base color map",
    ),
    (gana_core::MaterialTextureChannel::Normal, "Normal map"),
    (
        gana_core::MaterialTextureChannel::MetallicRoughness,
        "Metallic and roughness map",
    ),
    (gana_core::MaterialTextureChannel::Emissive, "Emissive map"),
    (
        gana_core::MaterialTextureChannel::Occlusion,
        "Occlusion map",
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Asset,
    Object,
    Transform,
    Collision,
    Material,
    Audio,
    AudioZone,
    Particles,
    Terrain,
    Components,
    Emission,
    ColorChannels,
    Vegetation,
    Light,
    Cone,
    ReflectionProbe,
}

impl Section {
    fn bit(self) -> u16 {
        1 << self as u8
    }
}

pub struct Details {
    pub query: String,
    pub scroll: usize,
    pub asset: Option<u64>,
    pub material_slot: Option<(u64, u32)>,
    pub asset_mode: bool,
    pub project_mode: bool,
    collapsed: u16,
}

impl Default for Details {
    fn default() -> Self {
        Self {
            query: String::new(),
            scroll: 0,
            asset: None,
            material_slot: None,
            asset_mode: false,
            project_mode: false,
            collapsed: Section::Particles.bit()
                | Section::Components.bit()
                | Section::Emission.bit()
                | Section::ColorChannels.bit(),
        }
    }
}

impl Details {
    pub fn toggle(&mut self, section: Section) {
        self.collapsed ^= section.bit();
        self.scroll = 0;
    }
    fn collapsed(&self, section: Section) -> bool {
        self.collapsed & section.bit() != 0
    }
    pub fn scroll_by(&mut self, delta: i32, count: usize, visible: usize) {
        self.scroll =
            (self.scroll as i32 + delta).clamp(0, count.saturating_sub(visible) as i32) as usize;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    PlaceAsset,
    ImportModel,
    InspectDiskImpact,
    PreviewContentAudio,
    AttachContentAudio,
    UseContentDecal,
    BuildContentVirtualTexture(gana_core::TextureUsage),
    InspectMeshMaterials(u64),
    InspectMaterialSlot(u64, u32),
    CloseMaterialSlot,
    AssignVirtualTexture(u64, u32, gana_core::MaterialTextureChannel),
    RemoveVirtualTexture(u64, u32, gana_core::MaterialTextureChannel),
    AddBox,
    RemoveBox,
    ResetCollisionFilter,
    AddDistanceLimit,
    RemoveDistanceLimit(usize),
    AddVegetationSpecies,
    RemoveVegetationSpecies(u32),
    ClearVegetation,
    PaintVegetation(bool),
    ResetVegetationDensity,
    Trigger,
    Dynamic,
    MeshRay,
    Buoyancy,
    OpenMaterial,
    OpenAudio,
    AudioZone,
    AttachAudio,
    AudioLoop,
    AudioSpatial,
    ChooseColor,
    Particles,
    OpenParticles,
    OpenTerrain,
    DeleteSceneLight,
    OpenLighting,
    OpenEnvironment,
    AddPointLight,
    AddSpotLight,
    AddReflectionProbe,
    RemoveReflectionProbe,
}

#[derive(Clone, Debug)]
pub enum Row {
    Section(Section, &'static str, bool),
    Property(&'static str, String, Field),
    Action(&'static str, Action),
    Info(&'static str),
    ReadOnly(&'static str, String),
}

#[derive(Clone, Debug)]
pub enum Hit {
    Search,
    Row(Row),
}

pub fn detached_geometry(width: i32, height: i32) -> crate::dock::Geometry {
    crate::dock::Geometry {
        bottom_height: 0,
        viewport_x: 0,
        viewport_width: 0,
        panel_x: None,
        panel_width: width,
        inspector_x: Some(0),
        inspector_offset: -264,
        floating: Some(crate::dock::FloatRect {
            x: 0,
            y: 0,
            width,
            height,
        }),
    }
}

pub fn content_bounds(g: crate::dock::Geometry, height: i32) -> (i32, i32, i32) {
    let offset = g.inspector_offset
        + if g.floating.is_none() {
            crate::editor::PANEL_SHIFT
        } else {
            0
        };
    let bottom = g
        .floating
        .map_or(height - crate::editor::BOTTOM - g.bottom_height, |r| {
            r.y + r.height
        });
    (offset, (CONTENT_Y + offset).max(0), bottom)
}

pub fn hit(e: &Editor, g: crate::dock::Geometry, height: i32, x: i32, y: i32) -> Option<Hit> {
    if !active(e) {
        return None;
    }
    let left = g.inspector_x?;
    if !(left..left + g.panel_width).contains(&x) {
        return None;
    }
    let (offset, top, bottom) = content_bounds(g, height);
    if (SEARCH_Y + offset..SEARCH_Y + offset + 26).contains(&y) {
        return Some(Hit::Search);
    }
    if !(top..bottom).contains(&y) {
        return None;
    }
    let rows = rows(e);
    let visible = ((bottom - top).max(0) / ROW_HEIGHT) as usize;
    let scroll = e
        .details
        .scroll
        .min(rows.len().saturating_sub(visible.max(1)));
    let row = ((y - top) / ROW_HEIGHT) as usize;
    if row >= visible {
        return None;
    }
    let item = rows.get(scroll + row)?.clone();
    if matches!(item, Row::Property(..)) && x < left + (g.panel_width as f32 * 0.53) as i32 {
        return None;
    }
    Some(Hit::Row(item))
}

pub fn active(e: &Editor) -> bool {
    e.workspace == crate::editor_chrome::Workspace::Scene
        && !e.lighting_view
        && !e.material_view
        && !e.audio_view
        && !e.water_view
        && e.particle_page.is_none()
}

pub fn rows(e: &Editor) -> Vec<Row> {
    let query = e
        .edit
        .as_ref()
        .filter(|v| v.field == Field::DetailsSearch)
        .map_or(e.details.query.as_str(), |v| v.text.as_str())
        .trim()
        .to_lowercase();
    if e.details.asset_mode {
        if let Some((mesh, slot)) = e
            .details
            .material_slot
            .filter(|(id, _)| Some(*id) == e.details.asset)
        {
            let Some(asset) = e
                .scene
                .asset(mesh)
                .filter(|a| (slot as usize) < a.mesh.materials().len())
            else {
                return vec![
                    Row::Info("Material slot is unavailable"),
                    Row::Action("Back to mesh", Action::CloseMaterialSlot),
                ];
            };
            let mut rows = vec![
                Row::Info("Material slot"),
                Row::ReadOnly("Mesh", asset.name.clone()),
                Row::ReadOnly("Slot", slot.to_string()),
                Row::Action("Back to mesh", Action::CloseMaterialSlot),
            ];
            for (channel, label) in VIRTUAL_CHANNELS {
                let binding = e
                    .scene
                    .virtual_texture_bindings
                    .iter()
                    .find(|b| b.mesh == mesh && b.material == slot && b.channel == channel);
                rows.push(Row::ReadOnly(
                    label,
                    binding.map_or_else(|| "No virtual texture".into(), |b| b.manifest.clone()),
                ));
                rows.push(Row::Action(
                    "Assign virtual texture",
                    Action::AssignVirtualTexture(mesh, slot, channel),
                ));
                if binding.is_some() {
                    rows.push(Row::Action(
                        "Remove virtual texture",
                        Action::RemoveVirtualTexture(mesh, slot, channel),
                    ));
                }
            }
            return rows;
        }
    }
    if let Some(index) = e.content_focus {
        if let Some(asset) = e.content_catalog.as_ref().and_then(|c| c.assets.get(index)) {
            let collapsed = query.is_empty() && e.details.collapsed(Section::Asset);
            if collapsed {
                return vec![Row::Section(Section::Asset, "Content asset", true)];
            }
            let mut rows = vec![
                Row::Section(Section::Asset, "Content asset", false),
                Row::ReadOnly("Path", asset.relative_path.to_string_lossy().into_owned()),
                Row::ReadOnly("Source bytes", asset.bytes.to_string()),
            ];
            match asset.kind {
                gana_assets::ContentKind::Audio => {
                    rows.push(Row::Action("Preview audio", Action::PreviewContentAudio));
                    rows.push(Row::Action(
                        "Attach to selected object",
                        Action::AttachContentAudio,
                    ));
                }
                gana_assets::ContentKind::Texture => {
                    rows.push(Row::Action(
                        "Use as selected decal",
                        Action::UseContentDecal,
                    ));
                    if asset
                        .relative_path
                        .extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.eq_ignore_ascii_case("png"))
                    {
                        for (label, usage) in [
                            (
                                "Build color virtual texture",
                                gana_core::TextureUsage::Color,
                            ),
                            (
                                "Build normal virtual texture",
                                gana_core::TextureUsage::Normal,
                            ),
                            ("Build data virtual texture", gana_core::TextureUsage::Data),
                        ] {
                            rows.push(Row::Action(
                                label,
                                Action::BuildContentVirtualTexture(usage),
                            ));
                        }
                    }
                }
                gana_assets::ContentKind::Model => {}
            }
            rows.push(Row::Action(
                "Inspect dependency snapshot",
                Action::InspectDiskImpact,
            ));
            if !query.is_empty() {
                rows.retain(|row| match row {
                    Row::ReadOnly(name, _) | Row::Action(name, _) => {
                        name.to_lowercase().contains(&query)
                    }
                    _ => true,
                });
            }
            return rows;
        }
    }
    if e.details.project_mode || (e.asset_view && e.project_view) {
        let Some(asset) = e.project_catalog.as_ref().and_then(|c| {
            c.assets.iter().find(|a| {
                Some(
                    a.relative_path
                        .to_string_lossy()
                        .replace('\\', "/")
                        .as_str(),
                ) == e.project_registry.focused()
            })
        }) else {
            return vec![Row::Info("Select a project model to inspect")];
        };
        let content = vec![
            Row::ReadOnly("Path", asset.relative_path.to_string_lossy().into_owned()),
            Row::ReadOnly("Source bytes", asset.bytes.to_string()),
            Row::Action("Import or place model", Action::ImportModel),
            Row::Action("Inspect dependency snapshot", Action::InspectDiskImpact),
        ];
        let collapsed = query.is_empty() && e.details.collapsed(Section::Asset);
        let mut rows = vec![Row::Section(Section::Asset, "Project model", collapsed)];
        if collapsed {
            return rows;
        }
        rows.extend(content.into_iter().filter(|r| {
            query.is_empty()
                || "project model".contains(&query)
                || match r {
                    Row::ReadOnly(name, _) | Row::Action(name, _) => {
                        name.to_lowercase().contains(&query)
                    }
                    _ => false,
                }
        }));
        return rows;
    }
    if e.details.asset_mode || (e.asset_view && !e.project_view) {
        if let Some(asset) = e.details.asset.and_then(|id| e.scene.asset(id)) {
            let bounds = asset.mesh.bounds();
            let mut content = vec![
                Row::ReadOnly("Name", asset.name.clone()),
                Row::ReadOnly("Vertices", asset.mesh.vertices().len().to_string()),
                Row::ReadOnly("Triangles", asset.mesh.triangles().len().to_string()),
                Row::ReadOnly("Materials", asset.mesh.materials().len().to_string()),
                Row::ReadOnly(
                    "Bounds size",
                    format!(
                        "{:.2} × {:.2} × {:.2}",
                        bounds[1][0] - bounds[0][0],
                        bounds[1][1] - bounds[0][1],
                        bounds[1][2] - bounds[0][2]
                    ),
                ),
                Row::Action("Place in scene", Action::PlaceAsset),
            ];
            for slot in 0..asset.mesh.materials().len() {
                content.push(Row::ReadOnly("Material slot", slot.to_string()));
                content.push(Row::Action(
                    "Edit material slot",
                    Action::InspectMaterialSlot(asset.id, slot as u32),
                ));
            }
            if !query.is_empty() && !"mesh asset".contains(&query) {
                content.retain(|r| match r {
                    Row::ReadOnly(name, _) | Row::Action(name, _) => {
                        name.to_lowercase().contains(&query)
                    }
                    _ => false,
                });
            }
            if content.is_empty() {
                return content;
            }
            let collapsed = query.is_empty() && e.details.collapsed(Section::Asset);
            let mut rows = vec![Row::Section(Section::Asset, "Mesh asset", collapsed)];
            if !collapsed {
                rows.extend(content);
            }
            return rows;
        }
        return vec![Row::Info("Select a mesh asset to inspect")];
    }
    if let Some(item) = e.outline_selected {
        use crate::scene_outline::Item;
        if item == Item::Environment {
            let mut rows = vec![
                Row::Info("Scene environment"),
                Row::Action("Environment settings", Action::OpenEnvironment),
            ];
            if let Some(probe) = e.scene.reflection_probe {
                let collapsed = query.is_empty() && e.details.collapsed(Section::ReflectionProbe);
                rows.push(Row::Section(
                    Section::ReflectionProbe,
                    "Reflection probe",
                    collapsed,
                ));
                if !collapsed {
                    for (i, (name, value)) in [
                        "Position X",
                        "Position Y",
                        "Position Z",
                        "Half extent X",
                        "Half extent Y",
                        "Half extent Z",
                        "Near clip",
                        "Far clip",
                        "Face resolution",
                    ]
                    .into_iter()
                    .zip(probe.values())
                    .enumerate()
                    {
                        rows.push(Row::Property(
                            name,
                            format!("{value:.3}"),
                            Field::ReflectionProbe(i),
                        ));
                    }
                    rows.push(Row::Action(
                        "Remove reflection probe",
                        Action::RemoveReflectionProbe,
                    ));
                }
            } else {
                rows.push(Row::Action(
                    "Add reflection probe",
                    Action::AddReflectionProbe,
                ));
            }
            if !query.is_empty() {
                rows.retain(|row| match row {
                    Row::Section(_, name, _)
                    | Row::Info(name)
                    | Row::Action(name, _)
                    | Row::Property(name, _, _)
                    | Row::ReadOnly(name, _) => name.to_lowercase().contains(&query),
                });
            }
            return rows;
        }
        let section_rows = match item {
            Item::Terrain => Some(vec![
                Row::Info("Terrain objects"),
                Row::Action("Open terrain tools", Action::OpenTerrain),
            ]),
            Item::Lighting => Some(vec![
                Row::Info("Scene lighting"),
                Row::Action("Lighting settings", Action::OpenLighting),
                Row::Action("Add point light", Action::AddPointLight),
                Row::Action("Add spot light", Action::AddSpotLight),
            ]),
            Item::Environment => Some(vec![
                Row::Info("Scene environment"),
                Row::Action("Environment settings", Action::OpenEnvironment),
            ]),
            Item::Folder(id) => Some(vec![Row::ReadOnly(
                "Folder",
                e.scene
                    .organization
                    .folders
                    .iter()
                    .find(|f| f.id == id)
                    .map_or_else(String::new, |f| f.name.clone()),
            )]),
            _ => None,
        };
        if let Some(mut rows) = section_rows {
            if !query.is_empty() {
                rows.retain(|r| match r {
                    Row::Info(name) | Row::Action(name, _) | Row::ReadOnly(name, _) => {
                        name.to_lowercase().contains(&query)
                    }
                    _ => false,
                });
            }
            return rows;
        }
        let light = match item {
            Item::Point(i) => e
                .scene
                .point_lights
                .get(i)
                .map(|l| (false, l.values().to_vec())),
            Item::Spot(i) => e
                .scene
                .spot_lights
                .get(i)
                .map(|l| (true, l.values().to_vec())),
            _ => None,
        };
        if let Some((spot, values)) = light {
            let names = [
                "Position X",
                "Position Y",
                "Position Z",
                "Red",
                "Green",
                "Blue",
                "Intensity",
                "Radius",
                "Direction X",
                "Direction Y",
                "Direction Z",
                "Inner angle",
                "Outer angle",
            ];
            let mut rows = Vec::new();
            for (section, title, range) in [
                (Section::Light, "Light", 0..8),
                (Section::Cone, "Cone", 8..values.len()),
            ] {
                if range.is_empty() {
                    continue;
                }
                let properties: Vec<_> = range
                    .filter(|&i| {
                        query.is_empty()
                            || title.to_lowercase().contains(&query)
                            || names[i].to_lowercase().contains(&query)
                    })
                    .map(|i| {
                        Row::Property(
                            names[i],
                            format!("{:.3}", values[i]),
                            if spot {
                                Field::SpotLight(i)
                            } else {
                                Field::PointLight(i)
                            },
                        )
                    })
                    .collect();
                if !properties.is_empty() {
                    let collapsed = query.is_empty() && e.details.collapsed(section);
                    rows.push(Row::Section(section, title, collapsed));
                    if !collapsed {
                        rows.extend(properties);
                    }
                }
            }
            if query.is_empty() {
                rows.push(Row::Action("Delete light", Action::DeleteSceneLight));
            }
            return rows;
        }
    }
    let Some(o) = e.selected.and_then(|i| e.scene.objects.get(i)) else {
        return vec![Row::Info("Select an object to inspect")];
    };
    let mut result = Vec::new();
    let mut section = |kind: Section, title: &'static str, content: Vec<Row>| {
        let matches = |r: &Row| match r {
            Row::Property(name, _, _)
            | Row::Action(name, _)
            | Row::Info(name)
            | Row::ReadOnly(name, _) => name.to_lowercase().contains(&query),
            Row::Section(..) => false,
        };
        let title_match = title.to_lowercase().contains(&query);
        let filtered: Vec<_> = content
            .into_iter()
            .filter(|r| query.is_empty() || title_match || matches(r))
            .collect();
        if !query.is_empty() && !title_match && filtered.is_empty() {
            return;
        }
        let collapsed = query.is_empty() && e.details.collapsed(kind);
        result.push(Row::Section(kind, title, collapsed));
        if !collapsed {
            result.extend(filtered);
        }
    };
    let kind = if o.mesh.is_some_and(|id| e.scene.terrain(id).is_some()) {
        "Terrain"
    } else if o.mesh.is_some() {
        "Mesh instance"
    } else {
        "Built-in cube"
    };
    section(
        Section::Object,
        "Object",
        vec![
            Row::Property("Name", o.name.clone(), Field::Name),
            Row::ReadOnly("Type", kind.into()),
        ],
    );
    if o.mesh.is_some_and(|id| e.scene.terrain(id).is_some()) {
        section(
            Section::Vegetation,
            "Vegetation",
            crate::vegetation_fields::terrain_rows(&e.scene),
        );
    } else if o.mesh.is_some_and(|id| e.scene.asset(id).is_some()) {
        section(
            Section::Vegetation,
            "Vegetation",
            vec![Row::Action(
                "Use mesh as vegetation species",
                Action::AddVegetationSpecies,
            )],
        );
    }
    if let Some(field) = o.mesh.and_then(|id| e.scene.terrain(id)) {
        let (width, depth, spacing) = field.dimensions();
        section(
            Section::Terrain,
            "Terrain",
            vec![
                Row::ReadOnly("Grid", format!("{width} × {depth}")),
                Row::ReadOnly("Sample spacing", format!("{spacing:.3}")),
                Row::Action("Open terrain tools", Action::OpenTerrain),
            ],
        );
    }
    let mut transform = Vec::new();
    for (g, (names, values)) in [
        (
            ["Position X", "Position Y", "Position Z"],
            o.transform.position,
        ),
        (
            ["Rotation X", "Rotation Y", "Rotation Z"],
            o.transform.rotation,
        ),
        (["Scale X", "Scale Y", "Scale Z"], o.transform.scale),
    ]
    .into_iter()
    .enumerate()
    {
        for (a, (name, value)) in names.into_iter().zip(values).enumerate() {
            transform.push(Row::Property(
                name,
                format!("{value:.3}"),
                Field::Value(g, a),
            ));
        }
    }
    section(Section::Transform, "Transform", transform);
    let mut collision = Vec::new();
    if let Some(c) = e.scene.box_colliders.iter().find(|c| c.object == o.id) {
        collision.push(Row::Info(if c.trigger {
            "Box collider · Trigger"
        } else if c.body.is_some() {
            "Box collider · Dynamic"
        } else {
            "Box collider · Static"
        }));
        for (i, (name, value)) in ["Half extent X", "Half extent Y", "Half extent Z"]
            .into_iter()
            .zip(c.half_extents)
            .enumerate()
        {
            collision.push(Row::Property(
                name,
                format!("{value:.3}"),
                Field::Collider(i),
            ));
        }
        if !c.trigger {
            let filter = e
                .scene
                .box_collision_filters
                .iter()
                .find(|f| f.object == o.id);
            for (index, (label, value)) in [
                ("Membership mask", filter.map_or(u32::MAX, |f| f.membership)),
                ("Collision mask", filter.map_or(u32::MAX, |f| f.mask)),
            ]
            .into_iter()
            .enumerate()
            {
                collision.push(Row::Property(
                    label,
                    format!("0x{value:08X}"),
                    Field::CollisionFilter(index),
                ));
            }
            if filter.is_some() {
                collision.push(Row::Action(
                    "Reset collision masks",
                    Action::ResetCollisionFilter,
                ));
            }
        }
        collision.push(Row::Action(
            if c.trigger {
                "Disable trigger"
            } else {
                "Enable trigger"
            },
            Action::Trigger,
        ));
        collision.push(Row::Action(
            if c.body.is_some() {
                "Disable dynamics"
            } else {
                "Enable dynamics"
            },
            Action::Dynamic,
        ));
        if let Some(body) = c.body {
            for (i, (name, value)) in [
                ("Mass", body.mass),
                ("Restitution", body.restitution),
                ("Friction", body.friction),
            ]
            .into_iter()
            .enumerate()
            {
                collision.push(Row::Property(
                    name,
                    format!("{value:.3}"),
                    Field::Collider(i + 3),
                ));
            }
            collision.push(Row::Action(
                if body.buoyancy.is_some() {
                    "Disable buoyancy"
                } else {
                    "Enable buoyancy"
                },
                Action::Buoyancy,
            ));
            if let Some(b) = body.buoyancy {
                collision.push(Row::Property(
                    "Density ratio",
                    format!("{:.3}", b.density_ratio),
                    Field::Collider(6),
                ));
                collision.push(Row::Property(
                    "Water drag",
                    format!("{:.3}", b.drag),
                    Field::Collider(7),
                ));
            }
        }
        if !c.trigger {
            for (index, limit) in e
                .scene
                .box_distance_limits
                .iter()
                .enumerate()
                .filter(|(_, l)| l.a == o.id || l.b == o.id)
            {
                let other = if limit.a == o.id { limit.b } else { limit.a };
                let name = e
                    .scene
                    .objects
                    .iter()
                    .find(|o| o.id == other)
                    .map_or_else(|| other.to_string(), |o| o.name.clone());
                collision.push(Row::ReadOnly("Distance limit to", name));
                collision.push(Row::Property(
                    "Minimum distance",
                    limit.min_distance.to_string(),
                    Field::DistanceLimit(index, false),
                ));
                collision.push(Row::Property(
                    "Maximum distance",
                    limit.max_distance.to_string(),
                    Field::DistanceLimit(index, true),
                ));
                collision.push(Row::Action(
                    "Remove distance limit",
                    Action::RemoveDistanceLimit(index),
                ));
            }
            collision.push(Row::Action("Add distance limit", Action::AddDistanceLimit));
        }
        collision.push(Row::Action("Remove box collider", Action::RemoveBox));
    } else if e.scene.mesh_ray_colliders.contains(&o.id) {
        collision.push(Row::Action("Remove mesh ray collider", Action::MeshRay));
    } else if o.mesh.is_some_and(|id| e.scene.terrain(id).is_some()) {
        collision.push(Row::Info("Terrain heightfield collision"));
    } else {
        collision.push(Row::Action("Add box collider", Action::AddBox));
        if o.mesh
            .is_some_and(|id| e.scene.asset(id).is_some() && e.scene.terrain(id).is_none())
        {
            collision.push(Row::Action("Add mesh ray collider", Action::MeshRay));
        }
    }
    section(Section::Collision, "Collision", collision);
    if !o.mesh.is_some_and(|id| e.scene.terrain(id).is_some()) {
        let factors = e.object_material(o).all_factors();
        let properties = |names: &[&'static str], start: usize| {
            names
                .iter()
                .enumerate()
                .map(|(offset, &name)| {
                    let i = start + offset;
                    Row::Property(name, format!("{:.3}", factors[i]), Field::Material(i))
                })
                .collect::<Vec<_>>()
        };
        let mut material = vec![Row::Action("Base color", Action::ChooseColor)];
        material.extend(properties(&["Opacity", "Roughness", "Metallic"], 3));
        material.push(Row::Action("Open material editor", Action::OpenMaterial));
        if let Some(mesh) = o.mesh.filter(|id| {
            e.scene
                .asset(*id)
                .is_some_and(|a| !a.mesh.materials().is_empty())
        }) {
            material.push(Row::Action(
                "Inspect mesh material slots",
                Action::InspectMeshMaterials(mesh),
            ));
        }
        section(Section::Material, "Material", material);
        section(
            Section::ColorChannels,
            "Color channels",
            properties(&["Red", "Green", "Blue"], 0),
        );
        section(
            Section::Emission,
            "Surface emission",
            properties(&["Emission R", "Emission G", "Emission B"], 6),
        );
    }
    if let Some(i) = e.selected_audio_index() {
        let a = &e.scene.audio_emitters[i];
        let mut audio = Vec::new();
        for (i, (name, value)) in [
            ("Gain", a.gain),
            ("Pitch", a.pitch),
            ("Min distance", a.min_distance),
            ("Max distance", a.max_distance),
        ]
        .into_iter()
        .enumerate()
        {
            audio.push(Row::Property(name, format!("{value:.3}"), Field::Audio(i)));
        }
        audio.push(Row::Action("Open audio editor", Action::OpenAudio));
        audio.push(Row::Action(
            if a.looping {
                "Disable looping"
            } else {
                "Enable looping"
            },
            Action::AudioLoop,
        ));
        audio.push(Row::Action(
            if a.spatial {
                "Disable spatial audio"
            } else {
                "Enable spatial audio"
            },
            Action::AudioSpatial,
        ));
        section(Section::Audio, "Audio", audio);
    }
    let mut zone = Vec::new();
    if let Some(z) = e.selected_zone_index().map(|i| e.scene.audio_zones[i]) {
        for (i, (name, value)) in [
            ("Inner radius", z.inner_radius),
            ("Outer radius", z.outer_radius),
            ("Wet level", z.wet),
            ("Feedback", z.feedback),
        ]
        .into_iter()
        .enumerate()
        {
            zone.push(Row::Property(
                name,
                format!("{value:.3}"),
                Field::AudioZone(i),
            ));
        }
        zone.push(Row::Action("Remove audio zone", Action::AudioZone));
        section(Section::AudioZone, "Audio zone", zone);
    }
    let mut particles = Vec::new();
    if let Some(i) = e.selected_particle_index() {
        let emitter = &e.scene.particle_emitters[i];
        for (channel, name) in crate::particle_fields::LABELS.into_iter().enumerate() {
            if let Some(value) = crate::particle_fields::value(emitter, channel) {
                particles.push(Row::Property(name, value, Field::Particle(channel)));
            }
        }
        particles.push(Row::Action("Open particle editor", Action::OpenParticles));
        particles.push(Row::Action("Remove particle emitter", Action::Particles));
        section(Section::Particles, "Particles", particles);
    }
    // Terrain has its own surface workflow. Existing attachments remain visible,
    // but new object components are offered on ordinary scene objects.
    if o.mesh.is_some_and(|id| e.scene.terrain(id).is_some()) {
        return result;
    }
    let mut available = Vec::new();
    if e.selected_audio_index().is_none() {
        available.push(Row::Action("Attach audio file", Action::AttachAudio));
    }
    if e.selected_zone_index().is_none() {
        available.push(Row::Action("Add audio zone", Action::AudioZone));
    }
    if e.selected_particle_index().is_none() {
        available.push(Row::Action("Add particle emitter", Action::Particles));
    }
    if !available.is_empty() {
        section(Section::Components, "Add components", available);
    }
    result
}

pub fn collision_filter_value(e: &Editor, index: usize) -> Option<u32> {
    let id = e.selected.and_then(|i| e.scene.objects.get(i))?.id;
    e.scene
        .box_colliders
        .iter()
        .find(|c| c.object == id && !c.trigger)?;
    let filter = e
        .scene
        .box_collision_filters
        .iter()
        .find(|f| f.object == id);
    match index {
        0 => Some(filter.map_or(u32::MAX, |f| f.membership)),
        1 => Some(filter.map_or(u32::MAX, |f| f.mask)),
        _ => None,
    }
}

pub fn set_collision_filter(e: &mut Editor, index: usize, text: &str) {
    let Some(previous) = collision_filter_value(e, index) else {
        return;
    };
    let text = text.trim();
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    let Ok(value) = u32::from_str_radix(digits, 16) else {
        e.status = "Enter a hexadecimal mask from 0 to FFFFFFFF".into();
        return;
    };
    if digits.len() > 8 {
        e.status = "Enter a hexadecimal mask from 0 to FFFFFFFF".into();
        return;
    }
    if previous == value {
        return;
    }
    let id = e.scene.objects[e.selected.unwrap()].id;
    let mut filter = e
        .scene
        .box_collision_filters
        .iter()
        .find(|f| f.object == id)
        .copied()
        .unwrap_or(gana_core::BoxCollisionFilter {
            object: id,
            membership: u32::MAX,
            mask: u32::MAX,
        });
    if index == 0 {
        filter.membership = value;
    } else {
        filter.mask = value;
    }
    let mut next = e.scene.clone();
    let result = if filter.membership == u32::MAX && filter.mask == u32::MAX {
        next.clear_box_collision_filter(id);
        Ok(())
    } else {
        next.set_box_collision_filter(filter)
    };
    match result {
        Ok(()) => {
            e.checkpoint();
            e.scene = next;
            e.status = "Collision masks updated".into();
        }
        Err(error) => e.status = error,
    }
}

pub fn reset_collision_filter(e: &mut Editor) {
    let Some(id) = e
        .selected
        .and_then(|i| e.scene.objects.get(i))
        .map(|o| o.id)
    else {
        return;
    };
    if e.scene.box_collision_filters.iter().any(|f| f.object == id) {
        e.checkpoint();
        e.scene.clear_box_collision_filter(id);
        e.status = "Collision masks reset".into();
    }
}

pub fn collider_value(e: &Editor, index: usize) -> Option<f32> {
    let id = e.selected.and_then(|i| e.scene.objects.get(i))?.id;
    let c = e.scene.box_colliders.iter().find(|c| c.object == id)?;
    match index {
        0..=2 => Some(c.half_extents[index]),
        3 => c.body.map(|b| b.mass),
        4 => c.body.map(|b| b.restitution),
        5 => c.body.map(|b| b.friction),
        6 => c.body.and_then(|b| b.buoyancy).map(|b| b.density_ratio),
        7 => c.body.and_then(|b| b.buoyancy).map(|b| b.drag),
        _ => None,
    }
}

pub fn set_collider(e: &mut Editor, index: usize, text: &str) {
    let Some(id) = e
        .selected
        .and_then(|i| e.scene.objects.get(i))
        .map(|o| o.id)
    else {
        return;
    };
    let Ok(value) = text.parse::<f32>() else {
        e.status = "Invalid collider value".into();
        return;
    };
    let mut next = e.scene.clone();
    let Some(c) = next.box_colliders.iter_mut().find(|c| c.object == id) else {
        return;
    };
    match index {
        0..=2 => c.half_extents[index] = value,
        3..=5 => {
            let Some(b) = c.body.as_mut() else { return };
            match index {
                3 => b.mass = value,
                4 => b.restitution = value,
                _ => b.friction = value,
            }
        }
        6..=7 => {
            let Some(b) = c.body.as_mut().and_then(|b| b.buoyancy.as_mut()) else {
                return;
            };
            if index == 6 {
                b.density_ratio = value;
            } else {
                b.drag = value;
            }
        }
        _ => return,
    }
    match next
        .validate_box_colliders()
        .and_then(|_| next.validate_box_distance_limits())
    {
        Ok(()) if next.box_colliders != e.scene.box_colliders => {
            e.checkpoint();
            e.scene = next;
            e.status = "Collider updated".into();
        }
        Ok(()) => {}
        Err(error) => e.status = error,
    }
}

pub fn numeric(field: Field) -> bool {
    matches!(field, Field::Particle(0) | Field::Particle(3..=26))
        || matches!(
            field,
            Field::Value(..)
                | Field::Material(_)
                | Field::Collider(_)
                | Field::DistanceLimit(..)
                | Field::Audio(_)
                | Field::AudioZone(_)
        )
}

pub fn drag_value(start: f32, pixels: i32, field: Field, fine: bool) -> f32 {
    let step = match field {
        Field::Material(_) => 0.005,
        Field::Value(1, _) => 0.5,
        _ => 0.05,
    } * if fine { 0.1 } else { 1. };
    let value = start + pixels as f32 * step;
    if matches!(field, Field::Material(_)) {
        value.clamp(0., 1.)
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_material_controls_follow_the_selected_slot() {
        let mut editor = Editor::default();
        let mesh = gana_core::Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![gana_core::Material::default()], vec![0])
            .unwrap();
        let id = editor
            .scene
            .add_asset(gana_core::MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        editor.details.asset_mode = true;
        editor.details.asset = Some(id);
        assert!(rows(&editor).iter().any(
            |r| matches!(r, Row::Action(_, Action::InspectMaterialSlot(mesh, 0)) if *mesh == id)
        ));
        editor.details.material_slot = Some((id, 0));
        let channel = gana_core::MaterialTextureChannel::Normal;
        editor
            .assign_virtual_texture(gana_core::VirtualTextureBinding {
                mesh: id,
                material: 0,
                channel,
                manifest: "normal/pages.gvt".into(),
            })
            .unwrap();
        let controls = rows(&editor);
        assert!(controls.iter().any(|r| matches!(r, Row::Action(_, Action::AssignVirtualTexture(mesh, 0, c)) if *mesh == id && *c == channel)));
        assert!(controls.iter().any(|r| matches!(r, Row::Action(_, Action::RemoveVirtualTexture(mesh, 0, c)) if *mesh == id && *c == channel)));
        editor.details.material_slot = Some((id, 99));
        assert!(rows(&editor)
            .iter()
            .any(|r| matches!(r, Row::Info("Material slot is unavailable"))));
    }
    #[test]
    fn numeric_drag_respects_precision_and_material_bounds() {
        assert!((drag_value(1., 10, Field::Value(0, 0), false) - 1.5).abs() < 0.001);
        assert!((drag_value(1., 10, Field::Value(0, 0), true) - 1.05).abs() < 0.001);
        assert_eq!(drag_value(0.9, 100, Field::Material(0), false), 1.);
        assert!(!numeric(Field::Name));
    }
    #[test]
    fn sections_filter_and_collapse() {
        let mut e = Editor::default();
        e.selected = Some(0);
        let original = rows(&e).len();
        e.details.toggle(Section::Transform);
        assert!(rows(&e).len() < original);
        e.details.query = "collision".into();
        let filtered = rows(&e);
        assert!(filtered
            .iter()
            .any(|r| matches!(r, Row::Section(Section::Collision, ..))));
        assert!(!filtered
            .iter()
            .any(|r| matches!(r, Row::Section(Section::Transform, ..))));
    }

    #[test]
    fn material_controls_are_contextual_and_optional_components_stay_folded() {
        let mut e = Editor::default();
        e.selected = Some(0);
        let initial = rows(&e);
        assert!(initial
            .iter()
            .any(|r| matches!(r, Row::Action("Base color", Action::ChooseColor))));
        assert!(initial
            .iter()
            .any(|r| matches!(r, Row::Section(Section::Emission, _, true))));
        assert!(!initial
            .iter()
            .any(|r| matches!(r, Row::Action(_, Action::Particles))));
        e.details.toggle(Section::Components);
        assert!(rows(&e)
            .iter()
            .any(|r| matches!(r, Row::Action("Add particle emitter", Action::Particles))));
        e.add_terrain();
        assert!(!rows(&e)
            .iter()
            .any(|r| matches!(r, Row::Section(Section::Material, ..))));
        assert!(!rows(&e)
            .iter()
            .any(|r| matches!(r, Row::Section(Section::Components, ..))));
    }

    #[test]
    fn collider_edits_validate_and_undo_as_one_change() {
        let mut e = Editor::default();
        e.edit_box_collider(0);
        let original = e.scene.box_colliders.clone();
        set_collider(&mut e, 0, "NaN");
        assert_eq!(e.scene.box_colliders, original);
        set_collider(&mut e, 0, "2.5");
        assert_eq!(collider_value(&e, 0), Some(2.5));
        e.undo();
        assert_eq!(e.scene.box_colliders, original);
        e.redo();
        assert_eq!(collider_value(&e, 0), Some(2.5));
    }

    #[test]
    fn collision_masks_are_editable_validated_and_undoable() {
        let mut e = Editor::default();
        e.edit_box_collider(0);
        assert!(rows(&e).iter().any(|r| matches!(
            r,
            Row::Property("Membership mask", _, Field::CollisionFilter(0))
        )));
        e.begin_edit(Field::CollisionFilter(0));
        for ch in "0x0000000a".chars() {
            e.edit_char(ch);
        }
        e.commit_edit();
        assert_eq!(collision_filter_value(&e, 0), Some(10));
        assert_eq!(collision_filter_value(&e, 1), Some(u32::MAX));
        set_collision_filter(&mut e, 1, "00000004");
        let before = e.scene.box_collision_filters.clone();
        set_collision_filter(&mut e, 1, "100000000");
        set_collision_filter(&mut e, 1, "invalid");
        assert_eq!(e.scene.box_collision_filters, before);
        reset_collision_filter(&mut e);
        assert!(e.scene.box_collision_filters.is_empty());
        e.undo();
        assert_eq!(e.scene.box_collision_filters, before);
        e.redo();
        assert!(e.scene.box_collision_filters.is_empty());
        e.edit_box_collider(1);
        assert!(collision_filter_value(&e, 0).is_none());
        assert!(!rows(&e)
            .iter()
            .any(|r| matches!(r, Row::Property(_, _, Field::CollisionFilter(_)))));
    }

    #[test]
    fn collision_masks_follow_duplicate_delete_and_collider_removal() {
        let mut e = Editor::default();
        e.edit_box_collider(0);
        set_collision_filter(&mut e, 0, "00000002");
        let original = e.scene.box_collision_filters[0];
        e.duplicate();
        assert_eq!(e.scene.box_collision_filters.len(), 2);
        let duplicate = e.scene.objects[e.selected.unwrap()].id;
        assert!(e
            .scene
            .box_collision_filters
            .iter()
            .any(|f| f.object == duplicate && f.membership == 2));
        e.delete();
        assert_eq!(e.scene.box_collision_filters, vec![original]);
        e.undo();
        assert_eq!(e.scene.box_collision_filters.len(), 2);
        e.selected = e.scene.objects.iter().position(|o| o.id == duplicate);
        e.edit_box_collider(2);
        assert_eq!(e.scene.box_collision_filters, vec![original]);
        assert!(e.scene.validate_box_collision_filters().is_ok());
        e.undo();
        assert_eq!(e.scene.box_collision_filters.len(), 2);
    }

    #[test]
    fn detached_hit_and_scroll_share_visible_rows() {
        let mut e = Editor::default();
        let g = detached_geometry(260, 370);
        assert!(matches!(hit(&e, g, 370, 160, 40), Some(Hit::Search)));
        assert!(matches!(
            hit(&e, g, 370, 20, 70),
            Some(Hit::Row(Row::Section(Section::Object, ..)))
        ));
        let count = rows(&e).len();
        let (_, top, bottom) = content_bounds(g, 370);
        let visible = ((bottom - top) / ROW_HEIGHT) as usize;
        e.details.scroll_by(1000, count, visible);
        assert_eq!(e.details.scroll, count.saturating_sub(visible));
        assert!(hit(&e, g, 370, 20, 20).is_none());
    }
}
