//! Shared scene data for the Gana editor and runtime.

mod affine;
mod animation;
mod animation_document;
mod animation_events;
mod audio;
mod builtin_cube;
mod character_take;
mod collider;
mod decal;
mod decomposition;
mod depth_pyramid;
mod facial_expression;
mod hierarchy;
mod joint_offsets;
mod light_basis;
mod light_probes;
mod lighting;
mod lod_chain;
mod material;
mod memory;
mod mesh;
mod mesh_io;
mod mesh_lod;
mod morph;
mod morph_animation;
mod particles;
pub mod prefab;
mod scene_audio_io;
pub mod scene_io;
mod scene_organization;
mod scene_particle_io;
mod scene_reflection_probe;
mod skeleton;
mod sources;
mod surface_motion;
mod terrain;
mod terrain_sampling;
mod texture;
mod vegetation;
mod vegetation_density;
mod vegetation_profile;
mod virtual_texture_binding;
mod water;
mod weather;
mod world_catalog;
mod world_cells;
mod world_origin;
mod world_partition;
pub use affine::Affine;
pub use animation::{
    AnimationClip, AnimationEvent, AnimationTrack, Interpolation, Keyframe, TrackProperty,
};
pub use animation_events::AnimationEventDocument;
pub use audio::{
    AudioClip, AudioEmitter, AudioStart, AudioStreamReference, PcmSource, SceneAudioBus,
    SceneAudioClip, SceneAudioZone,
};
pub use builtin_cube::builtin_cube_asset;
pub use character_take::{CharacterTake, CharacterTakePose};
pub use collider::{BoxBody, BoxCollider, BoxCollisionFilter, BoxDistanceLimit, Buoyancy};
pub use decal::{
    bake_decal, bake_decal_transformed, project_decal, DecalBakeSettings, DecalGeometry,
};
pub use depth_pyramid::{DepthPyramid, ScreenBounds};
pub use facial_expression::FacialExpression;
pub use hierarchy::{WorldTransformCache, WorldTransformUpdate};
pub use joint_offsets::JointRotationOffsets;
pub use light_basis::{directional_light_basis, DirectionalLightFrame};
pub use light_probes::{LightProbe, ProbeGrid};
pub use lighting::{
    Antialiasing, EnvironmentLighting, FogSettings, PointLight, PostProcessing, RenderQuality,
    SceneLighting, ShadowQuality, SpotLight, MAX_POINT_LIGHTS, MAX_SPOT_LIGHTS,
};
pub use lod_chain::{LodChain, LodLevel};
pub use material::{Material, NormalTexture, OcclusionTexture, SurfaceTextures};
pub use mesh::{Mesh, MeshAsset, MeshVertexStream, MAX_TRIANGLES, MAX_VERTICES};
pub use mesh_lod::MeshLodReport;
pub use morph::{MorphDelta, MorphTarget};
pub use morph_animation::{MorphAnimation, MorphKey};
pub use particles::{ParticleSettings, ParticleSprite, SceneParticleEmitter};
pub use scene_organization::{SceneFolder, SceneOrganization};
pub use scene_reflection_probe::SceneReflectionProbe;
pub use skeleton::{Joint, JointPose, Rotation, Skeleton, SkinWeights};
pub use sources::{AssetSource, MeshDependents, MeshUsage, SourceSection};
pub use surface_motion::{VegetationWind, WaterWave, WaterWaves};
pub use terrain::{
    Brush, BrushMode, HeightField, TerrainAsset, TerrainChunk, TerrainChunkCache, TerrainChunkGrid,
    TerrainChunkUpdate, TerrainEdgeNormalSet, TerrainEdgeNormals, TerrainErosionResult,
    TerrainHeightSnapshot, TerrainHeightTile, TerrainHit, TerrainLodView, TerrainNoise,
    TerrainPaintResult, TerrainPaintSeamReport, TerrainRenderCache, TerrainSculptResult,
    TerrainSeamBake, TerrainSeamNormalSets, TerrainSeamNormals, TerrainSeamPolicy,
    TerrainSeamPublisher, TerrainSeamReport, TerrainSeamSetup, TerrainStitchResult,
    TerrainStreamView, TerrainSurface, TerrainSurfaceBake, TerrainSurfaceKey, ThermalErosionReport,
    ThermalErosionSettings, TiledHeightmap, MAX_TERRAIN_LAYER_SIDE, MAX_TERRAIN_SIDE,
    TERRAIN_LAYER_COLORS,
};
pub use terrain_sampling::TerrainSurfaceIndex;
pub use texture::{
    Texture, TextureMipSource, TextureUsage, VirtualTextureSource, MAX_TEXTURE_BYTES,
    MAX_TEXTURE_SIDE,
};
pub use vegetation::{
    scatter_vegetation, VegetationInstance, VegetationLod, VegetationRegion, VegetationSettings,
    VegetationSpecies, VegetationSurface, MAX_VEGETATION_CANDIDATES,
};
pub use vegetation_density::{
    VegetationDensityEdit, VegetationDensityHistory, VegetationDensityMap,
};
pub use vegetation_profile::{VegetationMeshBinding, VegetationProfile};
pub use virtual_texture_binding::{MaterialTextureChannel, VirtualTextureBinding};
pub use water::{water_mesh, water_mesh_id, water_wave_mesh, WaterHit, WaterSurfaceIndex};
pub use weather::{Weather, WeatherKey, WeatherTimeline};
pub use world_catalog::WorldCellCatalog;
pub use world_cells::WorldSceneCells;
pub use world_origin::WorldOrigin;
pub use world_partition::{
    CellCoord, PartitionBounds, WorldPartition, WorldPartitionUpdate, MAX_CELLS_PER_ITEM,
    MAX_WORLD_INDEX_BYTES,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Transform {
    pub position: [f32; 3],
    /// Euler angles in degrees, applied in X, Y, Z order.
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            rotation: [0.0; 3],
            scale: [1.0; 3],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneObject {
    /// Stable within a scene, even when objects are reordered.
    pub id: u64,
    pub parent: Option<u64>,
    /// None represents the built-in unit cube.
    pub mesh: Option<u64>,
    /// An optional object-level override for all mesh material slots.
    pub material: Option<Material>,
    pub name: String,
    pub transform: Transform,
}

/// Basic overlays displayed by the standalone player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayerHud {
    pub crosshair: bool,
    pub interaction_prompt: bool,
}

impl Default for PlayerHud {
    fn default() -> Self {
        Self {
            crosshair: true,
            interaction_prompt: true,
        }
    }
}

/// Feet position and view angles used when a play session starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerStart {
    pub position: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
}

impl PlayerStart {
    pub fn validate(&self) -> Result<(), String> {
        if !self
            .position
            .iter()
            .chain([&self.yaw, &self.pitch])
            .all(|v| v.is_finite())
            || self.pitch.abs() > std::f32::consts::FRAC_PI_2
        {
            return Err("Invalid player start".into());
        }
        Ok(())
    }
}

/// A fixed world-space camera for authored views and cinematics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneCamera {
    pub position: [f32; 3],
    /// Radians, using the same view convention as PlayerStart.
    pub yaw: f32,
    pub pitch: f32,
}

impl SceneCamera {
    pub fn validate(&self) -> Result<(), String> {
        PlayerStart {
            position: self.position,
            yaw: self.yaw,
            pitch: self.pitch,
        }
        .validate()
        .map_err(|_| "Invalid scene camera".into())
    }
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Scene {
    /// Editor organization. Folder membership never changes object transforms.
    pub organization: SceneOrganization,
    pub objects: Vec<SceneObject>,
    pub assets: Vec<MeshAsset>,
    pub asset_sources: Vec<AssetSource>,
    /// Project-relative virtual texture products assigned to mesh material slots.
    pub virtual_texture_bindings: Vec<VirtualTextureBinding>,
    pub prefab_links: Vec<prefab::PrefabLink>,
    pub lod_chains: Vec<LodChain>,
    pub lighting: SceneLighting,
    pub weather: Option<WeatherTimeline>,
    pub post_processing: PostProcessing,
    pub water_waves: WaterWaves,
    pub point_lights: Vec<PointLight>,
    pub spot_lights: Vec<SpotLight>,
    pub terrains: Vec<TerrainAsset>,
    pub box_colliders: Vec<BoxCollider>,
    pub box_distance_limits: Vec<BoxDistanceLimit>,
    pub box_collision_filters: Vec<BoxCollisionFilter>,
    /// Use continuous impacts between translating dynamic boxes in play sessions.
    pub continuous_box_collisions: bool,
    /// Static mesh objects used for ray queries.
    pub mesh_ray_colliders: Vec<u64>,
    pub audio_clips: Vec<SceneAudioClip>,
    pub audio_emitters: Vec<AudioEmitter>,
    pub audio_zones: Vec<SceneAudioZone>,
    pub particle_emitters: Vec<SceneParticleEmitter>,
    pub player_start: Option<PlayerStart>,
    pub scene_camera: Option<SceneCamera>,
    /// Optional local specular reflection capture.
    pub reflection_probe: Option<SceneReflectionProbe>,
    pub player_hud: PlayerHud,
    /// Optional vegetation placement and distance settings.
    pub vegetation_profile: Option<VegetationProfile>,
    pub vegetation_mesh_bindings: Vec<VegetationMeshBinding>,
    /// Optional world-space density mask. Shared by scene snapshots until edited.
    pub vegetation_density: Option<std::sync::Arc<VegetationDensityMap>>,
    /// Optional versioned localization catalog, validated by the runtime.
    pub localization_catalog: Option<String>,
    /// Optional versioned cinematic timeline, validated by the runtime.
    pub cinematic_timeline: Option<String>,
    /// Optional versioned visual graph and editor layout, validated by the runtime.
    pub visual_graph: Option<String>,
    /// Optional versioned UI document, validated by the runtime.
    pub visual_ui: Option<String>,
}

impl Scene {
    /// Resolve the optional cyclic weather schedule without mutating authored data.
    pub fn weather_at_hour(&self, hour: f64) -> Result<Option<Weather>, String> {
        self.weather
            .as_ref()
            .map(|timeline| timeline.sample(hour))
            .transpose()
    }

    pub fn lighting_at_hour(&self, hour: f64) -> Result<SceneLighting, String> {
        Ok(self
            .weather_at_hour(hour)?
            .map_or(self.lighting, |weather| {
                weather.apply_lighting(self.lighting)
            }))
    }
    /// Check that configured species map to existing scene meshes.
    pub fn validate_vegetation_bindings(&self) -> Result<(), String> {
        use std::collections::BTreeSet;
        if self.vegetation_mesh_bindings.is_empty() {
            return Ok(());
        }
        let profile = self
            .vegetation_profile
            .as_ref()
            .ok_or("Missing vegetation profile")?;
        if self.vegetation_mesh_bindings.len() > 64 {
            return Err("Too many vegetation mesh bindings".into());
        }
        let mut seen = BTreeSet::new();
        for binding in &self.vegetation_mesh_bindings {
            if !seen.insert(binding.species)
                || !profile.species().iter().any(|s| s.id == binding.species)
                || self.asset(binding.mesh).is_none()
            {
                return Err("Invalid vegetation mesh binding".into());
            }
        }
        Ok(())
    }

    pub fn validate_mesh_ray_colliders(&self) -> Result<(), String> {
        use std::collections::{HashMap, HashSet};
        if self.mesh_ray_colliders.len() > 4096 {
            return Err("Too many mesh ray colliders".into());
        }
        let objects: HashMap<_, _> = self.objects.iter().map(|o| (o.id, o)).collect();
        let boxes: HashSet<_> = self.box_colliders.iter().map(|c| c.object).collect();
        let mut seen = HashSet::new();
        for &id in &self.mesh_ray_colliders {
            let object = objects.get(&id).ok_or("Missing mesh ray collider object")?;
            let mesh = object
                .mesh
                .ok_or("Mesh ray colliders require an imported mesh")?;
            if !seen.insert(id)
                || boxes.contains(&id)
                || self.terrain(mesh).is_some()
                || self.asset(mesh).is_none()
            {
                return Err("Invalid or duplicate mesh ray collider".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_objects_have_identity_transform() {
        let object = SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Cube".into(),
            transform: Transform::default(),
        };
        assert_eq!(object.transform.position, [0.0; 3]);
        assert_eq!(object.transform.rotation, [0.0; 3]);
        assert_eq!(object.transform.scale, [1.0; 3]);
    }

    #[test]
    fn new_scene_is_empty() {
        assert!(Scene::default().objects.is_empty());
    }
}
